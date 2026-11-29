//! The explicit-image model: NSFWJS MobileNetV2 (MIT; `data/nsfw/LICENSE`), run on this device by a small interpreter of its
//! TensorFlow.js LAYERS file. The files under `core/cl-sync/data/nsfw/` are byte-for-byte the desktop's `apps/desktop/public/nsfw/`
//! (sha256 checked by a test), so a phone and a desktop score a picture with the same weights and the same arithmetic (float32,
//! weights dequantised exactly as tfjs does: `min + scale * q`, computed in f64 and stored as f32).
//!
//! Why an interpreter instead of TFLite / Core ML: the network is eleven Keras layer types (MobileNetV2 + a 3-layer dense head), so
//! ~300 lines run it exactly, on both phones, from the one shared core, with no conversion step that could drift and no extra runtime
//! (the weights add 2.6 MB; a converted float model would add ~10 MB). Parity against the desktop's tfjs output is measured by
//! `tools/explicit-parity` (see docs/handoff/explicit-filter.md).
//!
//! PRIVACY: this file only turns pixels into five probabilities in memory. It never logs, stores or sends anything.
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

/// The model's input edge (px). Desktop `MODEL_INPUT_SIZE`.
pub const INPUT: usize = 224;
/// The five classes, in the model's output order (desktop `NSFW_CLASS_NAMES`).
pub const CLASSES: [&str; 5] = ["Drawing", "Hentai", "Neutral", "Porn", "Sexy"];

static MODEL_JSON: &str = include_str!("../../data/nsfw/model.json");
static MODEL_BIN: &[u8] = include_bytes!("../../data/nsfw/group1-shard1of1.bin");

/// How many times the weights have been parsed in this process. The viewer paths must never move it (tests assert so).
static LOADS: AtomicUsize = AtomicUsize::new(0);
pub fn load_count() -> usize { LOADS.load(Ordering::Relaxed) }

/// An activation tensor in NHWC order with N = 1.
#[derive(Clone)]
struct T { h: usize, w: usize, c: usize, d: Vec<f32> }

enum Op {
    /// ZeroPadding2D: (top, bottom, left, right).
    Pad(usize, usize, usize, usize),
    /// Conv2D with a k x k kernel laid out [ky][kx][cin][cout]. `same` pads (k-1)/2 on each side (only ever stride 1 here).
    Conv { k: usize, stride: usize, same: bool, cin: usize, cout: usize, w: Vec<f32>, b: Option<Vec<f32>> },
    /// DepthwiseConv2D, multiplier 1, kernel [ky][kx][c].
    Dw { k: usize, stride: usize, same: bool, c: usize, w: Vec<f32> },
    /// BatchNormalization (inference): (x - mean) * gamma / sqrt(var + eps) + beta.
    Bn { mean: Vec<f32>, inv: Vec<f32>, beta: Vec<f32> },
    Relu(Option<f32>),
    Add,
    AvgPool { k: usize, stride: usize },
    Flatten,
    Dense { cin: usize, cout: usize, w: Vec<f32>, b: Vec<f32>, act: Act },
    Identity,
}

#[derive(Clone, Copy, PartialEq)]
enum Act { Linear, Relu, Softmax }

struct Layer { name: String, inputs: Vec<String>, op: Op }

pub struct Model { layers: Vec<Layer>, input: String, output: String, uses: HashMap<String, usize> }

#[derive(Debug)]
pub struct ModelError(pub String);

fn err<T>(m: impl Into<String>) -> Result<T, ModelError> { Err(ModelError(m.into())) }

fn usize_pair(v: &Value) -> Option<(usize, usize)> {
    let a = v.as_array()?;
    Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize))
}

impl Model {
    /// Parse the bundled files. Lazy by design: only the sender's classify path calls this (never at launch, never a viewer).
    pub fn load() -> Result<Model, ModelError> {
        LOADS.fetch_add(1, Ordering::Relaxed);
        Self::parse(MODEL_JSON, MODEL_BIN)
    }

