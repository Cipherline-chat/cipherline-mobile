import AVFoundation
import Foundation
import cl_ffiFFI // the UniFFI module also carries cl_audio.h (scripts/build-ios.sh adds it to the module map)

/// Swift wrapper around the shared Rust call-audio engine's real-time C ABI (`core/cl-audio-ffi/include/cl_audio.h`).
/// Not UniFFI: the capture hook runs every 10 ms on an audio thread, so it takes a raw pointer and works in place.
/// Written without a Mac build (this box cannot compile iOS): compile it before trusting it.
///
/// Thread rules: `process` only from the audio thread (LiveKit's capture post-processing delegate); everything else
/// from the control queue of `AudioEngineV2`.
final class AudioEngine: @unchecked Sendable {
    private let ctx: OpaquePointer

    /// Allocates and warms the models up: not on the audio thread. nil when the engine cannot be built.
    init?(sampleRate: UInt32 = 48_000) {
        guard let c = cla_new(sampleRate) else { return nil }
        ctx = c
    }
    deinit { cla_free(ctx) }

    /// In place; `count` a non-zero multiple of 480. FloatS16 samples (+-32768), the format of LiveKit's LKAudioBuffer.
    /// Returns 0 when processed, else a bypass code (audio untouched).
    @discardableResult
    func process(_ p: UnsafeMutablePointer<Float>, count: Int) -> Int32 { cla_process_48k_s16(ctx, p, UInt32(count)) }
    func noteBypass(rate: Bool) { cla_note_bypass(ctx, rate ? 2 : 0) }
    /// noise 0 off / 1 light / 2 strong (FastEnhancer B+S on a worker thread, Light as the frame-by-frame fallback: core/cl-audio-ffi/src/strong.rs).
    /// A few ms (chain rebuild; the learned gain is kept).
    func setSettings(noise: UInt32, autoGain: Bool, manualGainDb: Float, original: Bool = false) -> Bool {
        cla_set_settings(ctx, noise, autoGain ? 1 : 0, manualGainDb, original ? 1 : 0, 1) == 1
    }
    /// The hook runs at `rate` Hz instead of 48 kHz (Apple's voice-processing unit often delivers 16 or 24 kHz, always on Bluetooth HFP): build the resamplers
    /// so those frames are resampled to 48 kHz, processed and resampled back in place. Allocates: control queue, before the first frame of that rate.
    @discardableResult func prepareRate(_ rate: Int) -> Bool { cla_prepare_rate(ctx, UInt32(rate)) == 1 }
    /// Manual noise gate (desktop `voiceGateManual` / `voiceGateManualDb`): silence while the raw mic level is under `thresholdDb`; `enabled` false removes it.
    func setGate(enabled: Bool, thresholdDb: Float) { cla_set_gate(ctx, enabled ? 1 : 0, thresholdDb) }
    /// False while the gate holds the output silent (true when off). Lock-free.
    var gateOpen: Bool { cla_gate_open(ctx) != 0 }
    func deviceChanged(gainDb: Float?) { cla_device_changed(ctx, gainDb != nil ? 1 : 0, gainDb ?? 0) }
    func setInitialGain(_ db: Float) { cla_set_initial_device_gain_db(ctx, db) }
    var deviceGainDb: Float { cla_device_gain_db(ctx) }
    /// Output level of the latest 10 ms block in dBFS (-120 = silence). Lock-free.
    var levelDb: Float { cla_level_db(ctx) }

    struct Stats {
        var frames: UInt32, processed: UInt32, bypassArgs: UInt32, bypassRate: UInt32, bypassBusy: UInt32, bypassFailed: UInt32, panics: UInt32
        var inputLevelDb: Float, deviceGainDb: Float, outLevelDb: Float, delaySamples: UInt32, mutedAtDevice: Bool
        /// 0 off, 1 warming, 2 on, 3 paused (Light plays), 4 failed
        var strongState: UInt32 = 0, strongNative: UInt32 = 0, strongLight: UInt32 = 0, strongLate: UInt32 = 0, strongPauses: UInt32 = 0
        var gateOpen = true, gateOn = false, totalDelaySamples: UInt32 = 0
    }
    func stats() -> Stats {
        var w = [UInt32](repeating: 0, count: Int(CLA_STATS_WORDS))
        cla_stats(ctx, &w)
        func f(_ i: Int) -> Float { Float(bitPattern: w[i]) }
        return Stats(frames: w[0], processed: w[12], bypassArgs: w[13], bypassRate: w[14], bypassBusy: w[15], bypassFailed: w[16], panics: w[17],
                     inputLevelDb: f(8), deviceGainDb: f(9), outLevelDb: f(19), delaySamples: w[11], mutedAtDevice: w[6] != 0,
                     strongState: w[20], strongNative: w[21], strongLight: w[22], strongLate: w[23], strongPauses: w[24],
                     gateOpen: w[25] != 0, gateOn: w[26] != 0, totalDelaySamples: w[27])
    }
    static func gainDb(fromPercent pct: Float) -> Float { AudioEngineParams.gainDb(fromPercent: pct) }
}

