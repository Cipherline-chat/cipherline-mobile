//! Speed of the FastEnhancer interpreter: microseconds per 16 ms hop, single thread.
//!     cargo run --release -p cl-audio --example fastenh_bench [hops]
//! The machine's load average is printed with the numbers because timings on a busy box are meaningless without it.
use cl_audio::testing::FastEnhProbe;
use std::time::Instant;

fn load() { if let Ok(l) = std::fs::read_to_string("/proc/loadavg") { println!("loadavg: {}", l.trim()); } }

fn main() {
    let hops: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(4000);
    load();
    let mut both = vec![0.0f64; hops];
    let mut sink = 0.0f32;
    for (name, small) in [("B", false), ("S", true)] {
        let Some(mut p) = FastEnhProbe::new(small) else { println!("model {name} failed to load"); return };
        let mut sum200 = 0.0f32;
        let Some(mut q) = FastEnhProbe::new(small) else { return };
        for _ in 0..200 { sum200 += q.hop(); }
        println!("{name}: checksum of the first 200 hops {sum200} (build-independent: compare it across native and wasm)");
        for _ in 0..50 { sink += p.hop(); } // warm-up
        let mut t: Vec<f64> = (0..hops).map(|_| { let s = Instant::now(); sink += p.hop(); s.elapsed().as_secs_f64() * 1e6 }).collect();
        for (b, v) in both.iter_mut().zip(&t) { *b += v; }
        t.sort_by(|a, b| a.total_cmp(b));
        println!("{name}: median {:.1} us/hop, min {:.1}, p90 {:.1}, p99 {:.1} ({} hops)", t[t.len() / 2], t[0], t[t.len() * 9 / 10], t[t.len() * 99 / 100], t.len());
    }
    both.sort_by(|a, b| a.total_cmp(b));
    println!("B+S: median {:.1} us per 16 ms hop pair (checksum {sink})", both[both.len() / 2]);
    load();
}
