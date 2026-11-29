#!/usr/bin/env python3
"""Convert a FastEnhancer streaming .onnx file into the small binary blob that `src/nnlite.rs` interprets.

    python3 -I onnx_to_blob.py fastenhancer_b.onnx ../assets/fastenhancer_b_dns16.bin [--check]

Needs `onnx`, `numpy` and (for --check) `onnxruntime`. The converter lowers the ONNX graph to a handful of f32 ops
with fully static shapes so the Rust side stays tiny:

  * Reshape / Squeeze / Unsqueeze / Gather / Split / SplitToSequence+SequenceAt / outer-1 Slice / reshape-like
    Transpose become zero-copy *views* (a value is a buffer id + element offset + shape), not nodes.
  * Conv `pads` become an explicit Pad node; Sigmoid followed by x*sigmoid(x) becomes one Silu node.
  * DFT (real forward, and the zero-padded complex inverse of which only the real part is used) become the
    DftFwd / DftInvRe nodes; the Rust side builds the cos/sin matrices from the length, so no tables are stored.
  * ScatterND over a contiguous run of rows becomes a Concat.
  * Every int64 shape / axis / index operand is folded here and never reaches the blob.
  * Nodes not reachable from the graph outputs are dropped.

Blob layout, all little-endian:

    magic    "CLNN" (4 bytes), u32 version = 1
    u32 n_bufs, then n_bufs x u32 numel                       storage buffers (f32 elements)
    u32 n_consts, then per constant: u32 buf, numel x f32      weights; every other buffer is scratch
    u32 n_vals,   then per value: u32 buf, u32 offset, u32 rank, rank x u32 dim     (offset in elements)
    u32 n_in,  n_in  x u32 value id                            graph inputs, in the ONNX order
    u32 n_out, n_out x u32 value id                            graph outputs, in the ONNX order
    u32 n_nodes, then per node: u16 op, u16 n_in, u16 n_out, u16 n_attr, n_in x u32, n_out x u32, n_attr x i32

Ops and attributes (floats are stored as their IEEE-754 bit pattern in an i32):

    0 Slice[axis,start,len]  1 Concat[axis]  2 Add  3 Sub  4 Mul  5 Div (numpy broadcasting, shapes from the values)
    6 Sigmoid  7 Tanh  8 Silu  9 Clip[min_bits,max_bits]  10 Pow[exp_bits]  11 Softmax[axis]  12 MatMul (batched,
    b batch dims equal to a's or absent)  13 Conv[stride] (input [ci,t], weights [co,ci,k], bias optional, no padding)
    14 ConvTranspose[stride,pad_begin,pad_end] (weights [ci,co,k])  15 ReduceL2[axis] (keepdims)  16 Transpose[perm..]
    17 Pad[begin_0..,end_0..] (zeros)  18 DftFwd[n] real [b,n,1] -> [b,n/2+1,2]
    19 DftInvRe[n] complex [b,rows,2] (rows <= n, rest zero) -> real part of the inverse DFT [b,n] (scaled by 1/n)
"""
import struct, sys, math
import numpy as np
import onnx
from onnx import numpy_helper as nh, shape_inference

OPS = dict(Slice=0, Concat=1, Add=2, Sub=3, Mul=4, Div=5, Sigmoid=6, Tanh=7, Silu=8, Clip=9, Pow=10, Softmax=11,
           MatMul=12, Conv=13, ConvTranspose=14, ReduceL2=15, Transpose=16, Pad=17, DftFwd=18, DftInvRe=19)
F32 = np.float32


def fbits(x):
    return struct.unpack('<i', struct.pack('<f', float(x)))[0]


class Val:
    """A view of `numel(shape)` consecutive f32 in buffer `buf` starting at element `off`."""
    def __init__(self, buf, off, shape):
        self.buf, self.off, self.shape = buf, off, tuple(int(d) for d in shape)

    @property
    def numel(self):
        return int(np.prod(self.shape, dtype=np.int64))

    def key(self):
        return (self.buf, self.off, self.shape)

    def view(self, shape):
        assert int(np.prod(shape, dtype=np.int64)) == self.numel, (self.shape, shape)
        return Val(self.buf, self.off, shape)


