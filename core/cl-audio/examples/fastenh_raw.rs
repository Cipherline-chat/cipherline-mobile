//! Developer tool: `fastenh_raw <b|s> in16.wav out16.wav` runs one FastEnhancer model over a 16 kHz mono WAV (f32), hop by hop.
//! For comparing the interpreter with onnxruntime on real recordings. Never commit WAVs.
use cl_audio::testing::FastEnhProbe;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut r = hound::WavReader::open(&a[2]).expect("open");
    let x: Vec<f32> = r.samples::<f32>().map(|v| v.unwrap_or(0.0)).collect();
    let mut m = FastEnhProbe::new(a[1] == "s").expect("model");
    let mut out = Vec::with_capacity(x.len());
    for c in x.chunks_exact(256) { let mut i = [0f32; 256]; i.copy_from_slice(c); let mut o = [0f32; 256]; m.process(&i, &mut o); out.extend_from_slice(&o); }
    let mut w = hound::WavWriter::create(&a[3], hound::WavSpec { channels: 1, sample_rate: 16000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float }).expect("create");
    for v in out { w.write_sample(v).expect("write"); }
    w.finalize().expect("finalize");
}
