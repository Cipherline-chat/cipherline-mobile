//! WebRTC audio processing (pure-Rust `sonora`): high-pass filter + AGC2 (adaptive digital gain, fixed gain, limiter).
use crate::config::Config;
use crate::FRAME;
use sonora::config as sc;
use sonora::{AudioProcessing, StreamConfig};

pub(crate) struct Apm { apm: AudioProcessing, out: [f32; FRAME] }

impl Apm {
    pub fn new(cfg: &Config) -> Self {
        let a = &cfg.apm;
        let mut c = sc::Config::default();
        c.pipeline.maximum_internal_processing_rate = sc::MaxProcessingRate::Rate48kHz;
        if a.hpf { c.high_pass_filter = Some(sc::HighPassFilter::default()); }
        if a.agc2.enabled {
            let g = &a.agc2;
            c.gain_controller2 = Some(sc::GainController2 {
                input_volume_controller: false,
                adaptive_digital: if g.adaptive { Some(sc::AdaptiveDigital { headroom_db: g.headroom_db, max_gain_db: g.max_gain_db, initial_gain_db: g.initial_gain_db, max_gain_change_db_per_second: g.max_gain_change_db_per_second, max_output_noise_level_dbfs: g.max_output_noise_level_dbfs }) } else { None },
                fixed_digital: sc::FixedDigital { gain_db: g.fixed_gain_db },
            });
        }
        let sc48 = StreamConfig::new(48000, 1);
        let apm = AudioProcessing::builder().config(c).capture_config(sc48).render_config(sc48).build();
        Self { apm, out: [0.0; FRAME] }
    }
    /// Returns false (frame left untouched) if the APM rejected the frame.
    pub fn process(&mut self, frame: &mut [f32; FRAME]) -> bool {
        if self.apm.process_capture_f32(&[&frame[..]], &mut [&mut self.out[..]]).is_err() { return false; }
        frame.copy_from_slice(&self.out);
        true
    }
}
