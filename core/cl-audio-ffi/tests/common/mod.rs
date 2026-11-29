//! Synthetic speech-like audio (no recordings): a gliding-pitch pulse train through three formant resonators with a
//! syllable envelope, plus a little room noise. Deterministic.
#![allow(dead_code)]
pub struct Rng(u64);
impl Rng {
    pub fn new(s: u64) -> Self { Self(s | 1) }
    pub fn next_f32(&mut self) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0 }
}
struct Reso { a1: f32, a2: f32, g: f32, z1: f32, z2: f32 }
impl Reso {
    fn new(f: f32, bw: f32, sr: f32) -> Self { let r = (-std::f32::consts::PI * bw / sr).exp(); let th = 2.0 * std::f32::consts::PI * f / sr; Self { a1: 2.0 * r * th.cos(), a2: -r * r, g: 1.0 - r, z1: 0.0, z2: 0.0 } }
    fn p(&mut self, x: f32) -> f32 { let y = self.g * x + self.a1 * self.z1 + self.a2 * self.z2; self.z2 = self.z1; self.z1 = y; y }
}
/// `secs` of speech-like audio at 48 kHz whose voiced RMS is about `level_dbfs`.
pub fn speech(secs: f32, level_dbfs: f32, seed: u64) -> Vec<f32> {
    let sr = 48_000.0f32; let n = (secs * sr) as usize;
    let mut rng = Rng::new(seed);
    let mut res = [Reso::new(700.0, 110.0, sr), Reso::new(1220.0, 120.0, sr), Reso::new(2600.0, 160.0, sr)];
    let (mut phase, mut out) = (0.0f32, Vec::with_capacity(n));
    for i in 0..n {
        let t = i as f32 / sr;
        let f0 = 120.0 + 25.0 * (2.0 * std::f32::consts::PI * 0.7 * t).sin();
        phase += f0 / sr; let pulse = if phase >= 1.0 { phase -= 1.0; 1.0 } else { 0.0 };
        let env = (0.5 + 0.5 * (2.0 * std::f32::consts::PI * 3.0 * t).sin()).powf(0.6);
        let v: f32 = res.iter_mut().map(|r| r.p(pulse + 0.02 * rng.next_f32())).sum();
        out.push(v * env + 0.002 * rng.next_f32());
    }
    let rms = (out.iter().map(|v| v * v).sum::<f32>() / n as f32).sqrt().max(1e-9);
    let g = 10f32.powf(level_dbfs / 20.0) / rms;
    out.iter().map(|v| v * g).collect()
}
pub fn rms_db(x: &[f32]) -> f32 { let r = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt(); 20.0 * r.max(1e-9).log10() }
pub fn tone(secs: f32, hz: f32, level_dbfs: f32) -> Vec<f32> {
    let a = 10f32.powf(level_dbfs / 20.0) * 2f32.sqrt();
    (0..(secs * 48_000.0) as usize).map(|i| a * (2.0 * std::f32::consts::PI * hz * i as f32 / 48_000.0).sin()).collect()
}
