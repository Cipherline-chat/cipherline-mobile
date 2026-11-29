//! Per-frame gain trace: `gain_trace <light|strong> in.wav out.csv [out.wav]`
//! Streams the file through `Engine` in 10 ms blocks and writes one CSV row per processed frame:
//! `frame,applied_db,learned_db,talking,prob,comp_db,pause,level_db,floor_db,cap_db,side_prob`. Frame `i` carries the audio of input sample
//! `i * 480 - delay`; the delay is printed on stdout (`delay N`). With `out.wav` the processed audio (48 kHz mono f32,
//! delayed by `delay`, as `process_wav` writes it) is saved too. Never commit WAVs: they are people's voices.
use cl_audio::{testing, Engine, NoiseProfile, Settings};
use std::io::Write;

fn fail(m: String) -> ! { eprintln!("gain_trace: {m}"); std::process::exit(2) }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 4 && a.len() != 5 { fail("usage: gain_trace <light|strong> in.wav out.csv [out.wav]".into()); }
    let noise = match a[1].as_str() { "light" => NoiseProfile::Light, "strong" => NoiseProfile::Strong, o => fail(format!("unknown profile {o}")) };
    let mut r = hound::WavReader::open(&a[2]).unwrap_or_else(|e| fail(format!("{}: {e}", a[2])));
    let spec = r.spec();
    let x: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => r.samples::<f32>().map(|v| v.unwrap_or(0.0)).collect(),
        (hound::SampleFormat::Int, 16) => r.samples::<i16>().map(|v| v.unwrap_or(0) as f32 / 32768.0).collect(),
        (f, b) => fail(format!("unsupported WAV {f:?}/{b} bit (need f32 or i16)")),
    };
    if spec.channels != 1 { fail("mono only".into()); }
    let mut eng = Engine::new(&Settings { noise, ..Settings::default() }, spec.sample_rate).unwrap_or_else(|e| fail(e.to_string()));
    testing::trace_start();
    let mut out = Vec::new();
    for c in x.chunks((spec.sample_rate / 100) as usize) { eng.push_into(c, &mut out); }
    let t = testing::trace_take();
    let mut w = std::io::BufWriter::new(std::fs::File::create(&a[3]).unwrap_or_else(|e| fail(e.to_string())));
    writeln!(w, "frame,applied_db,learned_db,talking,prob,comp_db,pause,level_db,floor_db,cap_db,side_prob").ok();
    for (i, f) in t.iter().enumerate() { writeln!(w, "{i},{:.3},{:.3},{},{:.4},{:.3},{:.4},{:.2},{:.2},{:.2},{:.3}", f.applied_db, f.learned_db, f.talking as u8, f.prob, f.comp_db, f.pause, f.level_dbfs, f.floor_dbfs, f.cap_db, f.side_prob).ok(); }
    if let Some(p) = a.get(4) {
        let mut w = hound::WavWriter::create(p, hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float }).unwrap_or_else(|e| fail(e.to_string()));
        for v in &out { w.write_sample(*v).unwrap_or_else(|e| fail(e.to_string())); }
        w.finalize().unwrap_or_else(|e| fail(e.to_string()));
    }
    println!("delay {}  frames {}  out_samples {}", eng.delay_samples(), t.len(), out.len());
}