    fn parse(json: &str, bin: &[u8]) -> Result<Model, ModelError> {
        let m: Value = serde_json::from_str(json).map_err(|e| ModelError(e.to_string()))?;
        // Weights: every entry is uint8-quantised in this file; read them in manifest order.
        let mut weights: HashMap<String, Vec<f32>> = HashMap::new();
        let mut off = 0usize;
        for group in m["weightsManifest"].as_array().ok_or(ModelError("no manifest".into()))? {
            for w in group["weights"].as_array().ok_or(ModelError("no weights".into()))? {
                let name = w["name"].as_str().unwrap_or_default().to_owned();
                let n: usize = w["shape"].as_array().map(|s| s.iter().map(|d| d.as_u64().unwrap_or(0) as usize).product()).unwrap_or(0);
                let q = &w["quantization"];
                if q["dtype"].as_str() != Some("uint8") { return err(format!("{name}: unsupported quantization")); }
                let (min, scale) = (q["min"].as_f64().unwrap_or(0.0), q["scale"].as_f64().unwrap_or(0.0));
                let raw = bin.get(off..off + n).ok_or(ModelError("weights file too short".into()))?;
                off += n;
                // tfjs io.decodeWeights: `v * scale + min` in JS numbers (f64), stored in a Float32Array.
                weights.insert(name, raw.iter().map(|&v| (v as f64 * scale + min) as f32).collect());
            }
        }
        if off != bin.len() { return err("weights file has trailing bytes"); }
        let take = |weights: &mut HashMap<String, Vec<f32>>, k: &str| weights.remove(k).ok_or(ModelError(format!("missing weight {k}")));

        let cfg = &m["modelTopology"]["model_config"]["config"];
        let mut layers = Vec::new();
        // Channel count per layer output, to size kernels.
        let mut chans: HashMap<String, usize> = HashMap::new();
        for l in cfg["layers"].as_array().ok_or(ModelError("no layers".into()))? {
            let name = l["name"].as_str().unwrap_or_default().to_owned();
            let c = &l["config"];
            let inputs: Vec<String> = l["inbound_nodes"].as_array().and_then(|n| n.first()).and_then(Value::as_array)
                .map(|ins| ins.iter().filter_map(|i| i.get(0).and_then(Value::as_str).map(str::to_owned)).collect()).unwrap_or_default();
            let cin = inputs.first().and_then(|i| chans.get(i)).copied().unwrap_or(0);
            let (op, cout) = match l["class_name"].as_str().unwrap_or_default() {
                "InputLayer" => { chans.insert(name.clone(), 3); layers.push(Layer { name, inputs, op: Op::Identity }); continue; }
                "ZeroPadding2D" => {
                    let p = c["padding"].as_array().ok_or(ModelError("padding".into()))?;
                    let (t, b) = usize_pair(&p[0]).ok_or(ModelError("padding".into()))?;
                    let (le, r) = usize_pair(&p[1]).ok_or(ModelError("padding".into()))?;
                    (Op::Pad(t, b, le, r), cin)
                }
                "Conv2D" => {
                    let (k, k2) = usize_pair(&c["kernel_size"]).ok_or(ModelError("kernel".into()))?;
                    let (s, _) = usize_pair(&c["strides"]).ok_or(ModelError("strides".into()))?;
                    let cout = c["filters"].as_u64().unwrap_or(0) as usize;
                    if k != k2 || c["activation"].as_str() != Some("linear") { return err(format!("{name}: unsupported conv")); }
                    let w = take(&mut weights, &format!("{name}/kernel"))?;
                    if w.len() != k * k * cin * cout { return err(format!("{name}: kernel size")); }
                    let b = if c["use_bias"].as_bool() == Some(true) { Some(take(&mut weights, &format!("{name}/bias"))?) } else { None };
                    (Op::Conv { k, stride: s, same: c["padding"].as_str() == Some("same"), cin, cout, w, b }, cout)
                }
                "DepthwiseConv2D" => {
                    let (k, _) = usize_pair(&c["kernel_size"]).ok_or(ModelError("kernel".into()))?;
                    let (s, _) = usize_pair(&c["strides"]).ok_or(ModelError("strides".into()))?;
                    if c["depth_multiplier"].as_u64() != Some(1) || c["use_bias"].as_bool() == Some(true) || c["activation"].as_str() != Some("linear") {
                        return err(format!("{name}: unsupported depthwise"));
                    }
                    let w = take(&mut weights, &format!("{name}/depthwise_kernel"))?;
                    if w.len() != k * k * cin { return err(format!("{name}: kernel size")); }
                    (Op::Dw { k, stride: s, same: c["padding"].as_str() == Some("same"), c: cin, w }, cin)
                }
                "BatchNormalization" => {
                    let eps = c["epsilon"].as_f64().unwrap_or(1e-3) as f32;
                    let gamma = take(&mut weights, &format!("{name}/gamma"))?;
                    let beta = take(&mut weights, &format!("{name}/beta"))?;
                    let mean = take(&mut weights, &format!("{name}/moving_mean"))?;
                    let var = take(&mut weights, &format!("{name}/moving_variance"))?;
                    if [gamma.len(), beta.len(), mean.len(), var.len()].iter().any(|&n| n != cin) { return err(format!("{name}: bn size")); }
                    let inv = gamma.iter().zip(&var).map(|(g, v)| g / (v + eps).sqrt()).collect();
                    (Op::Bn { mean, inv, beta }, cin)
                }
                "ReLU" => (Op::Relu(c["max_value"].as_f64().map(|v| v as f32)), cin),
                "Add" => (Op::Add, cin),
                "AveragePooling2D" => {
                    let (k, _) = usize_pair(&c["pool_size"]).ok_or(ModelError("pool".into()))?;
                    let (s, _) = usize_pair(&c["strides"]).ok_or(ModelError("pool".into()))?;
                    (Op::AvgPool { k, stride: s }, cin)
                }
                "Flatten" => (Op::Flatten, cin),
                "Dropout" => (Op::Identity, cin),
                "Dense" => {
                    let cout = c["units"].as_u64().unwrap_or(0) as usize;
                    let w = take(&mut weights, &format!("{name}/kernel"))?;
                    let cin = w.len() / cout.max(1);
                    let b = take(&mut weights, &format!("{name}/bias"))?;
                    let act = match c["activation"].as_str() { Some("relu") => Act::Relu, Some("softmax") => Act::Softmax, Some("linear") => Act::Linear, _ => return err(format!("{name}: activation")) };
                    (Op::Dense { cin, cout, w, b, act }, cout)
                }
                other => return err(format!("unsupported layer {other}")),
            };
            chans.insert(name.clone(), cout);
            layers.push(Layer { name, inputs, op });
        }
        if !weights.is_empty() { return err("unused weights"); }
        let input = layers.first().map(|l| l.name.clone()).ok_or(ModelError("empty".into()))?;
        let output = layers.last().map(|l| l.name.clone()).ok_or(ModelError("empty".into()))?;
        let mut uses = HashMap::new();
        for l in &layers { for i in &l.inputs { *uses.entry(i.clone()).or_insert(0) += 1; } }
        Ok(Model { layers, input, output, uses })
    }

