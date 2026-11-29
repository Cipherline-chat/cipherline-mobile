//! FastEnhancer speech enhancement (MIT, https://github.com/aask1357/fastenhancer; weights in
//! `assets/fastenhancer_{b,s}_dns16.bin`, see `assets/README.md`), run by our own interpreter (`nnlite.rs`).
//!
//! A streaming model at 16 kHz: every call takes one hop of 256 samples (16 ms) and returns the enhanced hop,
//! carrying five small caches (the previous hop for the STFT, the overlap-add tail, three GRU states) from call to
//! call. The STFT window is 512 samples, so the output lags the input as in the reference implementation. B has
//! 96 k parameters and S 200 k. Checked against onnxruntime in the tests below.
use crate::nnlite::Net;

/// Samples per call (16 kHz).
pub(crate) const HOP: usize = 256;

const BLOB_B: &[u8] = include_bytes!("../assets/fastenhancer_b_dns16.bin");
const BLOB_S: &[u8] = include_bytes!("../assets/fastenhancer_s_dns16.bin");

pub(crate) struct FastEnhancer {
    net: Net,
}

impl FastEnhancer {
    /// `blob` is a network converted by `tools/onnx_to_blob.py` with the FastEnhancer streaming signature:
    /// inputs `wav_in[256]` and five caches, outputs `wav_out[256]` and the five updated caches.
    pub fn new(blob: &[u8]) -> Result<Self, String> {
        let net = Net::from_blob(blob)?;
        if net.n_inputs() != 6 || net.n_outputs() != 6 { return Err("fastenhancer: expected 6 inputs and 6 outputs".into()); }
        if net.input_len(0) != HOP || net.output_len(0) != HOP { return Err("fastenhancer: wav_in/wav_out must be 256 samples".into()); }
        for i in 1..6 {
            if net.input_len(i) == 0 || net.input_len(i) != net.output_len(i) { return Err(format!("fastenhancer: cache {} size mismatch", i - 1)); }
        }
        Ok(Self { net })
    }

    pub fn model_b() -> Result<Self, String> { Self::new(BLOB_B) }
    pub fn model_s() -> Result<Self, String> { Self::new(BLOB_S) }

    /// Back to the initial state (all caches zero).
    pub fn reset(&mut self) {
        for i in 1..6 { self.net.input_mut(i).fill(0.0); }
    }

