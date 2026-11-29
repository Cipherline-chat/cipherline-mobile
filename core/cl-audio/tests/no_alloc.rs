//! Steady-state `push_into` must not allocate (real-time hygiene). Own test binary: it installs a counting global allocator.
mod common;
use cl_audio::{Engine, NoiseProfile, Settings};
use common::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
/// the counter is global, so tests in this binary must not overlap
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { ALLOCS.fetch_add(1, Ordering::Relaxed); System.alloc(l) }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { System.dealloc(p, l) }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { ALLOCS.fetch_add(1, Ordering::Relaxed); System.realloc(p, l, n) }
}
#[global_allocator]
static A: Counting = Counting;

fn steady_state_allocs(noise: NoiseProfile, rate: u32, block: usize) -> usize {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let sp = speech(6.0, rate, -30.0, 40.0, 1);
    let mut e = Engine::new(&Settings { noise, ..Settings::default() }, rate).expect("engine");
    let mut out: Vec<f32> = Vec::with_capacity(48000);
    // 3 s warm-up lets every lazily-grown buffer reach its final size
    for c in sp.samples[..rate as usize * 3].chunks(block) { out.clear(); e.push_into(c, &mut out); }
    let before = ALLOCS.load(Ordering::Relaxed);
    for c in sp.samples[rate as usize * 3..].chunks(block) { out.clear(); e.push_into(c, &mut out); }
    ALLOCS.load(Ordering::Relaxed) - before
}

#[test]
fn push_into_is_allocation_free_in_steady_state() {
    for (rate, block) in [(48000u32, 480usize), (48000, 128), (44100, 441), (16000, 160), (96000, 960)] {
        for noise in [NoiseProfile::Light, NoiseProfile::Off, NoiseProfile::Strong] {
            let n = steady_state_allocs(noise, rate, block);
            println!("{noise:?} @ {rate} Hz block {block}: {n} allocations in 3 s");
            assert_eq!(n, 0, "{noise:?} @ {rate} Hz block {block}");
        }
    }
}

/// The tract runtime (DeepFilterNet) is outside our control: report its allocation count, don't assert it.
#[cfg(feature = "dfn-core")]
#[test]
fn dfn_allocations_are_reported() {
    let n = steady_state_allocs(NoiseProfile::StrongStd, 48000, 480);
    println!("StrongStd @ 48000 Hz block 480: {n} allocations in 3 s (tract runtime; not asserted)");
}

/// The FastEnhancer interpreter allocates everything up front: running hops allocates nothing.
#[test]
fn fastenhancer_hops_are_allocation_free_in_steady_state() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for small in [false, true] {
        let mut p = cl_audio::testing::FastEnhProbe::new(small).expect("model");
        for _ in 0..3 { p.hop(); }
        let before = ALLOCS.load(Ordering::Relaxed);
        for _ in 0..200 { std::hint::black_box(p.hop()); }
        let n = ALLOCS.load(Ordering::Relaxed) - before;
        println!("FastEnhancer {}: {n} allocations in 200 hops", if small { "S" } else { "B" });
        assert_eq!(n, 0, "model {}", if small { "S" } else { "B" });
    }
}

/// The Strong stage on its own (decimate, models, scheduler, interpolators, band merge): its first frames fill buffers, then nothing allocates.
#[test]
fn fastenh_stage_is_allocation_free_in_steady_state() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut st = cl_audio::testing::FastEnhStage::new().expect("stage");
    let mut f = [0f32; cl_audio::FRAME];
    let mut feed = |st: &mut cl_audio::testing::FastEnhStage, k: usize| { for (i, v) in f.iter_mut().enumerate() { *v = 0.05 * (((k * cl_audio::FRAME + i) as f32) * 0.03).sin() + 0.01 * ((i * 7919 + k * 31) % 17) as f32; } st.process(&mut f); };
    for k in 0..40 { feed(&mut st, k); }
    let before = ALLOCS.load(Ordering::Relaxed);
    for k in 40..640 { feed(&mut st, k); }
    let n = ALLOCS.load(Ordering::Relaxed) - before;
    println!("FastEnh stage: {n} allocations in 600 frames");
    assert_eq!(n, 0);
    assert_eq!(st.underruns(), 0);
}
