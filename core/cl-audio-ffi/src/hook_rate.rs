//! 16 / 24 / 32 kHz hooks: resample the hook's 10 ms frame up to 48 kHz for the engine and back down afterwards, in place and without
//! allocating after `new`. rubato's FFT resampler with fixed 10 ms chunks (the same one `cl-audio` uses for its own non-48 kHz input).
use rubato::{FftFixedInOut, Resampler};

pub struct RateAdapter {
    /// floats per 10 ms hook frame (= rate / 100)
    pub n: usize,
    up: FftFixedInOut<f32>,
    down: FftFixedInOut<f32>,
    win: Vec<Vec<f32>>,
    wup: Vec<Vec<f32>>,
    wdn_in: Vec<Vec<f32>>,
    wdn_out: Vec<Vec<f32>>,
}

impl RateAdapter {
    /// `rate` must make a 10 ms frame of a whole, resampler-friendly size (8000..=96000, a multiple of 100 that divides 48000's chunking).
    pub fn new(rate: u32) -> Option<Self> {
        if !(8000..48_000).contains(&rate) || rate % 100 != 0 { return None; }
        let n = (rate / 100) as usize;
        let up = FftFixedInOut::<f32>::new(rate as usize, 48_000, 480, 1).ok()?;
        let down = FftFixedInOut::<f32>::new(48_000, rate as usize, n, 1).ok()?;
        if up.input_frames_next() != n || up.output_frames_next() != 480 || down.input_frames_next() != 480 || down.output_frames_next() != n { return None; }
        Some(Self { n, win: vec![vec![0.0; n]], wup: up.output_buffer_allocate(true), wdn_in: vec![vec![0.0; 480]], wdn_out: down.output_buffer_allocate(true), up, down })
    }
    /// `x`: the hook frame (`n` floats, scaled by `1 / k`); appends 480 samples at 48 kHz, unit scale, to `out`.
    pub fn up(&mut self, x: &[f32], k: f32, out: &mut Vec<f32>) -> bool {
        for (d, s) in self.win[0].iter_mut().zip(x) { *d = s * k; }
        if self.up.process_into_buffer(&self.win, &mut self.wup, None).is_err() { return false; }
        out.extend_from_slice(&self.wup[0][..480]);
        true
    }
    /// `y48`: 480 processed samples at 48 kHz (unit scale); writes `n` floats at the hook rate, scaled by `scale`, clamped to full scale.
    pub fn down(&mut self, y48: &[f32], buf: &mut [f32], scale: f32) -> bool {
        if y48.len() != 480 { return false; }
        self.wdn_in[0].copy_from_slice(y48);
        if self.down.process_into_buffer(&self.wdn_in, &mut self.wdn_out, None).is_err() { return false; }
        let hi = if scale == 1.0 { 1.0 } else { scale - 1.0 };
        for (d, s) in buf.iter_mut().zip(self.wdn_out[0].iter()) { *d = (s * scale).clamp(-scale, hi); }
        true
    }
}