/// Call audio engine v2 on iOS (`voice.audio_engine` = `v2` | `legacy`, default `v2`). Mirrors Android `AudioEngineV2.kt`.
/// Owns the one native context, maps the `voice.*` rows onto it, remembers the learned gain per input route and keeps
/// settings off the audio thread (a control queue applies them once a second).
final class AudioEngineV2: @unchecked Sendable {
    static let shared = AudioEngineV2()
    static let key = "voice.audio_engine"
    private static let gainPrefix = "dev.audio_gain."

    typealias Params = AudioEngineParams.Params
    static let gateMinDb = AudioEngineParams.gateMinDb, gateMaxDb = AudioEngineParams.gateMaxDb, gateDefaultDb = AudioEngineParams.gateDefaultDb
    static func mapParams(noiseMode: String, volumeNormalization: Bool, micVolumePct: Float, gateOn: Bool = false, gateDb: Float = AudioEngineParams.gateDefaultDb) -> Params {
        AudioEngineParams.map(noiseMode: noiseMode, volumeNormalization: volumeNormalization, micVolumePct: micVolumePct, gateOn: gateOn, gateDb: gateDb)
    }
    static var lightLatencyMs: Int { AudioEngineParams.lightLatencyMs }

    /// `v2` unless the row says `legacy`. Latched for the length of a call so the mode cannot flip under a running call.
    static func enabled() -> Bool {
        if let l = shared.latched { return l }
        return Core.shared.engine.setting(key: key) != "legacy"
    }

    private let lock = NSLock()
    private var latched: Bool?
    private var _engine: AudioEngine?
    private var _active = false
    private var route: String?
    private var applied: Params?
    private var timer: DispatchSourceTimer?
    private var routeObserver: NSObjectProtocol?
    private var lastPersist = Date.distantPast
    private var lastLog = Date.distantPast
    private let queue = DispatchQueue(label: "chat.cipherline.audio-ctl", qos: .utility)

    /// The native engine for the audio thread, or nil while it is still being created / in legacy mode. Never creates one.
    var current: AudioEngine? { lock.lock(); defer { lock.unlock() }; return _active ? _engine : nil }
    /// v2 is in force for this call (the engine may still be warming up: the hook then passes audio through untouched, it must not run the legacy gate).
    var isActive: Bool { lock.lock(); defer { lock.unlock() }; return _active }

