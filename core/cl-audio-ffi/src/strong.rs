//! "Strong" noise suppression on the phone: the desktop design, in Rust.
//!
//! Desktop (apps/desktop/src/audio/clAudioWorklet.js "NATIVE MODE", utils/clAudioNative.ts, docs: worklog
//! 2026-11-22-audio-fastenhancer): Strong is FastEnhancer B+S. It costs about 3 ms of CPU per 10 ms frame, more than an
//! audio-thread slot may take, so it runs on a WORKER thread while the audio thread always runs the cheap Light engine as
//! a safety net. For every 10 ms frame the audio thread plays the worker's answer if it is there, and Light's frame of the
//! SAME moment if it is not. The two engines delay audio differently (Strong 3072 samples, Light 480), so Light's content is
//! delayed by the difference (`align`) and both play out `JITTER_FRAMES` frames after they were captured: a late answer
//! costs nothing audible. A worker that keeps missing frames is paused (Light plays, frames keep flowing) and comes back
//! after a healthy stretch, each further pause doubling the wait, so a phone that cannot keep up settles on Light.
//!
//! The hand-off is two fixed rings of 10 ms slots (no allocation, no lock on the audio thread). Everything the worker
//! needs from the control thread (settings, gate, device changes) goes through a small mutex-guarded command list that only
//! the control thread and the worker touch.
use cl_audio::{Engine, NoiseProfile, Settings};
use std::cell::UnsafeCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::Duration;

pub const FRAME: usize = 480;
/// What the Strong engine reports as its delay (`Engine::delay_samples`); verified when the worker is ready (a different
/// figure would misalign Light and Strong, so the worker then counts as failed). Desktop: `CL_STRONG_ENGINE_DELAY_SAMPLES`.
pub const ENGINE_DELAY: usize = 3072;
/// Frames of playout delay reserved for the hand-off. Desktop: `CL_NATIVE_JITTER_FRAMES` = 3.
pub const JITTER_FRAMES: u64 = 3;
const RING: usize = 256; // slots per ring (2.56 s); power of two
const LBUF: usize = 8; // aligned-Light frames kept: > JITTER_FRAMES
const PREROLL: u64 = ((ENGINE_DELAY + FRAME - 1) / FRAME) as u64; // frames before the worker's output is our audio, not its start-up state
const DECLICK: usize = 32;
// health, same numbers as the worklet
const FAIL_WINDOW: u32 = 500; // frames per evaluation (5 s)
const FAIL_PCT: u32 = 2;
const DEAD_FRAMES: u32 = 30; // missing in a row
const RESUME_FRAMES: u32 = 1000;
const RESUME_MAX_FRAMES: u32 = 6000;
const RESUME_LATE_PCT: u32 = 1;
const START_GRACE: u64 = 100; // frames after the first answer in which a missing reply is not counted
/// A worker that fell 2.5 s behind (the input ring is full) is left to drain for this many frames, then the hand-off starts over (new base, new preroll).
const RESYNC_FRAMES: u64 = 500;

/// What plays at the moment (stats word 20).
pub const STATE_OFF: u32 = 0;
pub const STATE_WARMING: u32 = 1;
pub const STATE_ON: u32 = 2;
pub const STATE_PAUSED: u32 = 3;
pub const STATE_FAILED: u32 = 4;

struct Slot { tag: AtomicU64, data: UnsafeCell<[f32; FRAME]> }
// SAFETY: a slot's data is written by exactly one side before it publishes `tag` (release) and read by the other only after it
// sees the tag (acquire); the ring is sized so that the writer cannot reach a slot the reader still needs (see `step`, `worker`).
unsafe impl Sync for Slot {}
impl Slot { fn new() -> Self { Slot { tag: AtomicU64::new(0), data: UnsafeCell::new([0.0; FRAME]) } } }
fn ring() -> Box<[Slot]> { (0..RING).map(|_| Slot::new()).collect() }

enum Cmd { Settings(Settings), Gate(Option<f32>), DeviceChanged(Option<f32>), InitialGain(f32) }

