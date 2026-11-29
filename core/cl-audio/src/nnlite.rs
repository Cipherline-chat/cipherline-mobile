//! A purpose-built interpreter for small ONNX networks that were lowered to a flat f32 op list by
//! `tools/onnx_to_blob.py` (the blob format is documented at the top of that script).
//!
//! Why not a runtime crate: the speech enhancers must run in the page (wasm32, no threads, no dependencies) and in
//! the Rust host with identical numbers, and the whole network is ~190 nodes of 20 op kinds. Everything here is
//! row-major f32 with static shapes:
//!
//! * `Net::from_blob` parses and *validates* the blob once (every shape, offset and index the ops will touch),
//!   allocates every intermediate buffer, and builds the DFT matrices. It returns `Err` on any malformed blob.
//! * `Net::run` then performs no heap allocation (the output buffer of a node is moved out of the buffer table
//!   with `mem::take`, which leaves an empty `Vec` without allocating) and cannot panic: every slice it takes was
//!   bounds-checked at construction. NaN or infinite inputs just propagate.
//! * The hot ops, Conv and MatMul, accumulate a block of outputs in registers over contiguous slices so the
//!   compiler vectorises them (SSE/NEON/wasm simd128 alike) without any unsafe code or intrinsics.
use std::mem;

/// Op codes, as in the blob.
mod code {
    pub const SLICE: u16 = 0;
    pub const CONCAT: u16 = 1;
    pub const ADD: u16 = 2;
    pub const SUB: u16 = 3;
    pub const MUL: u16 = 4;
    pub const DIV: u16 = 5;
    pub const SIGMOID: u16 = 6;
    pub const TANH: u16 = 7;
    pub const SILU: u16 = 8;
    pub const CLIP: u16 = 9;
    pub const POW: u16 = 10;
    pub const SOFTMAX: u16 = 11;
    pub const MATMUL: u16 = 12;
    pub const CONV: u16 = 13;
    pub const CONV_TRANSPOSE: u16 = 14;
    pub const REDUCE_L2: u16 = 15;
    pub const TRANSPOSE: u16 = 16;
    pub const PAD: u16 = 17;
    pub const DFT_FWD: u16 = 18;
    pub const DFT_INV_RE: u16 = 19;
}

const MAX_INPUTS: usize = 4;
const MAX_RANK: usize = 4;
/// Sanity cap on the total number of f32 a blob may ask for (a corrupt size field must not exhaust memory).
const MAX_ELEMS: usize = 1 << 26;

#[derive(Clone, Copy)]
enum Bin { Add, Sub, Mul, Div }
#[derive(Clone, Copy)]
enum Un { Sigmoid, Tanh, Silu }

/// An op with everything it needs precomputed.
enum Op {
    /// x viewed as [outer, dim, inner] -> [outer, len, inner] starting at `start`
    Slice { outer: usize, dim: usize, inner: usize, start: usize, len: usize },
    /// per outer row, each input contributes a chunk of the given size
    Concat { outer: usize, chunks: Vec<usize> },
    /// numpy broadcasting over up to 4 dims: `dims` is the output shape, `sa`/`sb` the input strides (0 = broadcast)
    Binary { kind: Bin, dims: [usize; 4], sa: [usize; 4], sb: [usize; 4] },
    Unary(Un),
    Clip { lo: f32, hi: f32 },
    Pow(f32),
    Softmax { rows: usize, n: usize },
    /// batched [m,k] x [k,n]; `b_batched`: b has its own matrix per batch
    MatMul { batch: usize, m: usize, k: usize, n: usize, b_batched: bool },
    /// `wpack`: the (constant) weights regrouped by `pack_conv_weights`, filled in once the constants are loaded
    Conv { ci: usize, t_in: usize, co: usize, k: usize, stride: usize, t_out: usize, bias: bool, wpack: Vec<f32> },
    ConvTranspose { ci: usize, t_in: usize, co: usize, k: usize, stride: usize, pad_l: usize, t_out: usize, bias: bool },
    ReduceL2 { outer: usize, n: usize, inner: usize },
    /// `dims` is the output shape, `src` the input stride of each output axis
    Transpose { dims: [usize; 4], src: [usize; 4] },
    Pad { inp: [usize; 4], out: [usize; 4], begin: [usize; 4] },
    /// real forward DFT, bins 0..=n/2 as interleaved (re, im)
    DftFwd { batch: usize, n: usize, fft: Fft },
    /// real part of the inverse DFT (scaled by 1/n) of `rows` complex bins, the rest zero
    DftInvRe { batch: usize, n: usize, rows: usize, fft: Fft },
}

struct Val { buf: usize, off: usize, len: usize, shape: Vec<usize> }
struct Node { op: Op, ins: Vec<usize>, out: usize }

pub(crate) struct Net {
    bufs: Vec<Vec<f32>>,
    vals: Vec<Val>,
    nodes: Vec<Node>,
    inputs: Vec<usize>,
    outputs: Vec<usize>,
}

struct Rd<'a> { b: &'a [u8], p: usize }
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).filter(|&e| e <= self.b.len()).ok_or("blob truncated")?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> { let s = self.take(2)?; Ok(u16::from_le_bytes([s[0], s[1]])) }
    fn u32(&mut self) -> Result<u32, String> { let s = self.take(4)?; Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]])) }
    fn i32(&mut self) -> Result<i32, String> { Ok(self.u32()? as i32) }
    fn usize(&mut self) -> Result<usize, String> { Ok(self.u32()? as usize) }
    /// a count that is followed by at least `each` bytes per item (rejects absurd counts before allocating)
    fn count(&mut self, each: usize) -> Result<usize, String> {
        let n = self.usize()?;
        if n.checked_mul(each).map_or(true, |t| t > self.b.len() - self.p) { return Err("blob: implausible count".into()); }
        Ok(n)
    }
}

fn numel(s: &[usize]) -> usize { s.iter().product() }