    /// Five probabilities (CLASSES order) for one 224 x 224 RGB picture given as bytes 0..=255 (row-major, 3 per pixel). The
    /// network sees `byte / 255` (nsfwjs `infer`: `toFloat().div(255)`), no mean / std.
    pub fn predict(&self, rgb: &[u8]) -> Result<[f32; 5], ModelError> {
        if rgb.len() != INPUT * INPUT * 3 { return err("input must be 224x224x3"); }
        let x = T { h: INPUT, w: INPUT, c: 3, d: rgb.iter().map(|&v| v as f32 / 255.0).collect() };
        self.predict_tensor(x)
    }

    /// Same, from floats already in 0..=1 (parity tests feed tfjs's exact input).
    pub fn predict_f32(&self, x: &[f32]) -> Result<[f32; 5], ModelError> {
        if x.len() != INPUT * INPUT * 3 { return err("input must be 224x224x3"); }
        self.predict_tensor(T { h: INPUT, w: INPUT, c: 3, d: x.to_vec() })
    }

    fn predict_tensor(&self, x: T) -> Result<[f32; 5], ModelError> {
        let mut live: HashMap<&str, T> = HashMap::new();
        let mut left: HashMap<&str, usize> = self.uses.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        live.insert(self.input.as_str(), x);
        for l in &self.layers[1..] {
            let mut get = |name: &str| -> Result<T, ModelError> {
                let n = left.get_mut(name).ok_or(ModelError(format!("dangling {name}")))?;
                *n -= 1;
                if *n == 0 { live.remove(name).ok_or(ModelError(format!("missing {name}"))) } else { live.get(name).cloned().ok_or(ModelError(format!("missing {name}"))) }
            };
            let a = get(l.inputs.first().map(String::as_str).unwrap_or_default())?;
            let out = match &l.op {
                Op::Add => { let b = get(l.inputs.get(1).map(String::as_str).unwrap_or_default())?; add(a, &b)? }
                op => apply(op, a)?,
            };
            live.insert(l.name.as_str(), out);
        }
        let y = live.remove(self.output.as_str()).ok_or(ModelError("no output".into()))?;
        let mut out = [0f32; 5];
        if y.d.len() != 5 { return err("output must have 5 classes"); }
        out.copy_from_slice(&y.d);
        Ok(out)
    }
}