class Lowering:
    def __init__(self, model):
        model = shape_inference.infer_shapes(model)
        g = model.graph
        self.g = g
        self.init = {t.name: nh.to_array(t) for t in g.initializer}
        self.shape = {}
        for vi in list(g.value_info) + list(g.input) + list(g.output):
            self.shape[vi.name] = [d.dim_value for d in vi.type.tensor_type.shape.dim]
        self.nbuf = []          # numel per buffer
        self.consts = {}        # buf -> flat f32 array
        self.vals = {}          # onnx name -> Val
        self.const_vals = {}    # onnx name -> Val (cached weight buffers)
        self.seqs = {}          # sequence name -> (Val, axis)
        self.nodes = []         # (op, [Val], [Val], [int])
        self.gather_done = set()  # Gather outputs already resolved by the inverse-DFT lowering
        self.skipped_sig = {}   # sigmoid output name -> its input name (fused into Silu)
        self.users = {}
        for n in g.node:
            for i in n.input:
                self.users.setdefault(i, []).append(n)
        self.producer = {o: n for n in g.node for o in n.output}

    # ---- helpers
    def new_buf(self, numel):
        self.nbuf.append(int(numel))
        return len(self.nbuf) - 1

    def fresh(self, shape):
        return Val(self.new_buf(int(np.prod(shape, dtype=np.int64))), 0, shape)

    def emit(self, op, ins, out_shape, attrs=()):
        out = self.fresh(out_shape)
        self.nodes.append((OPS[op], list(ins), [out], [int(a) for a in attrs]))
        return out

    def ival(self, name):
        """int64 constant operand as a numpy array (folded, never emitted)."""
        a = self.init.get(name)
        assert a is not None, f'{name}: expected a constant'
        return a

    def val(self, name):
        if name in self.vals:
            return self.vals[name]
        a = self.init[name]
        assert a.dtype == np.float32, f'{name}: {a.dtype} constant used as data'
        if name not in self.const_vals:
            b = self.new_buf(a.size)
            self.consts[b] = a.astype(F32).reshape(-1)
            self.const_vals[name] = Val(b, 0, a.shape)
        return self.const_vals[name]

    def out_shape(self, name):
        s = self.shape[name]
        assert all(d > 0 for d in s), f'{name}: shape {s} not static'
        return s

    def slice_axis(self, v, axis, start, ln, out_shape):
        axis = axis % len(v.shape)
        dim = v.shape[axis]
        assert 0 <= start and start + ln <= dim
        if ln == dim:
            return v.view(out_shape)
        outer = int(np.prod(v.shape[:axis], dtype=np.int64))
        inner = int(np.prod(v.shape[axis + 1:], dtype=np.int64))
        if outer == 1:
            return Val(v.buf, v.off + start * inner, out_shape)
        return self.emit('Slice', [v], out_shape, [axis, start, ln])

    # ---- the lowering proper
    def run(self):
        g = self.g
        for i in g.input:
            s = self.out_shape(i.name)
            self.vals[i.name] = self.fresh(s)
        for n in g.node:
            getattr(self, 'op_' + n.op_type, self.unsupported)(n)
        for o in g.output:
            assert o.name in self.vals, o.name

    def unsupported(self, n):
        raise SystemExit(f'unsupported op {n.op_type}')

    def attr(self, n, name, default=None):
        for a in n.attribute:
            if a.name == name:
                return onnx.helper.get_attribute_value(a)
        return default

    def op_Concat(self, n):
        ins = [self.val(i) for i in n.input]
        o = n.output[0]
        self.vals[o] = self.emit('Concat', ins, self.out_shape(o), [self.attr(n, 'axis') % len(ins[0].shape)])

    def op_Slice(self, n):
        x = self.val(n.input[0])
        starts, ends = self.ival(n.input[1]), self.ival(n.input[2])
        axes = self.ival(n.input[3]) if len(n.input) > 3 and n.input[3] else np.arange(len(starts))
        steps = self.ival(n.input[4]) if len(n.input) > 4 and n.input[4] else np.ones(len(starts), np.int64)
        assert len(axes) == 1 and steps[0] == 1, 'only single-axis unit-step slices'
        ax = int(axes[0]) % len(x.shape)
        dim = x.shape[ax]
        s, e = int(starts[0]), int(ends[0])
        s = max(0, min(dim, s + dim if s < 0 else s))
        e = max(0, min(dim, e + dim if e < 0 else e))
        self.vals[n.output[0]] = self.slice_axis(x, ax, s, e - s, self.out_shape(n.output[0]))

    def alias(self, n):
        self.vals[n.output[0]] = self.val(n.input[0]).view(self.out_shape(n.output[0]))
    op_Reshape = op_Squeeze = op_Unsqueeze = alias

    def op_Gather(self, n):
        if n.output[0] in self.gather_done:
            return
        x = self.val(n.input[0])
        idx = self.ival(n.input[1])
        assert idx.ndim == 0
        ax = self.attr(n, 'axis', 0) % len(x.shape)
        i = int(idx)
        i = i + x.shape[ax] if i < 0 else i
        self.vals[n.output[0]] = self.slice_axis(x, ax, i, 1, self.out_shape(n.output[0]))

    def op_Split(self, n):
        x = self.val(n.input[0])
        ax = self.attr(n, 'axis', 0) % len(x.shape)
        k = len(n.output)
        assert len(n.input) == 1 and x.shape[ax] % k == 0
        step = x.shape[ax] // k
        for j, o in enumerate(n.output):
            self.vals[o] = self.slice_axis(x, ax, j * step, step, self.out_shape(o))

    def op_SplitToSequence(self, n):
        assert len(n.input) == 1 and self.attr(n, 'keepdims', 1) == 0
        x = self.val(n.input[0])
        self.seqs[n.output[0]] = (x, self.attr(n, 'axis', 0) % len(x.shape))

    def op_SequenceAt(self, n):
        x, ax = self.seqs[n.input[0]]
        i = int(self.ival(n.input[1]))
        shp = [d for k, d in enumerate(x.shape) if k != ax]
        self.vals[n.output[0]] = self.slice_axis(x, ax, i, 1, shp)

    def binary(self, name):
        def f(n):
            o = n.output[0]
            if name == 'Mul':   # x * sigmoid(x) -> Silu (the sigmoid node was skipped)
                for p, q in ((n.input[0], n.input[1]), (n.input[1], n.input[0])):
                    if q in self.skipped_sig and self.skipped_sig[q] == p:
                        self.vals[o] = self.emit('Silu', [self.val(p)], self.out_shape(o))
                        return
            a, b = self.val(n.input[0]), self.val(n.input[1])
            self.vals[o] = self.emit(name, [a, b], self.out_shape(o))
        return f

    def op_Sigmoid(self, n):
        x, y = n.input[0], n.output[0]
        us = self.users.get(y, [])
        if len(us) == 1 and us[0].op_type == 'Mul' and x in list(us[0].input):
            self.skipped_sig[y] = x
            return
        self.vals[y] = self.emit('Sigmoid', [self.val(x)], self.out_shape(y))

    def unary(self, name):
        def f(n):
            self.vals[n.output[0]] = self.emit(name, [self.val(n.input[0])], self.out_shape(n.output[0]))
        return f

    def op_Clip(self, n):
        lo = float(self.ival(n.input[1])) if len(n.input) > 1 and n.input[1] else -math.inf
        hi = float(self.ival(n.input[2])) if len(n.input) > 2 and n.input[2] else math.inf
        self.vals[n.output[0]] = self.emit('Clip', [self.val(n.input[0])], self.out_shape(n.output[0]),
                                           [fbits(lo), fbits(hi)])

    def op_Pow(self, n):
        e = self.ival(n.input[1])
        assert e.size == 1
        self.vals[n.output[0]] = self.emit('Pow', [self.val(n.input[0])], self.out_shape(n.output[0]), [fbits(e.reshape(-1)[0])])

    def op_Softmax(self, n):
        x = self.val(n.input[0])
        ax = self.attr(n, 'axis', -1) % len(x.shape)
        assert ax == len(x.shape) - 1, 'softmax over the last axis only'
        self.vals[n.output[0]] = self.emit('Softmax', [x], self.out_shape(n.output[0]), [ax])

    def op_MatMul(self, n):
        a, b = self.val(n.input[0]), self.val(n.input[1])
        self.vals[n.output[0]] = self.emit('MatMul', [a, b], self.out_shape(n.output[0]))

    def op_Transpose(self, n):
        x = self.val(n.input[0])
        perm = list(self.attr(n, 'perm'))
        big = [p for p in perm if x.shape[p] != 1]
        o = n.output[0]
        if big == sorted(big):      # only unit dims move: same memory order
            self.vals[o] = x.view(self.out_shape(o))
        else:
            self.vals[o] = self.emit('Transpose', [x], self.out_shape(o), perm)

    def pad_node(self, x, pads, out_shape):
        return self.emit('Pad', [x], out_shape, pads)

    def op_Pad(self, n):
        assert self.attr(n, 'mode', b'constant') in (b'constant', 'constant')
        assert len(n.input) < 3 or not n.input[2] or float(self.ival(n.input[2])) == 0.0
        assert len(n.input) < 4 or not n.input[3], 'pad axes input unsupported'
        pads = [int(p) for p in self.ival(n.input[1])]
        assert all(p >= 0 for p in pads)
        self.vals[n.output[0]] = self.pad_node(self.val(n.input[0]), pads, self.out_shape(n.output[0]))

    def op_Conv(self, n):
        assert self.attr(n, 'group', 1) == 1 and list(self.attr(n, 'dilations', [1])) == [1]
        assert self.attr(n, 'auto_pad', b'NOTSET') in (b'NOTSET', 'NOTSET')
        x = self.val(n.input[0])
        assert len(x.shape) == 3 and x.shape[0] == 1
        pl, pr = [int(p) for p in self.attr(n, 'pads', [0, 0])]
        if pl or pr:
            x = self.pad_node(x, [0, 0, pl, 0, 0, pr], (1, x.shape[1], x.shape[2] + pl + pr))
        ins = [x] + [self.val(i) for i in n.input[1:]]
        self.vals[n.output[0]] = self.emit('Conv', ins, self.out_shape(n.output[0]), [list(self.attr(n, 'strides', [1]))[0]])

    def op_ConvTranspose(self, n):
        assert self.attr(n, 'group', 1) == 1 and list(self.attr(n, 'dilations', [1])) == [1]
        assert list(self.attr(n, 'output_padding', [0])) == [0]
        pl, pr = [int(p) for p in self.attr(n, 'pads', [0, 0])]
        ins = [self.val(i) for i in n.input]
        self.vals[n.output[0]] = self.emit('ConvTranspose', ins, self.out_shape(n.output[0]),
                                           [list(self.attr(n, 'strides', [1]))[0], pl, pr])

    def op_ReduceL2(self, n):
        x = self.val(n.input[0])
        assert self.attr(n, 'keepdims', 1) == 1 and self.attr(n, 'noop_with_empty_axes', 0) == 0
        ax = [int(a) % len(x.shape) for a in self.ival(n.input[1])]
        assert len(ax) == 1
        self.vals[n.output[0]] = self.emit('ReduceL2', [x], self.out_shape(n.output[0]), ax)

    def op_DFT(self, n):
        o = n.output[0]
        assert len(n.input) == 1 and self.attr(n, 'axis', 1) == 1
        inv, onesided = self.attr(n, 'inverse', 0), self.attr(n, 'onesided', 0)
        if not inv:
            x = self.val(n.input[0])
            assert onesided and x.shape[-1] == 1 and len(x.shape) == 3
            self.vals[o] = self.emit('DftFwd', [x], self.out_shape(o), [x.shape[1]])
            return
        # inverse, complex -> only the real part is ever read, directly by a Gather(axis=2, index 0)
        us = self.users.get(o, [])
        assert not onesided and len(us) == 1 and us[0].op_type == 'Gather' and self.attr(us[0], 'axis', 0) == 2 \
            and int(self.ival(us[0].input[1])) == 0, 'inverse DFT: expected only its real part to be used'
        src = n.input[0]
        p = self.producer.get(src)
        if p is not None and p.op_type == 'Pad':   # zero padding at the end of the bin axis: skip it, say how many rows are real
            pads = [int(v) for v in self.ival(p.input[1])]
            assert pads == [0, 0, 0, 0, pads[4], 0] and len(self.out_shape(p.input[0])) == 3, pads
            x = self.val(p.input[0])
        else:
            x = self.val(src)
        n_len = self.out_shape(o)[1]
        assert len(x.shape) == 3 and x.shape[2] == 2 and x.shape[1] <= n_len
        r = self.emit('DftInvRe', [x], (x.shape[0], n_len), [n_len])
        self.vals[us[0].output[0]] = r.view(self.out_shape(us[0].output[0]))   # the Gather is resolved here
        self.gather_done.add(us[0].output[0])

    def op_ScatterND(self, n):
        data, idx, upd = self.val(n.input[0]), self.ival(n.input[1]), self.val(n.input[2])
        assert idx.shape[-1] == 1 and self.attr(n, 'reduction', b'none') in (b'none', 'none')
        rows = idx.reshape(-1)
        start = int(rows[0])
        assert list(rows) == list(range(start, start + len(rows))), 'scatter over a contiguous row run only'
        inner = int(np.prod(data.shape[1:], dtype=np.int64))
        assert upd.numel == len(rows) * inner
        parts = []
        if start:
            parts.append(self.slice_axis(data, 0, 0, start, (start,) + data.shape[1:]))
        parts.append(upd.view((len(rows),) + data.shape[1:]))
        tail = data.shape[0] - start - len(rows)
        if tail:
            parts.append(self.slice_axis(data, 0, start + len(rows), tail, (tail,) + data.shape[1:]))
        o = n.output[0]
        self.vals[o] = self.emit('Concat', parts, self.out_shape(o), [0]) if len(parts) > 1 else parts[0]

    op_Add, op_Sub, op_Mul, op_Div = (lambda self, n, k=k: self.binary(k)(n) for k in ('Add', 'Sub', 'Mul', 'Div'))
    op_Tanh = lambda self, n: self.unary('Tanh')(n)