/// Right-align `s` into 4 dims (leading ones).
fn dims4(s: &[usize]) -> Result<[usize; 4], String> {
    if s.len() > MAX_RANK { return Err(format!("rank {} unsupported", s.len())); }
    let mut d = [1usize; 4];
    d[4 - s.len()..].copy_from_slice(s);
    Ok(d)
}

/// An attribute that must be a non-negative count/index.
fn uattr(a: i32) -> Result<usize, String> { usize::try_from(a).map_err(|_| "negative attribute".to_string()) }

/// `factors` multiply to `n` (computed without overflow).
fn product_is(n: usize, factors: &[usize]) -> bool { factors.iter().fold(1u128, |a, &f| a * f as u128) == n as u128 }

fn bits(a: i32) -> f32 { f32::from_bits(a as u32) }

impl Net {
    pub fn from_blob(blob: &[u8]) -> Result<Net, String> {
        let mut r = Rd { b: blob, p: 0 };
        if r.take(4)? != b"CLNN" { return Err("blob: bad magic".into()); }
        if r.u32()? != 1 { return Err("blob: unsupported version".into()); }
        let nbuf = r.count(4)?;
        let mut sizes = Vec::with_capacity(nbuf);
        let mut total = 0usize;
        for _ in 0..nbuf {
            let n = r.usize()?;
            total = total.checked_add(n).filter(|&t| t <= MAX_ELEMS).ok_or("blob: buffers too large")?;
            sizes.push(n);
        }
        let mut bufs: Vec<Vec<f32>> = sizes.iter().map(|&n| vec![0.0f32; n]).collect();
        let mut is_const = vec![false; nbuf];
        for _ in 0..r.count(4)? {
            let b = r.usize()?;
            let n = *sizes.get(b).ok_or("blob: constant buffer id out of range")?;
            is_const[b] = true;
            let raw = r.take(n.checked_mul(4).ok_or("blob: size overflow")?)?;
            for (d, c) in bufs[b].iter_mut().zip(raw.chunks_exact(4)) { *d = f32::from_le_bytes([c[0], c[1], c[2], c[3]]); }
        }
        let mut vals = Vec::new();
        for _ in 0..r.count(12)? {
            let (buf, off, rank) = (r.usize()?, r.usize()?, r.usize()?);
            if rank > MAX_RANK + 1 { return Err("blob: rank too large".into()); }
            let mut shape = Vec::with_capacity(rank);
            for _ in 0..rank { shape.push(r.usize()?); }
            let len = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or("blob: shape overflow")?;
            let size = *sizes.get(buf).ok_or("blob: value buffer id out of range")?;
            if off.checked_add(len).map_or(true, |e| e > size) { return Err("blob: value exceeds its buffer".into()); }
            vals.push(Val { buf, off, len, shape });
        }
        let ids = |r: &mut Rd| -> Result<Vec<usize>, String> {
            let mut v = Vec::new();
            for _ in 0..r.count(4)? {
                let i = r.usize()?;
                if i >= vals.len() { return Err("blob: value id out of range".into()); }
                v.push(i);
            }
            Ok(v)
        };
        let inputs = ids(&mut r)?;
        let outputs = ids(&mut r)?;
        let mut nodes = Vec::new();
        for _ in 0..r.count(8)? {
            let (op, ni, no, na) = (r.u16()?, r.u16()? as usize, r.u16()? as usize, r.u16()? as usize);
            if ni > MAX_INPUTS || no != 1 { return Err("blob: unsupported node arity".into()); }
            let mut ins = Vec::with_capacity(ni);
            for _ in 0..ni {
                let i = r.usize()?;
                if i >= vals.len() { return Err("blob: node input out of range".into()); }
                ins.push(i);
            }
            let out = r.usize()?;
            if out >= vals.len() { return Err("blob: node output out of range".into()); }
            let mut at = Vec::with_capacity(na);
            for _ in 0..na { at.push(r.i32()?); }
            let ishapes: Vec<&[usize]> = ins.iter().map(|&i| vals[i].shape.as_slice()).collect();
            let op = build_op(op, &at, &ishapes, &vals[out].shape).map_err(|e| format!("blob: node {}: {e}", nodes.len()))?;
            // the output buffer is moved out while the node runs, so no input may live in it
            if ins.iter().any(|&i| vals[i].buf == vals[out].buf) { return Err("blob: node reads its own output buffer".into()); }
            nodes.push(Node { op, ins, out });
        }
        if r.p != blob.len() { return Err("blob: trailing bytes".into()); }
        for (idx, node) in nodes.iter_mut().enumerate() {
            if let Op::Conv { ci, co, k, wpack, .. } = &mut node.op {
                let wv = &vals[node.ins[1]];
                if !is_const[wv.buf] { return Err(format!("blob: node {idx}: convolution weights must be constants")); }
                *wpack = pack_conv_weights(&bufs[wv.buf][wv.off..wv.off + wv.len], *ci, *co, *k);
            }
        }
        Ok(Net { bufs, vals, nodes, inputs, outputs })
    }

    pub fn n_inputs(&self) -> usize { self.inputs.len() }
    pub fn n_outputs(&self) -> usize { self.outputs.len() }
    pub fn input_len(&self, i: usize) -> usize { self.inputs.get(i).map_or(0, |&v| self.vals[v].len) }
    pub fn output_len(&self, i: usize) -> usize { self.outputs.get(i).map_or(0, |&v| self.vals[v].len) }

    pub fn input_mut(&mut self, i: usize) -> &mut [f32] {
        match self.inputs.get(i) {
            Some(&v) => { let Val { buf, off, len, .. } = self.vals[v]; &mut self.bufs[buf][off..off + len] }
            None => &mut [],
        }
    }

    pub fn output(&self, i: usize) -> &[f32] {
        match self.outputs.get(i) {
            Some(&v) => { let Val { buf, off, len, .. } = self.vals[v]; &self.bufs[buf][off..off + len] }
            None => &[],
        }
    }