fn add(mut a: T, b: &T) -> Result<T, ModelError> {
    if a.d.len() != b.d.len() { return err("add shapes"); }
    a.d.iter_mut().zip(&b.d).for_each(|(x, y)| *x += y);
    Ok(a)
}

fn pad(x: &T, t: usize, b: usize, l: usize, r: usize) -> T {
    let (h, w, c) = (x.h + t + b, x.w + l + r, x.c);
    let mut d = vec![0f32; h * w * c];
    for y in 0..x.h {
        let src = &x.d[y * x.w * c..(y + 1) * x.w * c];
        let at = ((y + t) * w + l) * c;
        d[at..at + x.w * c].copy_from_slice(src);
    }
    T { h, w, c, d }
}

fn apply(op: &Op, x: T) -> Result<T, ModelError> {
    Ok(match op {
        Op::Identity => x,
        Op::Pad(t, b, l, r) => pad(&x, *t, *b, *l, *r),
        Op::Relu(max) => {
            let mut x = x;
            match max { Some(m) => x.d.iter_mut().for_each(|v| *v = v.max(0.0).min(*m)), None => x.d.iter_mut().for_each(|v| *v = v.max(0.0)) }
            x
        }
        Op::Bn { mean, inv, beta } => {
            let mut x = x;
            for px in x.d.chunks_exact_mut(mean.len()) {
                for (((v, m), s), b) in px.iter_mut().zip(mean).zip(inv).zip(beta) { *v = (*v - m) * s + b; }
            }
            x
        }
        Op::Conv { k, stride, same, cin, cout, w, b } => {
            if x.c != *cin { return err("conv channels"); }
            let x = if *same && *k > 1 { let p = (k - 1) / 2; pad(&x, p, p, p, p) } else { x };
            if *k == 1 && *stride == 1 { pointwise(&x, *cout, w, b.as_deref()) } else { conv_kxk(&x, *k, *stride, *cout, w, b.as_deref()) }
        }
        Op::Dw { k, stride, same, c, w } => {
            if x.c != *c { return err("depthwise channels"); }
            let x = if *same && *k > 1 { let p = (k - 1) / 2; pad(&x, p, p, p, p) } else { x };
            depthwise(&x, *k, *stride, w)
        }
        Op::AvgPool { k, stride } => {
            let oh = (x.h - k) / stride + 1;
            let ow = (x.w - k) / stride + 1;
            let mut d = vec![0f32; oh * ow * x.c];
            let n = (k * k) as f32;
            for oy in 0..oh { for ox in 0..ow {
                let o = &mut d[(oy * ow + ox) * x.c..(oy * ow + ox + 1) * x.c];
                for ky in 0..*k { for kx in 0..*k {
                    let i = ((oy * stride + ky) * x.w + ox * stride + kx) * x.c;
                    o.iter_mut().zip(&x.d[i..i + x.c]).for_each(|(a, v)| *a += v);
                } }
                o.iter_mut().for_each(|a| *a /= n);
            } }
            T { h: oh, w: ow, c: x.c, d }
        }
        Op::Flatten => { let n = x.d.len(); T { h: 1, w: 1, c: n, d: x.d } }
        Op::Dense { cin, cout, w, b, act } => {
            if x.d.len() != *cin { return err("dense input"); }
            let mut o = b.clone();
            for (xi, row) in x.d.iter().zip(w.chunks_exact(*cout)) { o.iter_mut().zip(row).for_each(|(a, wv)| *a += xi * wv); }
            match act {
                Act::Linear => {}
                Act::Relu => o.iter_mut().for_each(|v| *v = v.max(0.0)),
                Act::Softmax => {
                    let m = o.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
                    o.iter_mut().for_each(|v| *v = (*v - m).exp());
                    let s: f32 = o.iter().sum();
                    o.iter_mut().for_each(|v| *v /= s);
                }
            }
            T { h: 1, w: 1, c: *cout, d: o }
        }
        Op::Add => return err("add needs two inputs"),
    })
}