def finish(low):
    g = low.g
    live, need = [], {low.vals[o.name].buf for o in g.output}
    for node in reversed(low.nodes):
        if any(o.buf in need for o in node[2]):
            live.append(node)
            need |= {i.buf for i in node[1]}
    live.reverse()
    need |= {low.vals[i.name].buf for i in g.input}
    order = sorted(need)
    remap = {b: k for k, b in enumerate(order)}
    vals, vkey = [], {}

    def vid(v):
        k = (remap[v.buf], v.off, v.shape)
        if k not in vkey:
            vkey[k] = len(vals)
            vals.append(k)
        return vkey[k]
    nodes = [(op, [vid(i) for i in ins], [vid(o) for o in outs], at) for op, ins, outs, at in live]
    ins = [vid(low.vals[i.name]) for i in g.input]
    outs = [vid(low.vals[o.name]) for o in g.output]
    out = bytearray(b'CLNN' + struct.pack('<I', 1))
    out += struct.pack('<I', len(order)) + b''.join(struct.pack('<I', low.nbuf[b]) for b in order)
    cons = [b for b in order if b in low.consts]
    out += struct.pack('<I', len(cons))
    for b in cons:
        out += struct.pack('<I', remap[b]) + low.consts[b].astype('<f4').tobytes()
    out += struct.pack('<I', len(vals))
    for b, off, shp in vals:
        out += struct.pack('<III', b, off, len(shp)) + b''.join(struct.pack('<I', d) for d in shp)
    out += struct.pack('<I', len(ins)) + b''.join(struct.pack('<I', i) for i in ins)
    out += struct.pack('<I', len(outs)) + b''.join(struct.pack('<I', i) for i in outs)
    out += struct.pack('<I', len(nodes))
    for op, i, o, at in nodes:
        out += struct.pack('<HHHH', op, len(i), len(o), len(at))
        out += b''.join(struct.pack('<I', x) for x in i + o) + b''.join(struct.pack('<i', a) for a in at)
    return bytes(out), (order, remap, vals, nodes, ins, outs, {remap[b]: low.consts[b] for b in cons})