    /// Copy output `from` into input `to` (state carried to the next call); lengths must match, else nothing happens.
    pub fn feed_back(&mut self, from: usize, to: usize) {
        let (Some(&o), Some(&i)) = (self.outputs.get(from), self.inputs.get(to)) else { return };
        let (o, i) = (&self.vals[o], &self.vals[i]);
        if o.len != i.len { return; }
        if o.buf == i.buf {
            self.bufs[o.buf].copy_within(o.off..o.off + o.len, i.off);
        } else {
            let mut dst = mem::take(&mut self.bufs[i.buf]);
            dst[i.off..i.off + i.len].copy_from_slice(&self.bufs[o.buf][o.off..o.off + o.len]);
            self.bufs[i.buf] = dst;
        }
    }

    pub fn run(&mut self) {
        for node in &mut self.nodes {
            let ov = &self.vals[node.out];
            let mut ob = mem::take(&mut self.bufs[ov.buf]);
            let mut args: [&[f32]; MAX_INPUTS] = [&[]; MAX_INPUTS];
            for (a, &v) in args.iter_mut().zip(&node.ins) {
                let iv = &self.vals[v];
                *a = &self.bufs[iv.buf][iv.off..iv.off + iv.len];
            }
            exec(&mut node.op, &args[..node.ins.len()], &mut ob[ov.off..ov.off + ov.len]);
            self.bufs[ov.buf] = ob;
        }
    }
}

fn attr<const N: usize>(at: &[i32]) -> Result<[i32; N], String> {
    if at.len() != N { return Err(format!("expected {N} attributes, got {}", at.len())); }
    let mut a = [0; N];
    a.copy_from_slice(at);
    Ok(a)
}

fn axis_of(a: i32, rank: usize) -> Result<usize, String> {
    usize::try_from(a).ok().filter(|&x| x < rank).ok_or_else(|| "axis out of range".to_string())
}

/// Row-major strides of a shape right-aligned to 4 dims, with 0 where the dim is broadcast against `out`.
fn bcast_strides(s: &[usize], out: &[usize; 4]) -> Result<[usize; 4], String> {
    let d = dims4(s)?;
    let mut st = [0usize; 4];
    let mut acc = 1usize;
    for i in (0..4).rev() {
        if d[i] == out[i] { st[i] = if d[i] == 1 { 0 } else { acc }; } else if d[i] == 1 { st[i] = 0; } else { return Err("shapes do not broadcast".into()); }
        acc *= d[i];
    }
    Ok(st)
}

