//! Offline check tool: `process_wav <off|light|strong|strong_std> in.wav out.wav [--model DFN3_ll_onnx.tar.gz]
//! [--block N] [--manual-gain DB] [--original]`
//! Streams the file through `Engine` in blocks of 10 ms (or `--block` samples) and writes 48 kHz mono f32.
//! `strong` needs `--features dfn` and `--model`. Never commit WAVs: they are people's voices.
use cl_audio::{Engine, NoiseProfile, Settings};

fn fail(m: String) -> ! { eprintln!("process_wav: {m}"); std::process::exit(2) }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 { fail("usage: process_wav <off|light|strong|strong_std> in.wav out.wav [--model f] [--block n] [--manual-gain db] [--original]".into()); }
    let mut s = Settings { noise: match a[1].as_str() { "off" => NoiseProfile::Off, "light" => NoiseProfile::Light, "strong" => NoiseProfile::Strong, "strong_std" => NoiseProfile::StrongStd, o => fail(format!("unknown profile {o}")) }, ..Settings::default() };
    let (mut model, mut block) = (None, 0usize);
    let mut i = 4;
    while i < a.len() {
        match a[i].as_str() {
            "--model" => { i += 1; model = a.get(i).cloned(); }
            "--block" => { i += 1; block = a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0); }
            "--manual-gain" => { i += 1; s.auto_gain = false; s.manual_gain_db = a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0.0); }
            "--original" => s.original_sound = true,
            o => fail(format!("unknown option {o}")),
        }
        i += 1;
    }
    let mut r = hound::WavReader::open(&a[2]).unwrap_or_else(|e| fail(format!("{}: {e}", a[2])));
    let spec = r.spec();
    let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => r.samples::<f32>().map(|v| v.unwrap_or(0.0)).collect(),
        (hound::SampleFormat::Int, 16) => r.samples::<i16>().map(|v| v.unwrap_or(0) as f32 / 32768.0).collect(),
        (f, b) => fail(format!("unsupported WAV {f:?}/{b} bit (need f32 or i16)")),
    };
    let ch = spec.channels as usize;
    let x: Vec<f32> = if ch == 1 { raw } else { raw.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect() };
    let mut eng = Engine::new(&s, spec.sample_rate).unwrap_or_else(|e| fail(e.to_string()));
    if let Some(m) = model { eng.set_strong_model(std::fs::read(&m).unwrap_or_else(|e| fail(format!("{m}: {e}")))).unwrap_or_else(|e| fail(e.to_string())); }
    let block = if block == 0 { (spec.sample_rate / 100) as usize } else { block };
    let t = std::time::Instant::now();
    let mut out = Vec::with_capacity(x.len() * 48000 / spec.sample_rate as usize + 480);
    for c in x.chunks(block) { eng.push_into(c, &mut out); }
    let el = t.elapsed().as_secs_f64();
    out.resize((x.len() as u64 * 48000 / spec.sample_rate as u64) as usize, 0.0);
    let mut w = hound::WavWriter::create(&a[3], hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float }).unwrap_or_else(|e| fail(e.to_string()));
    for v in &out { w.write_sample(*v).unwrap_or_else(|e| fail(e.to_string())); }
    w.finalize().unwrap_or_else(|e| fail(e.to_string()));
    let st = eng.stats();
    println!("rt_factor {:.1}  delay {}  effective {:?}  device_gain_db {:.2}  level {:.1}  {:?}", x.len() as f64 / spec.sample_rate as f64 / el.max(1e-9), eng.delay_samples(), st.effective_noise, st.device_gain_db, st.input_level_dbfs, st);
}
