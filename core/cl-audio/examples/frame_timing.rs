//! Developer tool: time of each 10 ms push through `Engine`. `frame_timing <off|light|strong> in.wav [seconds]`
//! (48 kHz mono or stereo, f32/i16; the first `seconds`, default 60, are used). Prints median / p99 / max per push in ms.
use cl_audio::{Engine, NoiseProfile, Settings};
/// CPU time this thread has used (ns), from the scheduler (Linux): not inflated by other processes taking the core.
fn cpu_ns() -> Option<u64> { std::fs::read_to_string("/proc/thread-self/schedstat").ok()?.split_whitespace().next()?.parse().ok() }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let noise = match a[1].as_str() { "off" => NoiseProfile::Off, "light" => NoiseProfile::Light, _ => NoiseProfile::Strong };
    let mut r = hound::WavReader::open(&a[2]).expect("open");
    let spec = r.spec();
    let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => r.samples::<f32>().map(|v| v.unwrap_or(0.0)).collect(),
        _ => r.samples::<i16>().map(|v| v.unwrap_or(0) as f32 / 32768.0).collect(),
    };
    let ch = spec.channels as usize;
    let x: Vec<f32> = raw.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
    let secs: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(60);
    let x = &x[..x.len().min(secs * 48000)];
    let mut e = Engine::new(&Settings { noise, ..Settings::default() }, 48000).expect("engine");
    let mut out = Vec::with_capacity(4800);
    let mut t: Vec<f64> = Vec::with_capacity(x.len() / 480);
    let mut tc: Vec<f64> = Vec::with_capacity(x.len() / 480);
    for c in x.chunks_exact(480) { out.clear(); let (c0, s) = (cpu_ns(), std::time::Instant::now()); e.push_into(c, &mut out); t.push(s.elapsed().as_secs_f64() * 1e3); if let (Some(a), Some(b)) = (c0, cpu_ns()) { tc.push((b - a) as f64 / 1e6); } }
    let rep = |name: &str, v: &mut Vec<f64>| { if v.is_empty() { return; } v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)); let q = |p: f64| v[((v.len() - 1) as f64 * p) as usize]; println!("{:?} {name}: {} pushes ({:.0} s): median {:.3} ms  p99 {:.3} ms  max {:.3} ms  mean {:.3} ms", noise, v.len(), v.len() as f64 * 0.01, q(0.5), q(0.99), v[v.len() - 1], v.iter().sum::<f64>() / v.len() as f64); };
    rep("cpu ", &mut tc); rep("wall", &mut t);
}