fn build_op(op: u16, at: &[i32], ins: &[&[usize]], out: &[usize]) -> Result<Op, String> {
    let need = |n: usize| if ins.len() == n { Ok(()) } else { Err(format!("expected {n} inputs")) };
    let n_out = numel(out);
    match op {
        code::SLICE => {
            need(1)?;
            let [ax, start, len] = attr::<3>(at)?;
            let x = ins[0];
            let ax = axis_of(ax, x.len())?;
            let (start, len) = (uattr(start)?, uattr(len)?);
            if start.checked_add(len).map_or(true, |e| e > x[ax]) || !product_is(n_out, &[numel(&x[..ax]), len, numel(&x[ax + 1..])]) { return Err("slice shape mismatch".into()); }
            Ok(Op::Slice { outer: numel(&x[..ax]), dim: x[ax], inner: numel(&x[ax + 1..]), start, len })
        }
        code::CONCAT => {
            let [ax] = attr::<1>(at)?;
            if ins.is_empty() { return Err("concat of nothing".into()); }
            let ax = axis_of(ax, ins[0].len())?;
            let outer = numel(&ins[0][..ax]);
            let inner = numel(&ins[0][ax + 1..]);
            let mut chunks = Vec::new();
            for s in ins {
                if s.len() != ins[0].len() || numel(&s[..ax]) != outer || numel(&s[ax + 1..]) != inner { return Err("concat shape mismatch".into()); }
                chunks.push(s[ax] * inner);
            }
            if !product_is(n_out, &[chunks.iter().sum::<usize>(), outer]) { return Err("concat output size".into()); }
            Ok(Op::Concat { outer, chunks })
        }
        code::ADD | code::SUB | code::MUL | code::DIV => {
            need(2)?;
            let dims = dims4(out)?;
            let (sa, sb) = (bcast_strides(ins[0], &dims)?, bcast_strides(ins[1], &dims)?);
            let kind = match op { code::ADD => Bin::Add, code::SUB => Bin::Sub, code::MUL => Bin::Mul, _ => Bin::Div };
            Ok(Op::Binary { kind, dims, sa, sb })
        }
        code::SIGMOID | code::TANH | code::SILU | code::CLIP | code::POW => {
            need(1)?;
            if numel(ins[0]) != n_out { return Err("elementwise size mismatch".into()); }
            Ok(match op {
                code::SIGMOID => Op::Unary(Un::Sigmoid),
                code::TANH => Op::Unary(Un::Tanh),
                code::SILU => Op::Unary(Un::Silu),
                code::CLIP => { let [lo, hi] = attr::<2>(at)?; Op::Clip { lo: bits(lo), hi: bits(hi) } }
                _ => { let [e] = attr::<1>(at)?; Op::Pow(bits(e)) }
            })
        }
        code::SOFTMAX => {
            need(1)?;
            let [ax] = attr::<1>(at)?;
            let x = ins[0];
            if axis_of(ax, x.len())? + 1 != x.len() || numel(x) != n_out { return Err("softmax: last axis only".into()); }
            let n = x[x.len() - 1];
            Ok(Op::Softmax { rows: numel(&x[..x.len() - 1]), n })
        }
        code::MATMUL => {
            need(2)?;
            let (a, b) = (ins[0], ins[1]);
            if a.len() < 2 || b.len() < 2 { return Err("matmul needs rank >= 2".into()); }
            let (m, k, n) = (a[a.len() - 2], a[a.len() - 1], b[b.len() - 1]);
            if b[b.len() - 2] != k { return Err("matmul inner dims".into()); }
            let batch = numel(&a[..a.len() - 2]);
            let bb = numel(&b[..b.len() - 2]);
            let b_batched = bb != 1;
            if bb != 1 && bb != batch { return Err("matmul batch dims".into()); }
            if !product_is(n_out, &[batch, m, n]) { return Err("matmul output size".into()); }
            Ok(Op::MatMul { batch, m, k, n, b_batched })
        }
        code::CONV => {
            if ins.len() != 2 && ins.len() != 3 { return Err("conv inputs".into()); }
            let [stride] = attr::<1>(at)?;
            let (x, w) = (ins[0], ins[1]);
            if x.len() != 3 || x[0] != 1 || w.len() != 3 || w[1] != x[1] || stride < 1 { return Err("conv shapes".into()); }
            let (ci, t_in, co, k, stride) = (x[1], x[2], w[0], w[2], uattr(stride)?);
            if k == 0 || t_in < k { return Err("conv kernel".into()); }
            let t_out = (t_in - k) / stride + 1;
            if ins.len() == 3 && numel(ins[2]) != co { return Err("conv bias".into()); }
            if !product_is(n_out, &[co, t_out]) { return Err("conv output size".into()); }
            Ok(Op::Conv { ci, t_in, co, k, stride, t_out, bias: ins.len() == 3, wpack: Vec::new() })
        }
        code::CONV_TRANSPOSE => {
            if ins.len() != 2 && ins.len() != 3 { return Err("convtranspose inputs".into()); }
            let [stride, pl, pr] = attr::<3>(at)?;
            let (x, w) = (ins[0], ins[1]);
            if x.len() != 3 || x[0] != 1 || w.len() != 3 || w[0] != x[1] || stride < 1 || x[2] == 0 { return Err("convtranspose shapes".into()); }
            let (ci, t_in, co, k, stride) = (x[1], x[2], w[1], w[2], uattr(stride)?);
            let (pl, pr) = (uattr(pl)?, uattr(pr)?);
            let full = (t_in - 1).checked_mul(stride).and_then(|v| v.checked_add(k)).ok_or("convtranspose size")?;
            let t_out = pl.checked_add(pr).and_then(|p| full.checked_sub(p)).ok_or("convtranspose padding")?;
            if ins.len() == 3 && numel(ins[2]) != co { return Err("convtranspose bias".into()); }
            if !product_is(n_out, &[co, t_out]) { return Err("convtranspose output size".into()); }
            Ok(Op::ConvTranspose { ci, t_in, co, k, stride, pad_l: pl, t_out, bias: ins.len() == 3 })
        }
        code::REDUCE_L2 => {
            need(1)?;
            let [ax] = attr::<1>(at)?;
            let x = ins[0];
            let ax = axis_of(ax, x.len())?;
            let (outer, inner) = (numel(&x[..ax]), numel(&x[ax + 1..]));
            if !product_is(n_out, &[outer, inner]) { return Err("reducel2 output size".into()); }
            Ok(Op::ReduceL2 { outer, n: x[ax], inner })
        }
        code::TRANSPOSE => {
            need(1)?;
            let x = ins[0];
            if at.len() != x.len() || x.len() > MAX_RANK { return Err("transpose rank".into()); }
            let r = x.len();
            let pad = 4 - r;
            let xd = dims4(x)?;
            let mut istr = [1usize; 4];
            for i in (0..3).rev() { istr[i] = istr[i + 1] * xd[i + 1]; }
            let mut perm = [0usize, 1, 2, 3];
            let mut seen = [false; 4];
            for (i, &p) in at.iter().enumerate() {
                let p = axis_of(p, r)?;
                if seen[p] { return Err("transpose perm repeats".into()); }
                seen[p] = true;
                perm[pad + i] = pad + p;
            }
            let dims = [xd[perm[0]], xd[perm[1]], xd[perm[2]], xd[perm[3]]];
            let src = [istr[perm[0]], istr[perm[1]], istr[perm[2]], istr[perm[3]]];
            if numel(&dims) != n_out { return Err("transpose output size".into()); }
            Ok(Op::Transpose { dims, src })
        }
        code::PAD => {
            need(1)?;
            let x = ins[0];
            if at.len() != 2 * x.len() || x.len() > MAX_RANK || at.iter().any(|&p| p < 0) { return Err("pad attributes".into()); }
            let (inp, o) = (dims4(x)?, dims4(out)?);
            let off = 4 - x.len();
            let mut begin = [0usize; 4];
            for i in 0..x.len() {
                let (b, e) = (uattr(at[i])?, uattr(at[x.len() + i])?);
                begin[off + i] = b;
                if b.checked_add(e).and_then(|p| p.checked_add(inp[off + i])) != Some(o[off + i]) { return Err("pad output shape".into()); }
            }
            Ok(Op::Pad { inp, out: o, begin })
        }
        code::DFT_FWD => {
            need(1)?;
            let [n] = attr::<1>(at)?;
            let n = uattr(n)?;
            if n == 0 || numel(ins[0]) % n != 0 { return Err("dft length".into()); }
            let batch = numel(ins[0]) / n;
            if !product_is(n_out, &[batch, 2, n / 2 + 1]) { return Err("dft output size".into()); }
            let fft = Fft::new(n)?;
            Ok(Op::DftFwd { batch, n, fft })
        }
        code::DFT_INV_RE => {
            need(1)?;
            let [n] = attr::<1>(at)?;
            let n = uattr(n)?;
            let x = ins[0];
            if x.len() != 3 || x[2] != 2 || x[1] > n || n == 0 { return Err("inverse dft input".into()); }
            let (batch, rows) = (x[0], x[1]);
            if !product_is(n_out, &[batch, n]) { return Err("inverse dft output size".into()); }
            let fft = Fft::new(n)?;
            Ok(Op::DftInvRe { batch, n, rows, fft })
        }
        _ => Err(format!("unknown op code {op}")),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// execution. Every function below relies on the sizes validated in `build_op`.

fn exec(op: &mut Op, x: &[&[f32]], out: &mut [f32]) {
    match op {
        Op::DftFwd { batch, n, fft } => {
            let w = 2 * (*n / 2 + 1);
            for b in 0..*batch { fft.real_forward(&x[0][b * *n..(b + 1) * *n], &mut out[b * w..(b + 1) * w]); }
        }
        Op::DftInvRe { batch, n, rows, fft } => {
            for b in 0..*batch { fft.inverse_real_part(&x[0][b * 2 * *rows..(b + 1) * 2 * *rows], &mut out[b * *n..(b + 1) * *n]); }
        }
        other => exec_pure(other, x, out),
    }
}

fn exec_pure(op: &Op, x: &[&[f32]], out: &mut [f32]) {
    match op {
        Op::Slice { outer, dim, inner, start, len } => {
            let row = len * inner;
            for o in 0..*outer {
                let s = (o * dim + start) * inner;
                out[o * row..(o + 1) * row].copy_from_slice(&x[0][s..s + row]);
            }
        }
        Op::Concat { outer, chunks } => {
            let per: usize = chunks.iter().sum();
            for o in 0..*outer {
                let mut at = o * per;
                for (inp, &c) in x.iter().zip(chunks) {
                    out[at..at + c].copy_from_slice(&inp[o * c..(o + 1) * c]);
                    at += c;
                }
            }
        }
        Op::Binary { kind, dims, sa, sb } => binary(*kind, dims, sa, sb, x[0], x[1], out),
        Op::Unary(Un::Sigmoid) => for (o, &v) in out.iter_mut().zip(x[0]) { *o = sigmoid(v); },
        Op::Unary(Un::Tanh) => for (o, &v) in out.iter_mut().zip(x[0]) { *o = tanh(v); },
        Op::Unary(Un::Silu) => for (o, &v) in out.iter_mut().zip(x[0]) { *o = v * sigmoid(v); },
        Op::Clip { lo, hi } => for (o, &v) in out.iter_mut().zip(x[0]) { *o = v.max(*lo).min(*hi); },
        Op::Pow(e) => for (o, &v) in out.iter_mut().zip(x[0]) { *o = v.powf(*e); },
        Op::Softmax { rows, n } => {
            for r in 0..*rows {
                let (src, dst) = (&x[0][r * n..(r + 1) * n], &mut out[r * n..(r + 1) * n]);
                let mx = lanes4(src, f32::NEG_INFINITY, |a, v| if v > a { v } else { a }, |a, b| if b > a { b } else { a });
                for (d, &v) in dst.iter_mut().zip(src) { *d = exp(v - mx); }
                let inv = 1.0 / lanes4(dst, 0.0, |a, v| a + v, |a, b| a + b);
                for d in dst.iter_mut() { *d *= inv; }
            }
        }
        Op::MatMul { batch, m, k, n, b_batched } => {
            for b in 0..*batch {
                let bm = if *b_batched { &x[1][b * k * n..(b + 1) * k * n] } else { x[1] };
                gemm(&x[0][b * m * k..(b + 1) * m * k], bm, &mut out[b * m * n..(b + 1) * m * n], *m, *k, *n);
            }
        }
        Op::Conv { ci, t_in, co, k, stride, t_out, bias, wpack } => conv(x[0], wpack, if *bias { Some(x[2]) } else { None }, out, (*ci, *t_in, *co, *k, *stride, *t_out)),
        Op::ConvTranspose { ci, t_in, co, k, stride, pad_l, t_out, bias } => {
            for o in 0..*co {
                let orow = &mut out[o * t_out..(o + 1) * t_out];
                orow.fill(if *bias { x[2][o] } else { 0.0 });
                for c in 0..*ci {
                    let w = &x[1][(c * co + o) * k..(c * co + o + 1) * k];
                    for (t, &xv) in x[0][c * t_in..(c + 1) * t_in].iter().enumerate() {
                        let base = (t * stride).wrapping_sub(*pad_l); // wraps for t * stride < pad_l: handled below
                        if t * stride >= *pad_l && base + k <= *t_out {
                            for (d, &wv) in orow[base..base + k].iter_mut().zip(w) { *d += xv * wv; }
                        } else {
                            for (tap, &wv) in w.iter().enumerate() {
                                let pos = (t * stride + tap).wrapping_sub(*pad_l);
                                if pos < *t_out { orow[pos] += xv * wv; }
                            }
                        }
                    }
                }
            }
        }
        Op::ReduceL2 { outer, n, inner } => {
            for o in 0..*outer {
                for i in 0..*inner {
                    let mut s = 0.0f32;
                    for j in 0..*n { let v = x[0][(o * n + j) * inner + i]; s += v * v; }
                    out[o * inner + i] = s.sqrt();
                }
            }
        }
        Op::Transpose { dims, src } => {
            let mut at = 0;
            for i0 in 0..dims[0] {
                for i1 in 0..dims[1] {
                    for i2 in 0..dims[2] {
                        let base = i0 * src[0] + i1 * src[1] + i2 * src[2];
                        for i3 in 0..dims[3] { out[at] = x[0][base + i3 * src[3]]; at += 1; }
                    }
                }
            }
        }
        Op::Pad { inp, out: od, begin } => {
            out.fill(0.0);
            for i0 in 0..inp[0] {
                for i1 in 0..inp[1] {
                    for i2 in 0..inp[2] {
                        let s = ((i0 * inp[1] + i1) * inp[2] + i2) * inp[3];
                        let d = (((i0 + begin[0]) * od[1] + i1 + begin[1]) * od[2] + i2 + begin[2]) * od[3] + begin[3];
                        out[d..d + inp[3]].copy_from_slice(&x[0][s..s + inp[3]]);
                    }
                }
            }
        }
        Op::DftFwd { .. } | Op::DftInvRe { .. } => {} // handled in `exec` (they own scratch space)
    }
}

/// exp(x) to about 1e-7 relative error, branch-free so loops over it vectorise (std's `expf` is a scalar libm call).
/// Cephes `expf`: x = n ln2 + r, exp(r) by a degree-6 polynomial, scaled by 2^n through the exponent bits. The input
/// is clamped to [-87, 88], so the result never overflows or underflows to a denormal; NaN stays NaN.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = if x < -87.0 { -87.0 } else if x > 88.0 { 88.0 } else { x };
    const MAGIC: f32 = 12582912.0; // 1.5 * 2^23: adding it rounds to an integer held in the low mantissa bits
    let t = x * std::f32::consts::LOG2_E + MAGIC;
    let n = t - MAGIC;
    let ni = (t.to_bits() as i32).wrapping_sub(0x4B40_0000);
    let r = (x - n * 0.693_359_375) + n * 2.121_944_4e-4;
    let p = ((((1.987_569_15e-4 * r + 1.398_199_950_7e-3) * r + 8.333_451_907_3e-3) * r + 4.166_579_589_4e-2) * r + 1.666_666_545_9e-1) * r + 5.000_000_120_1e-1;
    (p * r * r + r + 1.0) * f32::from_bits((ni.wrapping_add(127) as u32) << 23)
}

/// Reduce `x` with four independent accumulators (no long dependency chain), then combine them.
#[inline(always)]
fn lanes4(x: &[f32], init: f32, step: impl Fn(f32, f32) -> f32, join: impl Fn(f32, f32) -> f32) -> f32 {
    let mut acc = [init; 4];
    let mut it = x.chunks_exact(4);
    for c in &mut it { for (a, &v) in acc.iter_mut().zip(c) { *a = step(*a, v); } }
    let mut r = join(join(acc[0], acc[1]), join(acc[2], acc[3]));
    for &v in it.remainder() { r = step(r, v); }
    r
}

fn sigmoid(v: f32) -> f32 { 1.0 / (1.0 + exp(-v)) }

fn tanh(v: f32) -> f32 { 1.0 - 2.0 / (1.0 + exp(2.0 * v)) }

fn binary(kind: Bin, dims: &[usize; 4], sa: &[usize; 4], sb: &[usize; 4], a: &[f32], b: &[f32], out: &mut [f32]) {
    let f = |x: f32, y: f32| match kind { Bin::Add => x + y, Bin::Sub => x - y, Bin::Mul => x * y, Bin::Div => x / y };
    if sa == sb && sa[3] == 1 && out.len() == a.len() && out.len() == b.len() {
        for ((o, &x), &y) in out.iter_mut().zip(a).zip(b) { *o = f(x, y); }
        return;
    }
    let inner = dims[3];
    let mut at = 0;
    for i0 in 0..dims[0] {
        for i1 in 0..dims[1] {
            for i2 in 0..dims[2] {
                let ba = i0 * sa[0] + i1 * sa[1] + i2 * sa[2];
                let bb = i0 * sb[0] + i1 * sb[1] + i2 * sb[2];
                let orow = &mut out[at..at + inner];
                match (sa[3], sb[3]) {
                    (1, 1) => for ((o, &x), &y) in orow.iter_mut().zip(&a[ba..ba + inner]).zip(&b[bb..bb + inner]) { *o = f(x, y); },
                    (1, _) => { let y = b[bb]; for (o, &x) in orow.iter_mut().zip(&a[ba..ba + inner]) { *o = f(x, y); } }
                    (_, 1) => { let x = a[ba]; for (o, &y) in orow.iter_mut().zip(&b[bb..bb + inner]) { *o = f(x, y); } }
                    _ => { let (x, y) = (a[ba], b[bb]); orow.fill(f(x, y)); }
                }
                at += inner;
            }
        }
    }
}

/// out[m,n] = a[m,k] x b[k,n]. A tile of R rows x W columns accumulates in registers over the whole k loop, so
/// each loaded `b` vector is used R times.
fn gemm(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    let mut i = 0;
    while i + 4 <= m { gemm_rows::<4>(a, b, out, i, k, n); i += 4; }
    while i < m { gemm_rows::<1>(a, b, out, i, k, n); i += 1; }
}

fn gemm_rows<const R: usize>(a: &[f32], b: &[f32], out: &mut [f32], i: usize, k: usize, n: usize) {
    let mut j = 0;
    while j + 8 <= n { gemm_tile::<R, 8>(a, b, out, i, j, k, n); j += 8; }
    while j + 4 <= n { gemm_tile::<R, 4>(a, b, out, i, j, k, n); j += 4; }
    while j < n { gemm_tile::<R, 1>(a, b, out, i, j, k, n); j += 1; }
}

#[inline(always)]
fn gemm_tile<const R: usize, const W: usize>(a: &[f32], b: &[f32], out: &mut [f32], i: usize, j: usize, k: usize, n: usize) {
    let arows: [&[f32]; R] = std::array::from_fn(|r| &a[(i + r) * k..(i + r + 1) * k]);
    let mut acc = [[0.0f32; W]; R];
    for (p, brow) in b.chunks_exact(n).take(k).enumerate() {
        let bs = &brow[j..j + W];
        for r in 0..R {
            let av = arows[r][p];
            for (c, &bv) in acc[r].iter_mut().zip(bs) { *c += av * bv; }
        }
    }
    for r in 0..R { out[(i + r) * n + j..(i + r) * n + j + W].copy_from_slice(&acc[r]); }
}

/// Output channels are processed in groups of up to 4. Weights [co, ci, k] are regrouped so that one group's
/// weights for a given (input channel, tap) are adjacent: group `g` (channels 4g..) starts at `4*g*ci*k` and holds
/// `[ci][k][rows in the group]`.
fn pack_conv_weights(w: &[f32], ci: usize, co: usize, k: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; co * ci * k];
    for o in 0..co {
        let (g, r) = (o / 4, o % 4);
        let rows = (co - g * 4).min(4);
        for c in 0..ci {
            for tap in 0..k { out[g * 4 * ci * k + (c * k + tap) * rows + r] = w[(o * ci + c) * k + tap]; }
        }
    }
    out
}