# ---- numpy reference of the lowered graph (the semantics src/nnlite.rs implements), used by --check
def np_run(prog, feeds):
    order, remap, vals, nodes, ins, outs, consts = prog
    sizes = None
    bufs = {}
    for b, a in consts.items():
        bufs[b] = a.copy()
    for b, off, shp in vals:
        need = off + int(np.prod(shp, dtype=np.int64))
        if b not in bufs:
            bufs[b] = np.zeros(0, F32)
        if len(bufs[b]) < need:
            bufs[b] = np.concatenate([bufs[b], np.zeros(need - len(bufs[b]), F32)])
    def get(v):
        b, off, shp = vals[v]
        return bufs[b][off:off + int(np.prod(shp, dtype=np.int64))].reshape(shp)
    def put(v, a):
        b, off, shp = vals[v]
        bufs[b][off:off + int(np.prod(shp, dtype=np.int64))] = np.asarray(a, F32).reshape(-1)
    for v, a in zip(ins, feeds):
        put(v, a)
    name = {v: k for k, v in OPS.items()}
    for op, i, o, at in nodes:
        x = [get(v) for v in i]
        oshape = vals[o[0]][2]
        k = name[op]
        if k == 'Slice':
            ax, s, ln = at
            r = np.take(x[0], np.arange(s, s + ln), axis=ax)
        elif k == 'Concat': r = np.concatenate(x, axis=at[0])
        elif k in ('Add', 'Sub', 'Mul', 'Div'): r = {'Add': np.add, 'Sub': np.subtract, 'Mul': np.multiply, 'Div': np.divide}[k](x[0], x[1])
        elif k == 'Sigmoid': r = 1 / (1 + np.exp(-x[0].astype(np.float64)))
        elif k == 'Tanh': r = np.tanh(x[0])
        elif k == 'Silu': r = x[0] / (1 + np.exp(-x[0].astype(np.float64)))
        elif k == 'Clip': r = np.clip(x[0], struct.unpack('<f', struct.pack('<i', at[0]))[0], struct.unpack('<f', struct.pack('<i', at[1]))[0])
        elif k == 'Pow': r = np.power(x[0].astype(np.float64), struct.unpack('<f', struct.pack('<i', at[0]))[0])
        elif k == 'Softmax':
            e = np.exp(x[0] - x[0].max(axis=-1, keepdims=True)); r = e / e.sum(axis=-1, keepdims=True)
        elif k == 'MatMul': r = np.matmul(x[0], x[1])
        elif k == 'Conv':
            st = at[0]; xx = x[0][0]; w = x[1]; kk = w.shape[2]; to = (xx.shape[1] - kk) // st + 1
            r = sum(w[:, :, t] @ xx[:, t:t + st * to:st] for t in range(kk))
            if len(x) > 2: r = r + x[2][:, None]
        elif k == 'ConvTranspose':
            st, pl, pr = at; xx = x[0][0]; w = x[1]; ci, co, kk = w.shape; t = xx.shape[1]
            full = np.zeros((co, (t - 1) * st + kk), np.float64)
            for tap in range(kk):
                full[:, tap:tap + st * t:st] += w[:, :, tap].T @ xx
            r = full[:, pl:full.shape[1] - pr] + (x[2][:, None] if len(x) > 2 else 0)
        elif k == 'ReduceL2': r = np.sqrt((x[0].astype(np.float64) ** 2).sum(axis=at[0], keepdims=True))
        elif k == 'Transpose': r = np.transpose(x[0], at)
        elif k == 'Pad':
            h = len(at) // 2; r = np.pad(x[0], [(at[j], at[h + j]) for j in range(h)])
        elif k == 'DftFwd':
            r = np.fft.rfft(x[0][..., 0].astype(np.float64), axis=-1); r = np.stack([r.real, r.imag], -1)
        elif k == 'DftInvRe':
            n = at[0]; z = x[0][..., 0].astype(np.float64) + 1j * x[0][..., 1]
            z = np.concatenate([z, np.zeros(z.shape[:-1] + (n - z.shape[-1],))], -1); r = np.fft.ifft(z, axis=-1).real
        put(o[0], np.asarray(r).reshape(oshape))
    return [get(v).copy() for v in outs]


