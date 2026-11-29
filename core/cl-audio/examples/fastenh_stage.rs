//! Developer tool: the Strong noise stage on its own (no auto gain, mute or limiter), delay-compensated.
//! `fastenh_stage in.wav out.wav` (48 kHz mono or stereo, f32 or i16) writes the stage's raw output, same length as the input.
//! Used to compare the stage with an offline prototype. Never commit WAVs: they are people's voices.
use cl_audio::{testing::FastEnhStage, FRAME};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 { eprintln!("usage: fastenh_stage in.wav out.wav"); std::process::exit(2); }
    let mut r = hound::WavReader::open(&a[1]).expect("open");
    let spec = r.spec();
    assert_eq!(spec.sample_rate, 48000, "48 kHz only");
    let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => r.samples::<f32>().map(|v| v.unwrap_or(0.0)).collect(),
        (hound::SampleFormat::Int, 16) => r.samples::<i16>().map(|v| v.unwrap_or(0) as f32 / 32768.0).collect(),
        _ => panic!("need f32 or i16"),
    };
    let ch = spec.channels as usize;
    let x: Vec<f32> = if ch == 1 { raw } else { raw.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect() };
    let mut st = FastEnhStage::new().expect("stage");
    let d = st.delay_samples();
    let mut out = Vec::with_capacity(x.len() + d + 2 * FRAME);
    let tail = vec![0f32; d + FRAME];
    for c in x.iter().chain(tail.iter()).copied().collect::<Vec<f32>>().chunks(FRAME) {
        let mut f = [0f32; FRAME];
        f[..c.len()].copy_from_slice(c);
        st.process(&mut f);
        out.extend_from_slice(&f);
    }
    assert_eq!(st.underruns(), 0);
    let mut w = hound::WavWriter::create(&a[2], hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float }).expect("create");
    for v in out.iter().skip(d).take(x.len()) { w.write_sample(*v).expect("write"); }
    w.finalize().expect("finalize");
    println!("delay {d} samples compensated; {} samples written", x.len());
}