/// 1-D convolution, input [ci, t_in], packed weights (see `pack_conv_weights`), no padding.
/// `dims` = (ci, t_in, co, k, stride, t_out).
fn conv(x: &[f32], wp: &[f32], bias: Option<&[f32]>, out: &mut [f32], dims: (usize, usize, usize, usize, usize, usize)) {
    let (ci, t_in, co, k, stride, t_out) = dims;
    let d = (ci, t_in, k, stride, t_out);
    let mut o = 0;
    while o + 4 <= co { conv_rows::<4>(x, wp, bias, out, o, d); o += 4; }
    match co - o {
        3 => conv_rows::<3>(x, wp, bias, out, o, d),
        2 => conv_rows::<2>(x, wp, bias, out, o, d),
        1 => conv_rows::<1>(x, wp, bias, out, o, d),
        _ => {}
    }
}

type ConvDims = (usize, usize, usize, usize, usize);

fn conv_rows<const R: usize>(x: &[f32], wp: &[f32], bias: Option<&[f32]>, out: &mut [f32], o: usize, d: ConvDims) {
    let (ci, _, k, _, t_out) = d;
    let wg = &wp[o * ci * k..(o + R) * ci * k];
    let b0: [f32; R] = std::array::from_fn(|r| bias.map_or(0.0, |b| b[o + r]));
    let mut t = 0;
    while t + 8 <= t_out { conv_tile::<R, 8>(x, wg, &b0, out, o, t, d); t += 8; }
    while t + 4 <= t_out { conv_tile::<R, 4>(x, wg, &b0, out, o, t, d); t += 4; }
    while t < t_out { conv_tile::<R, 1>(x, wg, &b0, out, o, t, d); t += 1; }
}

