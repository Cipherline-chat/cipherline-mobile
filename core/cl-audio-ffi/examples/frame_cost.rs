//! Per-10 ms-frame cost of the phone's audio path, through the same in-place C ABI the capture hook calls.
//!   cargo run --release -p cl-audio-ffi --example frame_cost [seconds]        (default 30 s of the synthetic golden input, looped)
//! Prints, per mode, the AUDIO-THREAD time per frame (median / p99 / max, ms) and the share of one core that is (mean / 10 ms); for Strong it also prints
//! the WORKER's cost (process CPU time minus the audio thread's, per 10 ms of audio) and how many frames the worker answered in time. Timings
//! come from this machine: run it on the target hardware (an emulator or a phone) before reading anything into them.
use cl_audio_ffi::*;
use std::time::{Duration, Instant};

fn cpu_thread_ns() -> Option<u64> { std::fs::read_to_string("/proc/thread-self/schedstat").ok()?.split_whitespace().next()?.parse().ok() }
fn cpu_proc_s() -> Option<f64> { // user+system of the whole process (Linux)
    let s = std::fs::read_to_string("/proc/self/stat").ok()?; let f: Vec<&str> = s.rsplit(')').next()?.split_whitespace().collect();
    Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
}
fn load() -> String { std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim().to_string() }

fn main() {
    let secs: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(30);
    let raw = include_bytes!("../tests/golden/input.f32");
    let one: Vec<f32> = raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let frames = secs * 100;
    println!("load average at start: {}   (timings on a busy box are inflated)", load());
    for (name, noise, paced) in [("off", 0u32, false), ("light", 1, false), ("strong (inline Light + worker)", 2, true)] {
        cl_audio::testing::assume_speech(true);
        let c = cla_new(48_000);
        assert_eq!(unsafe { cla_set_settings(c, noise, 1, 0.0, 0, 1) }, 1);
        if noise == 2 { let t = Instant::now(); loop { let mut w = [0u32; STATS_WORDS]; unsafe { cla_stats(c, w.as_mut_ptr()) }; if w[20] != 1 || t.elapsed() > Duration::from_secs(30) { println!("  strong worker ready after {:.0} ms", t.elapsed().as_secs_f64() * 1e3); break; } std::thread::sleep(Duration::from_millis(5)); } }
        let mut buf = vec![0f32; 480];
        let (mut wall, mut cpu) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        let (p0, t0) = (cpu_proc_s(), Instant::now());
        let a0 = cpu_thread_ns();
        for i in 0..frames {
            let o = (i * 480) % (one.len() - 480);
            buf.copy_from_slice(&one[o..o + 480]);
            let (c0, s) = (cpu_thread_ns(), Instant::now());
            assert_eq!(unsafe { cla_process_48k(c, buf.as_mut_ptr(), 480) }, OK);
            wall.push(s.elapsed().as_secs_f64() * 1e3);
            if let (Some(a), Some(b)) = (c0, cpu_thread_ns()) { cpu.push((b - a) as f64 / 1e6); }
            if paced { let due = Duration::from_millis(10 * (i as u64 + 1)); if let Some(w) = due.checked_sub(t0.elapsed()) { std::thread::sleep(w); } }
        }
        let audio_thread_cpu = a0.zip(cpu_thread_ns()).map(|(a, b)| (b - a) as f64 / 1e9);
        let proc_cpu = p0.zip(cpu_proc_s()).map(|(a, b)| b - a);
        let q = |v: &mut Vec<f64>, p: f64| { v.sort_by(|a, b| a.total_cmp(b)); v[((v.len() - 1) as f64 * p) as usize] };
        let mean = wall.iter().sum::<f64>() / wall.len() as f64;
        println!("{name}: {frames} frames ({secs} s): audio-thread wall per frame median {:.3} ms  p99 {:.3} ms  max {:.3} ms  mean {:.3} ms  (= {:.1} % of one core's 10 ms)", q(&mut wall.clone(), 0.5), q(&mut wall.clone(), 0.99), q(&mut wall, 1.0), mean, mean / 10.0 * 100.0);
        if !cpu.is_empty() { println!("    audio-thread CPU per frame median {:.3} ms  p99 {:.3} ms", q(&mut cpu.clone(), 0.5), q(&mut cpu, 0.99)); }
        if let (Some(at), Some(pc)) = (audio_thread_cpu, proc_cpu) { if noise == 2 { println!("    whole process CPU {:.1} % of one core: audio thread {:.1} % + worker (and its wake-ups) {:.1} %", pc / secs as f64 * 100.0, at / secs as f64 * 100.0, (pc - at) / secs as f64 * 100.0); } }
        let mut w = [0u32; STATS_WORDS]; unsafe { cla_stats(c, w.as_mut_ptr()) };
        if noise == 2 { println!("    strong state {} (2 on, 3 paused): {} frames from Strong, {} from Light, {} late, {} pauses; delay {} samples", w[20], w[21], w[22], w[23], w[24], w[27]); }
        unsafe { cla_free(c) };
    }
    println!("load average at end: {}", load());
}