/// 1x1 convolution = [pixels x cin] * [cin x cout]. Four pixels at a time so each weight row is read once per four outputs.
fn pointwise(x: &T, cout: usize, w: &[f32], b: Option<&[f32]>) -> T {
    let cin = x.c;
    let n = x.h * x.w;
    let mut d = vec![0f32; n * cout];
    if let Some(b) = b { d.chunks_exact_mut(cout).for_each(|o| o.copy_from_slice(b)); }
    let mut out = d.chunks_exact_mut(cout * 4);
    let mut ins = x.d.chunks_exact(cin * 4);
    for (o4, i4) in (&mut out).zip(&mut ins) {
        let (o0, rest) = o4.split_at_mut(cout);
        let (o1, rest) = rest.split_at_mut(cout);
        let (o2, o3) = rest.split_at_mut(cout);
        let (i0, i1, i2, i3) = (&i4[..cin], &i4[cin..2 * cin], &i4[2 * cin..3 * cin], &i4[3 * cin..]);
        for (ci, row) in w.chunks_exact(cout).enumerate() {
            let (a0, a1, a2, a3) = (i0[ci], i1[ci], i2[ci], i3[ci]);
            for ((((wv, p0), p1), p2), p3) in row.iter().zip(o0.iter_mut()).zip(o1.iter_mut()).zip(o2.iter_mut()).zip(o3.iter_mut()) {
                *p0 += a0 * wv; *p1 += a1 * wv; *p2 += a2 * wv; *p3 += a3 * wv;
            }
        }
    }
    for (o, i) in out.into_remainder().chunks_exact_mut(cout).zip(ins.remainder().chunks_exact(cin)) {
        for (a, row) in i.iter().zip(w.chunks_exact(cout)) { o.iter_mut().zip(row).for_each(|(p, wv)| *p += a * wv); }
    }
    T { h: x.h, w: x.w, c: cout, d }
}

/// General k x k convolution, valid padding (the stem: 3x3, stride 2, 3 -> 32 channels).
fn conv_kxk(x: &T, k: usize, s: usize, cout: usize, w: &[f32], b: Option<&[f32]>) -> T {
    let (oh, ow, cin) = ((x.h - k) / s + 1, (x.w - k) / s + 1, x.c);
    let mut d = vec![0f32; oh * ow * cout];
    for oy in 0..oh { for ox in 0..ow {
        let o = &mut d[(oy * ow + ox) * cout..(oy * ow + ox + 1) * cout];
        if let Some(b) = b { o.copy_from_slice(b); }
        for ky in 0..k { for kx in 0..k {
            let i = &x.d[((oy * s + ky) * x.w + ox * s + kx) * cin..][..cin];
            let wk = &w[(ky * k + kx) * cin * cout..][..cin * cout];
            for (a, row) in i.iter().zip(wk.chunks_exact(cout)) { o.iter_mut().zip(row).for_each(|(p, wv)| *p += a * wv); }
        } }
    } }
    T { h: oh, w: ow, c: cout, d }
}