    /// One hop of 16 kHz audio in, one hop out. Never allocates; NaN/Inf input yields garbage out (and poisons the
    /// caches until `reset`) but never panics.
    pub fn process_hop(&mut self, input: &[f32; HOP], output: &mut [f32; HOP]) {
        self.net.input_mut(0).copy_from_slice(input);
        self.net.run();
        output.copy_from_slice(self.net.output(0));
        for i in 1..6 { self.net.feed_back(i, i); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic test signal, hop `h`: three amplitude-modulated sines plus LCG noise. The same formula runs in
    /// the Python that produced the fixtures (onnxruntime 1.2x, fastenhancer_{b,s}.onnx).
    pub(crate) fn signal(hops: usize) -> Vec<f32> {
        let tau = std::f64::consts::TAU;
        let mut s: u32 = 12345;
        (0..hops * HOP).map(|i| {
            let t = i as f64 / 16000.0;
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((s >> 8) as f64 / 16777216.0 - 0.5) * 0.04;
            (0.2 * (tau * 140.0 * t).sin() * (1.0 + 0.5 * (tau * 3.0 * t).sin())
                + 0.08 * (tau * 900.0 * t).sin() * (0.5 + 0.5 * (tau * 1.7 * t).sin())
                + 0.02 * (tau * 3777.0 * t).sin()
                + noise) as f32
        }).collect()
    }

    const REF_B: &str = include_str!("../tests/fixtures/fastenhancer_b_ref.txt");
    const REF_S: &str = include_str!("../tests/fixtures/fastenhancer_s_ref.txt");

    fn run(m: &mut FastEnhancer, x: &[f32]) -> Vec<[f32; HOP]> {
        x.chunks_exact(HOP).map(|c| {
            let mut i = [0f32; HOP]; i.copy_from_slice(c);
            let mut o = [0f32; HOP];
            m.process_hop(&i, &mut o);
            o
        }).collect()
    }

    /// Each fixture line: hop, first 8 output samples, sum of the hop's output, sum of squares.
    fn check_against(m: &mut FastEnhancer, fixture: &str, name: &str) {
        let rows: Vec<Vec<f64>> = fixture.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| l.split_whitespace().map(|v| v.parse().unwrap_or(f64::NAN)).collect()).collect();
        assert!(rows.len() >= 60, "{name}: fixture has {} hops", rows.len());
        let out = run(m, &signal(rows.len()));
        let (mut worst, mut worst_sum, mut worst_sq) = (0f64, 0f64, 0f64);
        for (h, (r, o)) in rows.iter().zip(&out).enumerate() {
            assert_eq!(r.len(), 11, "{name}: fixture line {h}");
            for i in 0..8 { worst = worst.max((o[i] as f64 - r[1 + i]).abs()); }
            let sum: f64 = o.iter().map(|&v| v as f64).sum();
            let sq: f64 = o.iter().map(|&v| (v as f64) * (v as f64)).sum();
            worst_sum = worst_sum.max((sum - r[9]).abs());
            worst_sq = worst_sq.max((sq - r[10]).abs());
        }
        println!("{name}: max abs error over {} hops: first-8 samples {worst:.2e}, hop sums {worst_sum:.2e}, hop sums of squares {worst_sq:.2e}", rows.len());
        assert!(worst < 1e-5, "{name}: sample error {worst}");
        assert!(worst_sum < 1e-4, "{name}: sum error {worst_sum}");
        assert!(worst_sq < 1e-5, "{name}: sumsq error {worst_sq}");
        // the check is not vacuous: the model actually produced a signal
        assert!(out.iter().any(|o| o.iter().any(|v| v.abs() > 1e-3)), "{name}: output is silent");
    }

    #[test]
    fn model_b_matches_onnxruntime() {
        let mut m = FastEnhancer::model_b().unwrap();
        check_against(&mut m, REF_B, "B");
    }

    #[test]
    fn model_s_matches_onnxruntime() {
        let mut m = FastEnhancer::model_s().unwrap();
        check_against(&mut m, REF_S, "S");
    }

    #[test]
    fn reset_restores_the_initial_behaviour_exactly() {
        for mk in [FastEnhancer::model_b, FastEnhancer::model_s] {
            let mut m = mk().unwrap();
            let x = signal(20);
            let a = run(&mut m, &x);
            let _ = run(&mut m, &signal(7)); // different state
            m.reset();
            let b = run(&mut m, &x);
            assert!(a == b, "output after reset() differs from a fresh run");
        }
    }

    #[test]
    fn silence_in_gives_near_silence_out() {
        for mk in [FastEnhancer::model_b, FastEnhancer::model_s] {
            let mut m = mk().unwrap();
            let out = run(&mut m, &vec![0.0f32; 30 * HOP]);
            let peak = out.iter().flatten().fold(0f32, |a, &v| a.max(v.abs()));
            assert!(peak < 1e-3, "silence produced a peak of {peak}");
        }
    }

    #[test]
    fn nan_and_inf_input_never_panic_and_reset_recovers() {
        for mk in [FastEnhancer::model_b, FastEnhancer::model_s] {
            let mut m = mk().unwrap();
            let mut o = [0f32; HOP];
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
                m.process_hop(&[bad; HOP], &mut o);
                let mut mix = [0.1f32; HOP];
                mix[3] = bad;
                m.process_hop(&mix, &mut o);
            }
            m.reset();
            let x = signal(10);
            for h in run(&mut m, &x) { assert!(h.iter().all(|v| v.is_finite()), "non-finite output after reset"); }
        }
    }

    #[test]
    fn malformed_blobs_are_errors_not_panics() {
        assert!(FastEnhancer::new(&[]).is_err());
        assert!(FastEnhancer::new(b"CLNN\x01\x00\x00\x00").is_err());
        for len in [4, 9, 100, 1000, BLOB_B.len() / 2, BLOB_B.len() - 1] {
            assert!(FastEnhancer::new(&BLOB_B[..len]).is_err(), "truncated to {len} bytes");
        }
        let mut bad = BLOB_B.to_vec();
        bad[8] = 0xff; bad[9] = 0xff; bad[10] = 0xff; bad[11] = 0x7f; // absurd buffer count
        assert!(FastEnhancer::new(&bad).is_err());
        // flip single bytes all over the file: whatever happens, it must be Ok or Err, never a panic
        for pos in (0..BLOB_S.len()).step_by(1499) {
            let mut b = BLOB_S.to_vec();
            b[pos] ^= 0x5a;
            if let Ok(mut m) = FastEnhancer::new(&b) { let mut o = [0f32; HOP]; m.process_hop(&[0.1; HOP], &mut o); }
        }
    }

    /// Developer aid: `FASTENH_DUMP=/path/prefix cargo test ... dump_outputs` writes the raw f32 output of every hop.
    #[test]
    fn dump_outputs() {
        let Ok(prefix) = std::env::var("FASTENH_DUMP") else { return };
        for (name, mk) in [("b", FastEnhancer::model_b as fn() -> Result<FastEnhancer, String>), ("s", FastEnhancer::model_s)] {
            let mut m = mk().unwrap();
            let bytes: Vec<u8> = run(&mut m, &signal(80)).iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(format!("{prefix}_{name}.f32"), bytes).unwrap();
        }
    }
}