/// R output channels x W output positions accumulate in registers over all (input channel, tap) pairs.
#[inline(always)]
fn conv_tile<const R: usize, const W: usize>(x: &[f32], wg: &[f32], b0: &[f32; R], out: &mut [f32], o: usize, t: usize, d: ConvDims) {
    let (ci, t_in, k, stride, t_out) = d;
    let mut acc = [[0.0f32; W]; R];
    for r in 0..R { acc[r] = [b0[r]; W]; }
    if stride == 1 {
        // one slice per input channel covering every tap's window, one chunk of R weights per tap
        for (xrow, wc) in x.chunks_exact(t_in).zip(wg.chunks_exact(k * R)).take(ci) {
            let xr = &xrow[t..t + W + k - 1];
            for (xs, wt) in xr.windows(W).zip(wc.chunks_exact(R)) {
                for r in 0..R {
                    let wv = wt[r];
                    for (a, &xv) in acc[r].iter_mut().zip(xs) { *a += wv * xv; }
                }
            }
        }
    } else {
        for (xrow, wc) in x.chunks_exact(t_in).zip(wg.chunks_exact(k * R)).take(ci) {
            for (tap, wt) in wc.chunks_exact(R).enumerate() {
                let s = t * stride + tap;
                for r in 0..R {
                    for (j, a) in acc[r].iter_mut().enumerate() { *a += wt[r] * xrow[s + j * stride]; }
                }
            }
        }
    }
    for r in 0..R { out[(o + r) * t_out + t..(o + r) * t_out + t + W].copy_from_slice(&acc[r]); }
}