/// Depthwise k x k, valid padding (the caller pads).
fn depthwise(x: &T, k: usize, s: usize, w: &[f32]) -> T {
    let (oh, ow, c) = ((x.h - k) / s + 1, (x.w - k) / s + 1, x.c);
    let mut d = vec![0f32; oh * ow * c];
    for oy in 0..oh { for ox in 0..ow {
        let o = &mut d[(oy * ow + ox) * c..(oy * ow + ox + 1) * c];
        for ky in 0..k { for kx in 0..k {
            let i = &x.d[((oy * s + ky) * x.w + ox * s + kx) * c..][..c];
            let wk = &w[(ky * k + kx) * c..][..c];
            for ((p, a), wv) in o.iter_mut().zip(i).zip(wk) { *p += a * wv; }
        } }
    } }
    T { h: oh, w: ow, c, d }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn bundled_files_are_the_desktops_byte_for_byte() {
        // apps/desktop/public/nsfw/ on explicit-filter-emoji-sticker (512036ce8).
        let hex = |b: &[u8]| Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(MODEL_JSON.as_bytes()), "f12c449cf6ba0b4cd48d648468b8d955379ed13d6acb46b77de0aae30172ac09");
        assert_eq!(hex(MODEL_BIN), "8e7dddbb16acacc1bf1601b1b8a761e730ff934b7f2d7771312b2f000e5f5f13");
    }

    #[test]
    fn parses_every_layer_and_weight() {
        let m = Model::parse(MODEL_JSON, MODEL_BIN).unwrap();
        assert_eq!(m.layers.len(), 162);
        assert_eq!(m.output, "dense_3");
    }

    #[test]
    fn rejects_a_short_weights_file() {
        assert!(Model::parse(MODEL_JSON, &MODEL_BIN[..1000]).is_err());
    }

    #[test]
    fn ops_match_hand_computed_values() {
        // 1x1 conv over 5 pixels (exercises the 4-pixel block AND the remainder) with bias.
        let x = T { h: 1, w: 5, c: 2, d: vec![1., 2., 3., 4., 5., 6., 7., 8., 9., 10.] };
        let w = vec![1., 0., -1., 2., 0.5, 1.]; // [cin=2][cout=3]
        let y = pointwise(&x, 3, &w, Some(&[0.5, 0., 0.]));
        assert_eq!(&y.d[..3], &[1. * 1. + 2. * 2. + 0.5, 0. + 2. * 0.5, -1. + 2.]);
        assert_eq!(&y.d[12..], &[9. + 20. + 0.5, 5., -9. + 10.]);
        // Depthwise 3x3 over a 3x3 single channel, all ones = sum.
        let x = T { h: 3, w: 3, c: 1, d: (1..=9).map(|v| v as f32).collect() };
        assert_eq!(depthwise(&x, 3, 1, &[1.; 9]).d, vec![45.]);
        // Stem-style conv: 3x3 stride 2 on a 5x5 -> 2x2.
        let x = T { h: 5, w: 5, c: 1, d: vec![1.; 25] };
        let y = conv_kxk(&x, 3, 2, 1, &[1.; 9], None);
        assert_eq!((y.h, y.w, y.d.clone()), (2, 2, vec![9.; 4]));
        // Keras ZeroPadding2D((0,1),(0,1)) pads bottom / right only.
        let p = pad(&T { h: 1, w: 1, c: 1, d: vec![7.] }, 0, 1, 0, 1);
        assert_eq!(p.d, vec![7., 0., 0., 0.]);
    }
}