pub struct Shared {
    input: Box<[Slot]>,
    reply: Box<[Slot]>,
    /// first frame number the worker will be sent; `u64::MAX` until the audio thread has chosen it
    base: AtomicU64,
    consumed: AtomicU64,
    stop: AtomicBool,
    ready: AtomicBool,
    failed: AtomicBool,
    gen: AtomicU32,
    /// bumped by the audio thread when the hand-off starts over after a stall; the worker then waits for a new `base`
    epoch: AtomicU32,
    cmds: Mutex<Vec<Cmd>>,
    done_frames: AtomicU64,
}

/// Control-thread side: start the worker (it builds the Strong engine itself, off every other thread), talk to it, stop it.
pub struct StrongHost {
    sh: Arc<Shared>,
    th: Thread,
    // ---- audio-thread state (only `step` touches it) ----
    f: u64,
    nat_start: Option<u64>,
    dead: bool,
    dead_at: u64,
    last_sent: Option<u64>,
    align: Vec<f32>,
    apos: usize,
    lbuf: Box<[[f32; FRAME]; LBUF]>,
    prev_last: f32,
    prev_src: u8, // 0 none yet, 1 light, 2 native
    h: Health,
    pub played_native: u64,
    pub played_light: u64,
    pub late: u64,
}

impl Drop for StrongHost { fn drop(&mut self) { self.stop(); } }

#[derive(Default)]
struct Health { win_f: u32, win_late: u32, miss_run: u32, paused: bool, pauses: u32, need: u32, rec_f: u32, rec_late: u32 }

impl StrongHost {
    /// `light_delay`: `Engine::delay_samples` of the Light engine that runs beside this (the extra delay of its content is
    /// `ENGINE_DELAY - light_delay`). `s` must request `NoiseProfile::Strong`.
    pub fn start(s: Settings, gate: Option<f32>, initial_gain: Option<f32>, light_delay: usize) -> StrongHost {
        let sh = Arc::new(Shared {
            input: ring(), reply: ring(), base: AtomicU64::new(u64::MAX), consumed: AtomicU64::new(0),
            stop: AtomicBool::new(false), ready: AtomicBool::new(false), failed: AtomicBool::new(false),
            gen: AtomicU32::new(0), epoch: AtomicU32::new(0), cmds: Mutex::new(Vec::new()), done_frames: AtomicU64::new(0),
        });
        let w = sh.clone();
        let jh = thread::Builder::new().name("cl-audio-strong".into()).spawn(move || worker(w, s, gate, initial_gain));
        let th = match jh { Ok(j) => j.thread().clone(), Err(_) => { sh.failed.store(true, Release); thread::current() } };
        let align = ENGINE_DELAY.saturating_sub(light_delay);
        StrongHost {
            sh, th, f: 0, nat_start: None, dead: false, dead_at: 0, last_sent: None, align: vec![0.0; align], apos: 0, lbuf: Box::new([[0.0; FRAME]; LBUF]),
            prev_last: 0.0, prev_src: 0, h: Health { need: RESUME_FRAMES, ..Default::default() }, played_native: 0, played_light: 0, late: 0,
        }
    }

    fn send(&self, c: Cmd) { if let Ok(mut v) = self.sh.cmds.lock() { v.push(c); self.sh.gen.fetch_add(1, Release); self.th.unpark(); } }
    pub fn set_settings(&self, s: Settings) { self.send(Cmd::Settings(s)) }
    pub fn set_gate(&self, g: Option<f32>) { self.send(Cmd::Gate(g)) }
    pub fn device_changed(&self, g: Option<f32>) { self.send(Cmd::DeviceChanged(g)) }
    pub fn set_initial_gain(&self, g: f32) { self.send(Cmd::InitialGain(g)) }
    /// Ask the worker to end. It is not joined (it may still be loading its model); it owns its own state and exits on its own.
    pub fn stop(&self) { self.sh.stop.store(true, Release); self.th.unpark(); }
    /// Failed for good only when the worker itself failed; a stalled worker is `dead` for a while and then restarted (see `step`).
    pub fn failed(&self) -> bool { self.sh.failed.load(Acquire) }