/// Radix-2 complex FFT of a fixed power-of-two length with its own scratch space (the network needs a real forward
/// transform and the real part of a zero-padded inverse, both of length 512; a 512 x 514 matrix product would cost
/// 20x more and stream a megabyte of tables per hop).
struct Fft { n: usize, rev: Vec<usize>, cos: Vec<f32>, sin: Vec<f32>, re: Vec<f32>, im: Vec<f32> }

impl Fft {
    fn new(n: usize) -> Result<Fft, String> {
        if n < 2 || !n.is_power_of_two() || n > 1 << 20 { return Err("dft length must be a power of two".into()); }
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let ang = |j: usize| std::f64::consts::TAU * j as f64 / n as f64;
        Ok(Fft { n, rev, cos: (0..n / 2).map(|j| ang(j).cos() as f32).collect(), sin: (0..n / 2).map(|j| ang(j).sin() as f32).collect(), re: vec![0.0; n], im: vec![0.0; n] })
    }

    /// In place on `re`/`im`, which hold the input in bit-reversed order. `inverse` flips the twiddle sign (no scaling).
    fn butterflies(&mut self, inverse: bool) {
        let n = self.n;
        let mut len = 2;
        while len <= n {
            let (half, step) = (len / 2, n / len);
            for start in (0..n).step_by(len) {
                let (lo_re, hi_re) = self.re[start..start + len].split_at_mut(half);
                let (lo_im, hi_im) = self.im[start..start + len].split_at_mut(half);
                for j in 0..half {
                    let (c, s) = (self.cos[j * step], if inverse { self.sin[j * step] } else { -self.sin[j * step] });
                    let (vr, vi) = (hi_re[j] * c - hi_im[j] * s, hi_re[j] * s + hi_im[j] * c);
                    let (ur, ui) = (lo_re[j], lo_im[j]);
                    lo_re[j] = ur + vr; lo_im[j] = ui + vi;
                    hi_re[j] = ur - vr; hi_im[j] = ui - vi;
                }
            }
            len *= 2;
        }
    }

