//! DEV TOOL (not shipped): compare the Rust interpreter with tfjs on identical input tensors.
//! `cargo run --release -p cl-sync --example explicit_model_parity -- <inputs.f32> <outputs.json>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let raw = std::fs::read(&a[1]).unwrap();
    let want: Vec<Vec<f64>> = serde_json::from_str(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
    let xs: Vec<f32> = raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let t0 = std::time::Instant::now();
    let m = cl_sync::explicit::model::Model::load().unwrap();
    println!("load {:?}", t0.elapsed());
    let s = 224 * 224 * 3;
    let mut max = 0f64;
    for (n, w) in want.iter().enumerate() {
        let t = std::time::Instant::now();
        let got = m.predict_f32(&xs[n * s..(n + 1) * s]).unwrap();
        let d = got.iter().zip(w).map(|(g, w)| (*g as f64 - w).abs()).fold(0f64, f64::max);
        max = max.max(d);
        println!("#{n} {:?} infer {:?} maxdiff {d:.3e}", got, t.elapsed());
    }
    println!("MAX ABS DIFF {max:.3e}");
}