    pub fn state(&self) -> u32 {
        if self.failed() { STATE_FAILED } else if !self.sh.ready.load(Acquire) { STATE_WARMING } else if self.h.paused || self.dead { STATE_PAUSED } else { STATE_ON }
    }
    /// Mic-to-wire delay this mode adds, in samples (the engine's own plus the hand-off frames).
    pub fn delay_samples() -> usize { ENGINE_DELAY + FRAME * JITTER_FRAMES as usize }
    pub fn pauses(&self) -> u32 { self.h.pauses }
    pub fn worker_frames(&self) -> u64 { self.sh.done_frames.load(Relaxed) }

    /// Audio thread, once per 10 ms. `mic`: the unprocessed input frame; `light`: the Light engine's output for it;
    /// `out`: what to play now (the frame captured `JITTER_FRAMES` ago, from whichever engine has it). No allocation, no lock.
    pub fn step(&mut self, mic: &[f32], light: &[f32], out: &mut [f32]) {
        debug_assert!(mic.len() == FRAME && light.len() == FRAME && out.len() == FRAME);
        let f = self.f;
        self.f += 1;
        // 0. a worker that stalled and has since drained its backlog gets a fresh start: nothing it holds is our audio any more
        if self.dead && f >= self.dead_at + RESYNC_FRAMES && self.last_sent.map_or(true, |l| self.sh.consumed.load(Acquire) > l) {
            self.dead = false; self.nat_start = None; self.last_sent = None;
            self.h.paused = false; self.h.win_f = 0; self.h.win_late = 0; self.h.miss_run = 0;
            self.sh.base.store(u64::MAX, Release);
            self.sh.consumed.store(f, Release);
            self.sh.epoch.fetch_add(1, Release);
        }
        // 1. hand the frame to the worker (only once its engine is up: before that Light plays alone)
        if !self.dead && self.sh.ready.load(Acquire) && !self.sh.failed.load(Acquire) {
            if self.nat_start.is_none() { self.nat_start = Some(f); self.sh.base.store(f, Release); }
            if f.saturating_sub(self.sh.consumed.load(Acquire)) < (RING as u64) - 2 {
                let s = &self.sh.input[(f as usize) % RING];
                // SAFETY: the worker has consumed frame f - RING (checked above), so nobody reads this slot now.
                unsafe { (*s.data.get()).copy_from_slice(mic) };
                s.tag.store(f + 1, Release);
                self.last_sent = Some(f);
                self.th.unpark();
            } else { self.dead = true; self.dead_at = f; self.h.pauses += 1; } // the worker stalled for 2.5 s: Light only until it has drained, then a fresh start
        }
        // 2. Light's frame, delayed so that it lines up with the worker's
        let l = &mut self.lbuf[(f as usize) % LBUF];
        if self.align.is_empty() { l.copy_from_slice(light); }
        else { for i in 0..FRAME { let y = self.align[self.apos]; self.align[self.apos] = light[i]; self.apos += 1; if self.apos == self.align.len() { self.apos = 0; } l[i] = y; } }
        // 3. play the frame captured JITTER_FRAMES ago
        if f < JITTER_FRAMES { out.fill(0.0); return; }
        let g = f - JITTER_FRAMES;
        let counted = !self.dead && !self.sh.failed.load(Acquire) && self.nat_start.map_or(false, |s| g >= s + PREROLL);
        let mut native = false;
        if counted {
            let arrived = self.sh.reply[(g as usize) % RING].tag.load(Acquire) == g + 1;
            let grace = self.nat_start.map_or(true, |s| g < s + PREROLL + START_GRACE);
            if !grace { self.health(!arrived); }
            native = arrived && !self.h.paused;
            if !arrived && !grace { self.late += 1; }
        }
        let src: u8 = if native { 2 } else { 1 };
        if native {
            // SAFETY: the tag says the worker published frame g and it cannot reach this slot again before frame g + RING.
            let d = unsafe { &*self.sh.reply[(g as usize) % RING].data.get() };
            out.copy_from_slice(d);
            self.played_native += 1;
        } else { out.copy_from_slice(&self.lbuf[(g as usize) % LBUF]); self.played_light += 1; }
        if self.prev_src != 0 && src != self.prev_src {
            // bridge the switch from the last sample we played to the new source
            for (i, o) in out.iter_mut().take(DECLICK).enumerate() { let t = (i + 1) as f32 / DECLICK as f32; *o = self.prev_last + (*o - self.prev_last) * t; }
        }
        self.prev_src = src;
        self.prev_last = out[FRAME - 1];
    }