    /// `x`: n real samples; `out`: bins 0..=n/2 as (re, im) pairs.
    fn real_forward(&mut self, x: &[f32], out: &mut [f32]) {
        self.im.fill(0.0);
        for (&r, &v) in self.rev.iter().zip(x) { self.re[r] = v; }
        // `rev` is a permutation, so every slot of `re` was written above (x has n samples)
        self.butterflies(false);
        for (k, o) in out.chunks_exact_mut(2).enumerate() { o[0] = self.re[k]; o[1] = self.im[k]; }
    }

    /// `x`: `rows` complex bins as (re, im) pairs, bins `rows..n` are zero; `out`: n real samples, scaled by 1/n.
    fn inverse_real_part(&mut self, x: &[f32], out: &mut [f32]) {
        self.re.fill(0.0);
        self.im.fill(0.0);
        for (k, c) in x.chunks_exact(2).enumerate() { let r = self.rev[k]; self.re[r] = c[0]; self.im[r] = c[1]; }
        self.butterflies(true);
        let scale = 1.0 / self.n as f32;
        for (o, &v) in out.iter_mut().zip(&self.re) { *o = v * scale; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// small deterministic pseudo-random f32 in [-1, 1)
    fn rnd(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n).map(|_| { s = s.wrapping_mul(1664525).wrapping_add(1013904223); (s >> 8) as f32 / 8388608.0 - 1.0 }).collect()
    }

    #[test]
    fn exp_sigmoid_tanh_are_accurate_and_total() {
        let mut worst = [0f64; 3];
        for i in -1950..=1950 { // |x| <= 85: inside the clamp
            let x = i as f32 * 0.0437;
            let e = exp(x) as f64 / (x as f64).exp() - 1.0;
            worst[0] = worst[0].max(e.abs());
            worst[1] = worst[1].max((sigmoid(x) as f64 - 1.0 / (1.0 + (-(x as f64)).exp())).abs());
            worst[2] = worst[2].max((tanh(x) as f64 - (x as f64).tanh()).abs());
        }
        println!("exp rel {:.2e}, sigmoid abs {:.2e}, tanh abs {:.2e}", worst[0], worst[1], worst[2]);
        assert!(worst[0] < 3e-7 && worst[1] < 3e-7 && worst[2] < 3e-7, "{worst:?}");
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
            let _ = (exp(x), sigmoid(x), tanh(x));
        }
        assert!(sigmoid(f32::INFINITY) == 1.0 && sigmoid(f32::NEG_INFINITY) < 1e-30 && tanh(f32::INFINITY) == 1.0 && tanh(f32::NEG_INFINITY) == -1.0);
        assert!(exp(f32::NAN).is_nan());
    }

    #[test]
    fn fft_matches_a_direct_dft() {
        let n = 64;
        let x = rnd(n, 1);
        let mut f = Fft::new(n).unwrap();
        let mut out = vec![0f32; 2 * (n / 2 + 1)];
        f.real_forward(&x, &mut out);
        for k in 0..=n / 2 {
            let (mut re, mut im) = (0f64, 0f64);
            for (t, &v) in x.iter().enumerate() {
                let a = std::f64::consts::TAU * (k * t) as f64 / n as f64;
                re += v as f64 * a.cos(); im -= v as f64 * a.sin();
            }
            assert!((out[2 * k] as f64 - re).abs() < 1e-4 && (out[2 * k + 1] as f64 - im).abs() < 1e-4, "bin {k}");
        }
        // inverse (real part) of 20 bins, the rest zero
        let rows = 20;
        let z = rnd(2 * rows, 2);
        let mut y = vec![0f32; n];
        f.inverse_real_part(&z, &mut y);
        for t in 0..n {
            let mut re = 0f64;
            for k in 0..rows {
                let a = std::f64::consts::TAU * (k * t) as f64 / n as f64;
                re += z[2 * k] as f64 * a.cos() - z[2 * k + 1] as f64 * a.sin();
            }
            assert!((y[t] as f64 - re / n as f64).abs() < 1e-5, "sample {t}");
        }
        assert!(Fft::new(48).is_err() && Fft::new(1).is_err());
    }

    #[test]
    fn gemm_matches_a_naive_product_for_every_tile_shape() {
        for (m, k, n) in [(1, 1, 1), (5, 7, 13), (4, 9, 8), (7, 3, 36), (36, 12, 36), (9, 17, 5)] {
            let (a, b) = (rnd(m * k, 3), rnd(k * n, 4));
            let mut out = vec![0f32; m * n];
            gemm(&a, &b, &mut out, m, k, n);
            for i in 0..m { for j in 0..n {
                let want: f32 = (0..k).map(|p| a[i * k + p] * b[p * n + j]).sum();
                assert!((out[i * n + j] - want).abs() < 1e-5, "{m}x{k}x{n} at {i},{j}");
            } }
        }
    }

    #[test]
    fn conv_matches_a_naive_convolution_for_every_tile_shape() {
        for (ci, t_in, co, k, stride) in [(3, 20, 7, 3, 1), (5, 13, 4, 1, 1), (2, 40, 9, 2, 1), (3, 21, 6, 3, 2), (1, 9, 1, 3, 1), (4, 30, 3, 5, 1)] {
            let t_out = (t_in - k) / stride + 1;
            let (x, w, bias) = (rnd(ci * t_in, 5), rnd(co * ci * k, 6), rnd(co, 7));
            let mut out = vec![0f32; co * t_out];
            conv(&x, &pack_conv_weights(&w, ci, co, k), Some(&bias), &mut out, (ci, t_in, co, k, stride, t_out));
            for o in 0..co { for t in 0..t_out {
                let mut want = bias[o];
                for c in 0..ci { for tap in 0..k { want += w[(o * ci + c) * k + tap] * x[c * t_in + t * stride + tap]; } }
                assert!((out[o * t_out + t] - want).abs() < 1e-5, "ci {ci} co {co} k {k} stride {stride} at {o},{t}");
            } }
        }
    }
}