    /// Call start. Marks v2 active at once; the native engine is created once per process on the control queue (a few ms of model warm-up
    /// must not land on the main thread), then settings and the route are applied there.
    func start() {
        lock.lock()
        latched = nil
        let want = Self.enabled()
        latched = want
        _active = false
        guard want else { lock.unlock(); NSLog("AudioEngineV2: legacy (voice.audio_engine)"); return }
        route = nil; applied = nil
        _active = true
        lock.unlock()
        queue.async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            if self._engine == nil { self._engine = AudioEngine(sampleRate: 48_000) }
            let ok = self._engine != nil
            if !ok { self._active = false; self.latched = nil }
            self.lock.unlock()
            if !ok { NSLog("AudioEngineV2: native engine could not be created, legacy path"); return }
            self.apply(force: true); self.updateRoute()
            if self.hookRate != 0 && self.hookRate != 48_000, let e = self.current { NSLog("AudioEngineV2: hook rate \(self.hookRate) Hz: resamplers \(e.prepareRate(self.hookRate) ? "ready" : "not available")"); self.preparedRate = self.hookRate }
        }
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 1, repeating: 1)
        t.setEventHandler { [weak self] in self?.tick() }
        t.resume()
        timer?.cancel(); timer = t
        if let o = routeObserver { NotificationCenter.default.removeObserver(o) }
        routeObserver = NotificationCenter.default.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: nil) { [weak self] _ in
            self?.queue.async { self?.updateRoute() }
        }
    }

    /// The hook's real rate (audioProcessingInitialize): 48 kHz needs nothing; 16 / 24 / 32 kHz get resamplers, built on the control queue.
    func prepareRate(_ rate: Int) {
        hookRate = rate
        guard rate != 48_000 else { return }
        queue.async { [weak self] in
            guard let self else { return }
            self.lock.lock(); let e = self._engine; self.lock.unlock()
            // the engine is created on this same queue by start(); if it is not there yet, the next initialize / the rate retry below catches it
            if let e { NSLog("AudioEngineV2: hook rate \(rate) Hz: resamplers \(e.prepareRate(rate) ? "ready" : "not available")"); self.preparedRate = rate }
            else { self.preparedRate = 0 }
        }
    }
    private(set) var preparedRate = 0
    private var hookRate = 0 // the hook's real rate, kept so a late engine still gets its resamplers

    /// Call end: store the learned gain for the current route; the native context stays for the next call.
    func stop() {
        timer?.cancel(); timer = nil
        if let o = routeObserver { NotificationCenter.default.removeObserver(o); routeObserver = nil }
        queue.sync { self.persistGain() }
        lock.lock(); _active = false; latched = nil; route = nil; lock.unlock()
    }

    /// Stable id of the capture route the learned gain belongs to: `builtin`, `wired`, `usb`, `bt:<name>`, `car`.
    static func routeKey() -> String {
        guard let port = AVAudioSession.sharedInstance().currentRoute.inputs.first else { return "builtin" }
        switch port.portType {
        case .headsetMic: return "wired"
        case .usbAudio: return "usb"
        case .bluetoothHFP, .bluetoothLE:
            let n = port.portName.lowercased().map { $0.isLetter || $0.isNumber ? $0 : "-" }
            return "bt:" + String(String(n).prefix(40)).trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        case .carAudio: return "car"
        default: return "builtin"
        }
    }

    private func apply(force: Bool = false) {
        guard let e = current else { return }
        let p = Self.mapParams(noiseMode: Core.shared.engine.setting(key: "voice.noise_suppression_mode") ?? "light",
                               volumeNormalization: (Core.shared.engine.setting(key: "voice.volume_normalization").map { $0 == "true" }) ?? true,
                               micVolumePct: Core.shared.engine.setting(key: "voice.mic_volume").flatMap(Float.init) ?? 100,
                               gateOn: (Core.shared.engine.setting(key: "voice.voice_gate_manual").map { $0 == "true" }) ?? false,
                               gateDb: Core.shared.engine.setting(key: "voice.voice_gate_manual_db").flatMap(Float.init) ?? Self.gateDefaultDb)
        if !force && p == applied { return }
        let before = applied
        if e.setSettings(noise: p.noise, autoGain: p.autoGain, manualGainDb: p.manualGainDb, original: p.original) { applied = p; NSLog("AudioEngineV2: settings applied \(p)") }
        if applied == p && (force || before?.gateOn != p.gateOn || before?.gateDb != p.gateDb) { e.setGate(enabled: p.gateOn, thresholdDb: p.gateDb) }
    }

    private func tick() {
        guard let e = current else { return }
        apply()
        if Date().timeIntervalSince(lastPersist) > 30 { lastPersist = Date(); persistGain() }
        if Date().timeIntervalSince(lastLog) > 5 {
            lastLog = Date()
            let s = e.stats()
            NSLog("AudioEngineV2: frames=\(s.frames) processed=\(s.processed) bypass(args=\(s.bypassArgs) rate=\(s.bypassRate) busy=\(s.bypassBusy) fail=\(s.bypassFailed)) panics=\(s.panics) strong=\(s.strongState)(native=\(s.strongNative) light=\(s.strongLight) late=\(s.strongLate) pauses=\(s.strongPauses)) gate=\(s.gateOn ? (s.gateOpen ? "open" : "closed") : "off") delay=\(s.totalDelaySamples) gain=\(s.deviceGainDb)dB in=\(s.inputLevelDb)dB out=\(s.outLevelDb)dB muted=\(s.mutedAtDevice) route=\(route ?? "?")")
        }
    }

    /// The audio route changed. A different capture device relearns; speaker <-> earpiece (same mic path) does not.
    private func updateRoute() {
        guard let e = current else { return }
        let key = Self.routeKey()
        if key == route { return }
        let old = route
        if old != nil { persistGain() }
        route = key
        let saved = Core.shared.engine.setting(key: Self.gainPrefix + key).flatMap(Float.init)
        if old == nil { if let g = saved { e.setInitialGain(g) } } else { e.deviceChanged(gainDb: saved) }
        NSLog("AudioEngineV2: route \(old ?? "-") -> \(key) restored gain=\(saved.map { String($0) } ?? "none")")
    }

    /// Only once the leveller actually heard speech (an unused mic must not overwrite a good value with 0).
    private func persistGain() {
        guard let e = current, let r = route else { return }
        let s = e.stats()
        guard s.inputLevelDb > -119, s.deviceGainDb.isFinite else { return }
        try? Core.shared.engine.setSetting(key: Self.gainPrefix + r, value: String(format: "%.2f", s.deviceGainDb))
    }
}