    fn health(&mut self, late: bool) {
        let h = &mut self.h;
        if !h.paused {
            h.win_f += 1; if late { h.win_late += 1; h.miss_run += 1; } else { h.miss_run = 0; }
            let bad = h.miss_run >= DEAD_FRAMES || (h.win_f >= FAIL_WINDOW && h.win_late * 100 > FAIL_PCT * h.win_f);
            if bad { h.paused = true; h.pauses += 1; h.need = (RESUME_FRAMES << (h.pauses - 1).min(3)).min(RESUME_MAX_FRAMES); h.rec_f = 0; h.rec_late = 0; }
            else if h.win_f >= FAIL_WINDOW { h.win_f = 0; h.win_late = 0; }
        } else {
            h.rec_f += 1; if late { h.rec_late += 1; }
            if h.rec_f >= h.need {
                if h.rec_late * 100 <= RESUME_LATE_PCT * h.rec_f { h.paused = false; h.win_f = 0; h.win_late = 0; h.miss_run = 0; }
                else { h.rec_f = 0; h.rec_late = 0; }
            }
        }
    }
}

fn worker(sh: Arc<Shared>, settings: Settings, gate: Option<f32>, initial_gain: Option<f32>) {
    let r = catch_unwind(AssertUnwindSafe(|| -> bool {
        let Ok(mut eng) = Engine::new(&settings, 48_000) else { return false };
        if let Some(g) = initial_gain { eng.set_initial_device_gain_db(g); }
        eng.set_gate_threshold_dbfs(gate);
        if eng.delay_samples() != ENGINE_DELAY { return false; } // would misalign with Light: not usable
        sh.ready.store(true, Release);
        let (mut inb, mut outb) = ([0f32; FRAME], Vec::<f32>::with_capacity(FRAME * 4));
        let (mut seen, mut next, mut epoch) = (0u32, u64::MAX, 0u32);
        while !sh.stop.load(Acquire) {
            let e = sh.epoch.load(Acquire);
            if e != epoch { epoch = e; next = u64::MAX; } // the audio thread started the hand-off over
            let g = sh.gen.load(Acquire);
            if g != seen {
                seen = g;
                let cmds: Vec<Cmd> = sh.cmds.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
                for c in cmds {
                    match c {
                        Cmd::Settings(s) => { let _ = eng.set_settings(&s); }
                        Cmd::Gate(t) => eng.set_gate_threshold_dbfs(t),
                        Cmd::DeviceChanged(t) => eng.device_changed(t),
                        Cmd::InitialGain(v) => eng.set_initial_device_gain_db(v),
                    }
                }
            }
            if next == u64::MAX {
                let b = sh.base.load(Acquire);
                if b == u64::MAX { thread::park_timeout(Duration::from_millis(5)); continue; }
                next = b;
            }
            let slot = &sh.input[(next as usize) % RING];
            if slot.tag.load(Acquire) != next + 1 { thread::park_timeout(Duration::from_millis(5)); continue; }
            // SAFETY: the tag says the audio thread published this frame and it will not touch the slot before we release it.
            inb.copy_from_slice(unsafe { &*slot.data.get() });
            slot.tag.store(0, Release);
            sh.consumed.store(next + 1, Release);
            outb.clear();
            eng.push_into(&inb, &mut outb);
            if outb.len() != FRAME { return false; }
            let rs = &sh.reply[(next as usize) % RING];
            // SAFETY: frame `next - RING` was played long ago; the audio thread reads only frames within JITTER_FRAMES of its own.
            unsafe { (*rs.data.get()).copy_from_slice(&outb) };
            rs.tag.store(next + 1, Release);
            sh.done_frames.fetch_add(1, Relaxed);
            next += 1;
        }
        true
    }));
    if !matches!(r, Ok(true)) { sh.failed.store(true, Release); }
}

/// The settings the Light engine runs while Strong is requested: the same, with Light as the noise model.
pub fn light_of(s: &Settings) -> Settings { Settings { noise: NoiseProfile::Light, ..*s } }
