//! Steady-state `cla_process_48k*` must not allocate (real-time hygiene). Own test binary: it installs a counting global allocator.
mod common;
use cl_audio_ffi::*;
use common::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { ALLOCS.fetch_add(1, Ordering::Relaxed); System.alloc(l) }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { System.dealloc(p, l) }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { ALLOCS.fetch_add(1, Ordering::Relaxed); System.realloc(p, l, n) }
}
#[global_allocator]
static A: Counting = Counting;

/// 3 s warm-up, then 60 s counted.
fn allocs_over_60s(noise: u32, auto_gain: u32, block: usize, s16: bool) -> usize {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let sp = speech(63.0, -30.0, 1);
    let mut data: Vec<f32> = if s16 { sp.iter().map(|v| v * 32768.0).collect() } else { sp };
    let c = cla_new(48_000);
    assert!(unsafe { cla_set_settings(c, noise, auto_gain, 6.0, 0, 1) } == 1);
    let run = |d: &mut [f32]| for ch in d.chunks_mut(block) { if ch.len() == block { let st = unsafe { if s16 { cla_process_48k_s16(c, ch.as_mut_ptr(), block as u32) } else { cla_process_48k(c, ch.as_mut_ptr(), block as u32) } }; assert_eq!(st, OK); } };
    let (warm, rest) = data.split_at_mut(48_000 * 3);
    run(warm);
    let before = ALLOCS.load(Ordering::Relaxed);
    run(rest);
    let n = ALLOCS.load(Ordering::Relaxed) - before;
    unsafe { cla_free(c) };
    n
}

#[test]
fn processing_is_allocation_free_after_warm_up() {
    for (noise, auto, block, s16) in [(1u32, 1u32, 480usize, false), (1, 1, 480, true), (1, 1, 960, true), (0, 1, 480, true), (1, 0, 480, true), (0, 0, 480, false)] {
        let n = allocs_over_60s(noise, auto, block, s16);
        println!("noise {noise} auto {auto} block {block} s16 {s16}: {n} allocations in 60 s");
        assert_eq!(n, 0, "noise {noise} auto {auto} block {block} s16 {s16}");
    }
}