def check(onnx_path, prog, hops=40):
    import onnxruntime as ort
    so = ort.SessionOptions(); so.intra_op_num_threads = 1; so.inter_op_num_threads = 1
    s = ort.InferenceSession(onnx_path, so, providers=['CPUExecutionProvider'])
    st = {i.name: np.zeros(i.shape, F32) for i in s.get_inputs()}
    mine = [np.zeros(i.shape, F32) for i in s.get_inputs()]
    rng = np.random.default_rng(1)
    worst = 0.0
    for h in range(hops):
        x = (0.3 * np.sin(np.arange(256) * (0.05 + 0.01 * h)) + 0.05 * rng.standard_normal(256)).astype(F32)[None]
        st['wav_in'] = x; mine[0] = x
        r = s.run(None, st)
        m = np_run(prog, mine)
        for a, b in zip(r, m):
            worst = max(worst, float(np.abs(a - b).max()))
        for j in range(1, len(r)):
            st[f'cache_in_{j-1}'] = r[j]; mine[j] = m[j]
    return worst


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    if len(args) != 2:
        raise SystemExit(__doc__)
    low = Lowering(onnx.load(args[0]))
    low.run()
    blob, prog = finish(low)
    open(args[1], 'wb').write(blob)
    nconst = sum(a.size for a in prog[6].values())
    print(f'{args[1]}: {len(blob)} bytes, {len(prog[3])} nodes, {len(prog[0])} buffers, {nconst} constants')
    if '--check' in sys.argv:
        print('max abs difference lowered-numpy vs onnxruntime over 40 hops:', check(args[0], prog))


if __name__ == '__main__':
    main()
