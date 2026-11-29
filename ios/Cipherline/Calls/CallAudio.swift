import AVFoundation
import AVKit
import LiveKit
import SwiftUI
import UIKit

/// Call audio: the `voice.*` settings applied to the call room, the audio-route sheet, push to
/// talk, per-person volume and the proximity sensor. Mirrors Android `calls/CallAudio.kt`.
/// Written without a Mac build: compile it before trusting it.
///
/// Audio engine v2 (`voice.audio_engine` = v2, the default): the shared Rust engine (`AudioEngine.swift`; the desktop's own crate: Off / Light / Strong =
/// FastEnhancer on a worker thread with Light as the per-frame fallback, half-lift auto gain, manual noise gate) does noise
/// suppression + levelling inside [VoiceProcessor] (a capture post-processing delegate); platform noise suppression and AGC
/// are switched off where iOS allows it, echo cancellation stays platform (see `captureProcessing`).
/// `legacy`: the previous behaviour. NS is iOS's voice-processing unit (Off bypasses it; Light / Strong are the same), AEC and AGC
/// are that unit's, there is no Mic EQ and no "normalize incoming volume" DSP; input volume and the voice gate run in [VoiceProcessor].
///
/// `legacy` / what cannot match desktop's engine there: noise suppression is iOS's voice-processing unit (Off
/// bypasses it; Light / Strong are the same), echo cancellation and AGC are that unit's, there is
/// no Mic EQ. Input volume and the voice gate run in [VoiceProcessor] (a capture post-processing delegate), as on Android.
///
/// Incoming loudness: "Normalize voice volume" (`voice.normalize_incoming_volume`, default on) is real. Each remote MICROPHONE track
/// is measured by a [RemoteVoiceMeter] (an `AudioRenderer`) and a slow per-person gain (`ReceiveLeveler`, 1x..4x-ish, Android's
/// controller with a higher ceiling) is multiplied into Output volume x per-person volume in [applyVolumes] (LiveKit allows a track
/// volume up to 10). Screen-share audio is never leveled. Whether the call is loud enough is decided by the route too
/// (`AudioRoutePolicy`: every call starts on the loudspeaker in the loud `.videoChat` mode) — that part needs a real iPhone to judge.
@MainActor
enum CallAudio {
    static func setting(_ k: String) -> String? { Core.shared.engine.setting(key: k) }
    static func on(_ k: String, _ d: Bool) -> Bool { setting(k).map { $0 == "true" } ?? d }
    static func num(_ k: String, _ d: Float) -> Float { setting(k).flatMap(Float.init) ?? d }
    static func str(_ k: String, _ d: String) -> String { setting(k) ?? d }

    static var pttEnabled: Bool { on("voice.push_to_talk", false) }
    static func userVolume(_ id: String) -> Float { num("voice.user_volume.\(id)", 100) }
    static func setUserVolume(_ id: String, _ pct: Float) { try? Core.shared.engine.setSetting(key: "voice.user_volume.\(id)", value: pct == 100 ? nil : String(pct)) }
    static func userMuted(_ id: String) -> Bool { on("voice.user_muted.\(id)", false) }
    static func setUserMuted(_ id: String, _ m: Bool) { try? Core.shared.engine.setSetting(key: "voice.user_muted.\(id)", value: m ? "true" : nil) }

    /// A moderator deafened us: other people's MICROPHONES are silent, share audio keeps playing (desktop localServerDeafen).
    nonisolated(unsafe) static var serverDeaf = false
    /// Screen-share audio is its own stream per person (desktop "Screen Audio" + "Mute Stream"): volume 0..200 % and a mute, this phone only.
    static func shareVolume(_ id: String) -> Float { num("voice.share_volume.\(id)", 100) }
    static func setShareVolume(_ id: String, _ pct: Float) { try? Core.shared.engine.setSetting(key: "voice.share_volume.\(id)", value: pct == 100 ? nil : String(pct)) }
    static func shareMuted(_ id: String) -> Bool { on("voice.share_muted.\(id)", false) }
    static func setShareMuted(_ id: String, _ m: Bool) { try? Core.shared.engine.setSetting(key: "voice.share_muted.\(id)", value: m ? "true" : nil) }
    /// In-call quick sliders (desktop ControlBar mic / speaker menus): the same settings Voice & Video edits.
    static func micVolume() -> Float { num("voice.mic_volume", 100) }
    static func setMicVolume(_ pct: Float) { try? Core.shared.engine.setSetting(key: "voice.mic_volume", value: String(pct)) }
    static func speakerVolume() -> Float { num("voice.speaker_volume", 100) }
    static func setSpeakerVolume(_ pct: Float) { try? Core.shared.engine.setSetting(key: "voice.speaker_volume", value: String(pct)) }

    /// Applied at connect: voice processing (NS / AEC / AGC) and the capture post-processor.
    /// Apple voice processing (VPIO) is wanted: the person did not turn noise suppression off with echo cancellation off. Read from the
    /// SETTINGS, not from the SDK's state (which the runtime may rewrite and the simulator reports as bypassed): the audio route's
    /// session mode (`AudioRoutePolicy`) depends on it.
    static var voiceProcessingWanted: Bool { !(str("voice.noise_suppression_mode", "light") == "off" && !on("voice.echo_cancellation", false)) }

    static func configure() {
        AudioEngineV2.shared.start() // latches v2 / legacy for this call; v2 needs the native engine
        if AudioEngineV2.shared.isActive {
            // v2: processing is driven by `captureProcessing` (AudioCaptureOptions / setAudioProcessingOptions). Apple's AGC is the one
            // voice-processing component that can be switched off on its own, so it is: the engine levels.
            AudioManager.shared.isVoiceProcessingAGCEnabled = false
        } else {
            let ns = str("voice.noise_suppression_mode", "light")
            AudioManager.shared.isVoiceProcessingBypassed = ns == "off" && !on("voice.echo_cancellation", false)
            AudioManager.shared.isVoiceProcessingAGCEnabled = on("voice.volume_normalization", true)
        }
        AudioManager.shared.capturePostProcessingDelegate = VoiceProcessor.shared
    }

    /// Call end.
    static func teardown() { AudioEngineV2.shared.stop() }

    /// Capture processing for the microphone track. Under v2 echo cancellation is the only platform component kept (setting or loudspeaker,
    /// as on Android); NS and AGC are requested OFF. Apple's voice-processing unit couples echo cancellation and noise suppression
    /// (LiveKit `PlatformVoiceProcessingTopology.echoCancellationAndNoiseSuppressionCoupled`), so with AEC on the PLATFORM path Apple's NS
    /// cannot be turned off and still runs under the engine; with AEC off (the default, earpiece/headset) there is no voice-processing
    /// unit at all and the engine alone processes the raw mic. `dev.ios_aec_mode` = `software` selects WebRTC's software AEC instead
    /// (no Apple NS at all, weaker echo cancellation): an A/B switch for the first real-device test, not a shipped option.
    static func captureProcessing(speaker: Bool) -> AudioProcessingOptions {
        let aec = on("voice.echo_cancellation", false) || speaker
        let mode: EchoCancellationMode = str("dev.ios_aec_mode", "platform") == "software" ? .software : .automatic
        return AudioProcessingOptions(echoCancellation: aec, autoGainControl: false, noiseSuppression: false, highpassFilter: false, echoCancellationMode: mode)
    }

    /// Mic track options (the room's `defaultAudioCaptureOptions`, read when the Room is created, i.e. BEFORE `configure()` latches the mode,
    /// so it asks the setting, not the running engine). legacy = the SDK defaults, exactly as before v2.
    static func micCaptureOptions(speaker: Bool) -> AudioCaptureOptions {
        guard AudioEngineV2.enabled() else { return AudioCaptureOptions() }
        let o = captureProcessing(speaker: speaker)
        return AudioCaptureOptions(echoCancellation: o.echoCancellation, autoGainControl: o.autoGainControl, noiseSuppression: o.noiseSuppression,
                                   highpassFilter: o.highpassFilter, typingNoiseDetection: false, echoCancellationMode: o.echoCancellationMode)
    }

    /// Re-apply when the route crosses the loudspeaker boundary (v2: AEC is forced on at the loudspeaker).
    static func reapplyProcessing(_ room: Room, speaker: Bool) {
        guard AudioEngineV2.enabled(),
              let track = room.localParticipant.audioTracks.first(where: { $0.source == .microphone })?.track as? LocalAudioTrack else { return }
        _ = try? track.setAudioProcessingOptions(captureProcessing(speaker: speaker))
    }

    /// One meter per remote voice track (key = track sid). Touched on the main actor only.
    private static var meters: [String: (track: RemoteAudioTrack, meter: RemoteVoiceMeter)] = [:]
    static var normalizeIncoming: Bool { on("voice.normalize_incoming_volume", true) }
    /// Call over: drop every meter (they hold the tracks' renderers).
    static func resetNormalizer() { for (_, m) in meters { m.track.remove(audioRenderer: m.meter) }; meters = [:] }

    /// Attach a meter to each live remote MICROPHONE track, drop the ones whose track is gone.
    private static func syncMeters(_ room: Room) {
        var live = Set<String>()
        for p in room.remoteParticipants.values {
            if ShareAudioHelper.isHelper(p.identity?.stringValue) { continue }
            for pub in p.audioTracks where pub.source != .screenShareAudio {
                guard let t = pub.track as? RemoteAudioTrack else { continue }
                let sid = pub.sid.stringValue
                live.insert(sid)
                if let cur = meters[sid], cur.track === t { continue }
                if let cur = meters[sid] { cur.track.remove(audioRenderer: cur.meter) }
                let m = RemoteVoiceMeter(identity: p.identity?.stringValue ?? "") { Task { @MainActor in CallManager.shared.activeRoom?.reapplyVolumes() } }
                t.add(audioRenderer: m)
                meters[sid] = (t, m)
            }
        }
        for sid in Array(meters.keys) where !live.contains(sid) { if let m = meters.removeValue(forKey: sid) { m.track.remove(audioRenderer: m.meter); SpeakingFast.drop(m.meter.identity) } }
    }

    /// Output = Output volume (0..200 %) x per-person volume x the receive leveler (microphones only); deafened = 0.
    static func applyVolumes(_ room: Room, deaf: Bool) {
        let master = num("voice.speaker_volume", 100) / 100
        let normalize = normalizeIncoming
        syncMeters(room)
        for p in room.remoteParticipants.values {
            // share-audio: a helper's share audio plays under its SHARER (Screen Audio volume / Mute Stream / deafen); see ShareAudioHelper.
            let id = p.identity?.stringValue ?? ""
            for pub in p.audioTracks {
                let vol = ShareAudioHelper.playbackVolume(
                    identity: id, isShareAudio: pub.source == .screenShareAudio, deaf: deaf, serverDeaf: serverDeaf, master: Double(master),
                    voiceVolume: { Double(userVolume($0)) }, voiceMuted: { userMuted($0) },
                    shareVolume: { Double(shareVolume($0)) }, shareMuted: { shareMuted($0) })
                let isVoice = pub.source != .screenShareAudio && !ShareAudioHelper.isHelper(id)
                let factor = isVoice ? (meters[pub.sid.stringValue]?.meter.factor ?? 1) : 1
                (pub.track as? RemoteAudioTrack)?.volume = isVoice ? ReceiveLeveler.trackVolume(base: vol, normalize: normalize, factor: factor) : vol
            }
        }
    }
}

/// Measures one remote voice track's decoded PCM (~100 ms windows) and keeps its `ReceiveLeveler`; asks for a volume re-apply when the gain moved.
final class RemoteVoiceMeter: NSObject, AudioRenderer, @unchecked Sendable {
    private let lock = NSLock()
    private var leveler = ReceiveLeveler()
    private var sumSq = 0.0, count = 0, winSec = 0.0
    private var applied = 1.0
    private var lastAsk = Date.distantPast
    private let onChange: @Sendable () -> Void
    let identity: String
    private let speakingSrc: SpeakingFast.Source
    init(identity: String, onChange: @escaping @Sendable () -> Void) { self.identity = identity; self.onChange = onChange; self.speakingSrc = SpeakingFast.source(identity) }
    var factor: Double { lock.lock(); defer { lock.unlock() }; return leveler.factor }

    func render(pcmBuffer: AVAudioPCMBuffer) {
        let n = Int(pcmBuffer.frameLength), ch = Int(pcmBuffer.format.channelCount), rate = pcmBuffer.format.sampleRate
        guard n > 0, ch > 0, rate > 0 else { return }
        var s = 0.0
        if let f = pcmBuffer.floatChannelData { for c in 0..<ch { let p = f[c]; for i in 0..<n { let v = Double(p[i]); s += v * v } } }
        else if let i16 = pcmBuffer.int16ChannelData { for c in 0..<ch { let p = i16[c]; for i in 0..<n { let v = Double(p[i]) / 32768; s += v * v } } }
        else { return }
        // speaking-fast: the same pass over the decoded PCM drives the instant speaking ring.
        if speakingSrc.feed(energy: s, samples: n * ch, durMs: 1000 * Double(n) / rate) { SpeakingFast.listener?() }
        lock.lock()
        sumSq += s; count += n * ch; winSec += Double(n) / rate
        var ask = false
        if winSec >= 0.1 {
            let rms = count > 0 ? (sumSq / Double(count)).squareRoot() : 0
            leveler.push(levelDb: rms <= 1e-9 ? -90 : 20 * log10(rms), dt: winSec)
            sumSq = 0; count = 0; winSec = 0
            let f = leveler.factor
            // Re-apply only when the factor moved by >= 1 % and at most ~5x a second.
            if abs(f - applied) > 0.01 * applied, Date().timeIntervalSince(lastAsk) > 0.2 { applied = f; lastAsk = Date(); ask = true }
        }
        lock.unlock()
        if ask { onChange() }
    }
}

/// Capture post-processing hook (`AudioCustomProcessingDelegate`, called every 10 ms on the audio thread).
/// v2: the Rust engine processes the buffer in place. legacy: input volume and the voice gate (-45 dBFS auto, ~300 ms hold, like desktop).
///
/// Buffer format (from the LiveKit / webrtc-sdk source, docs/handoff/call-audio.md): `LKAudioBuffer.rawBuffer(forChannel:)` is
/// `webrtc::AudioBuffer::channels()[ch]` = **FloatS16, float32 in the int16 range (+-32768 full scale), NOT +-1.0**; `frames` is the
/// full-band 10 ms frame count at the APM processing rate (480 at 48 kHz) and `audioProcessingInitialize` reports that rate. Apple's
/// voice-processing unit often delivers 16 or 24 kHz (always on Bluetooth HFP): those frames are resampled to 48 kHz and back inside the engine
/// once `AudioEngineV2.prepareRate` built the resamplers (a rate the engine cannot take bypasses it, counted and logged once).
final class VoiceProcessor: NSObject, AudioCustomProcessingDelegate, @unchecked Sendable {
    static let shared = VoiceProcessor()
    private var open = true
    private var hold = 0
    private var rate = 0
    private var bypassLogged = 0
    private var logged = 0
    func audioProcessingInitialize(sampleRate sampleRateHz: Int, channels: Int) {
        rate = sampleRateHz
        NSLog("VoiceProcessor init rate=\(sampleRateHz) channels=\(channels)")
        AudioEngineV2.shared.prepareRate(sampleRateHz)
        // The REAL capture rate, so Settings can say whether a 12 kHz EQ band means anything on this phone.
        try? Core.shared.engine.setSetting(key: "dev.capture_rate", value: String(sampleRateHz))
    }
    func audioProcessingRelease() {}
    func audioProcessingProcess(audioBuffer: LKAudioBuffer) {
        CaptureStageOrder.run(voice: {
            if AudioEngineV2.shared.isActive { if let e = AudioEngineV2.shared.current { processV2(e, audioBuffer) } } // v2 but still warming up: untouched
            else { processLegacy(audioBuffer) }
        }, share: {
            // LAST stage: the screen-share sound of the mixed fallback is ADDED after the engine / gate / gain, so it never meets noise suppression,
            // AGC, the gate or the mic volume (ShareMixing.swift, core/cl-audio-ffi/src/share_mix.rs). No share = a nil check.
            let frames = audioBuffer.frames
            guard frames > 0, audioBuffer.channels >= 1, ShareMixing.shared.isActive else { return }
            let ch0 = audioBuffer.rawBuffer(forChannel: 0)
            ShareMixing.shared.mix(ch0, frames: frames)
            if audioBuffer.channels > 1 { for c in 1..<audioBuffer.channels { audioBuffer.rawBuffer(forChannel: c).update(from: ch0, count: frames) } }
        })
    }

    private func processV2(_ e: AudioEngine, _ audioBuffer: LKAudioBuffer) {
        let frames = audioBuffer.frames
        if logged < 3 { logged += 1; NSLog("VoiceProcessor v2 buf frames=\(frames) bands=\(audioBuffer.bands) channels=\(audioBuffer.channels) rate=\(rate)") }
        // 48 kHz / 10 ms (480 floats) as is; 16 / 24 / 32 kHz hooks (frames = rate / 100) are resampled to 48 kHz and back inside the engine once
        // their rate was prepared (audioProcessingInitialize -> AudioEngineV2.prepareRate); until then, and for any other size, the frame passes through
        // untouched, counted and logged.
        guard frames > 0, audioBuffer.channels >= 1, frames * 100 == rate || frames == 480 else {
            e.noteBypass(rate: true)
            bypassLogged += 1
            if bypassLogged == 1 || bypassLogged % 3000 == 0 { NSLog("VoiceProcessor: v2 engine bypassed, hook gives frames=\(frames) (rate \(rate)); count \(bypassLogged)") }
            return
        }
        let ch0 = audioBuffer.rawBuffer(forChannel: 0)
        let st = e.process(ch0, count: frames)
        if st != 0 {
            e.noteBypass(rate: frames != 480)
            bypassLogged += 1
            if bypassLogged == 1 || bypassLogged % 3000 == 0 { NSLog("VoiceProcessor: v2 engine did not process frames=\(frames) (rate \(rate)) status=\(st); count \(bypassLogged)") }
            return
        }
        // speaking-fast: our own ring, from the post-engine mic level (10 ms hook frames)
        if SpeakingFast.source(SpeakingFast.local).feed(db: max(e.levelDb, -90), durMs: 10) { SpeakingFast.listener?() }
        // a stereo hook (not seen on iPhone) gets the processed mono copied across
        if audioBuffer.channels > 1 { for c in 1..<audioBuffer.channels { audioBuffer.rawBuffer(forChannel: c).update(from: ch0, count: frames) } }
    }

    private func processLegacy(_ audioBuffer: LKAudioBuffer) {
        let gain = (Self.num("voice.mic_volume", 100) / 100)
        let gateOn = Self.bool("voice.voice_gate", true)
        let thresh: Float = Self.bool("voice.voice_gate_auto", true) ? -45 : Self.num("voice.voice_gate_threshold", -45)
        let frames = audioBuffer.frames
        guard frames > 0 else { return }
        var sum: Float = 0
        let ch0 = audioBuffer.rawBuffer(forChannel: 0)
        for i in 0..<frames { sum += ch0[i] * ch0[i] }
        // FloatS16: normalise to dBFS (the first version assumed +-1.0, which read every mic 90 dB too loud, so the gate never closed).
        let rms = (sum / Float(frames)).squareRoot() / 32768
        let db = rms <= 0 ? -90 : 20 * log10(rms)
        var pass = true
        if gateOn {
            if db >= thresh { open = true; hold = 30 } else if hold > 0 { hold -= 1 } else { open = false }
            pass = open
        }
        if SpeakingFast.source(SpeakingFast.local).feed(db: pass && gain > 0 ? db + 20 * log10(gain) : -90, durMs: 10) { SpeakingFast.listener?() }
        for c in 0..<audioBuffer.channels {
            let p = audioBuffer.rawBuffer(forChannel: c)
            for i in 0..<frames { p[i] = pass ? max(-32768, min(32767, p[i] * gain)) : 0 }
        }
    }
    private static func raw(_ k: String) -> String? { Core.shared.engine.setting(key: k) }
    private static func num(_ k: String, _ d: Float) -> Float { raw(k).flatMap(Float.init) ?? d }
    private static func bool(_ k: String, _ d: Bool) -> Bool { raw(k).map { $0 == "true" } ?? d }
}

/// Hold-to-talk replacement for the mic button (Settings > Voice & Video > Push to talk).
struct PushToTalkButton: View {
    @ObservedObject private var calls = CallManager.shared
    let micOn: Bool
    @State private var held = false
    var body: some View {
        ZStack {
            Circle().fill(micOn ? ClDark.Colors.lume : ClDark.Colors.surface).frame(width: 56, height: 56)
            ClIconView(icon: micOn ? ClIcon.mic : ClIcon.micOff, size: 24, color: micOn ? ClDark.Colors.abyss : ClDark.Colors.faint)
        }
        .gesture(DragGesture(minimumDistance: 0)
            .onChanged { _ in if !held { held = true; calls.setMic(true, cue: false) } }
            .onEnded { _ in held = false; calls.setMic(false, cue: false) })
        .accessibilityLabel("Push to talk. Hold to transmit")
        .accessibilityAddTraits(.isButton)
    }
}

/// The system route picker (Bluetooth / AirPlay / headphones) inside our sheet.
private struct SystemRoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let v = AVRoutePickerView()
        v.tintColor = UIColor(ClDark.Colors.lume)
        v.activeTintColor = UIColor(ClDark.Colors.lume)
        return v
    }
    func updateUIView(_ uiView: AVRoutePickerView, context: Context) {}
}

/// Speaker button: tap opens the audio-output sheet.
struct AudioRouteButton: View {
    @ObservedObject var call: CallRoom
    @State private var open = false
    var body: some View {
        ClIconButton(icon: call.speaker ? ClIcon.speaker : ClIcon.speakerOff, label: "Audio output", variant: .filled, active: call.speaker) { open = true }
            .sheet(isPresented: $open) { ClPopupHost { AudioRouteSheet(call: call).presentationDetents([.height(300)]) }.clIslandPresentation() }
    }
}

struct AudioRouteSheet: View {
    @ObservedObject var call: CallRoom
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ClText("Audio output", Cl.Roles.title)
            ClText("Where call audio plays.", Cl.Roles.caption, tone: .tertiary)
            // The ticks follow where the sound REALLY goes (a headset / AirPods route ticks neither built-in row).
            routeRow("Speaker", sub: "Loud, hands-free", icon: ClIcon.speaker, on: call.actualRoute == "speaker") { call.setSpeaker(true); dismiss() }
            routeRow("iPhone", sub: "Private; the screen turns off at your ear", icon: ClIcon.speakerOff, on: call.actualRoute == "earpiece") { call.setSpeaker(false); dismiss() }
            HStack {
                ClText("Bluetooth, AirPlay and headphones", Cl.Roles.body)
                Spacer()
                SystemRoutePicker().frame(width: 44, height: 44)
            }
            .frame(minHeight: 48)
            Spacer(minLength: 0)
        }
        .padding(20)
        .background(ClDark.Colors.deep.ignoresSafeArea())
    }
    private func routeRow(_ title: String, sub: String, icon: ClIcon, on: Bool, _ tap: @escaping () -> Void) -> some View {
        Button(action: tap) {
            HStack(spacing: 12) {
                ClIconView(icon: icon, size: 20, color: on ? ClDark.Colors.lume : ClDark.Colors.faint)
                VStack(alignment: .leading) { ClText(title, Cl.Roles.bodyStrong); ClText(sub, Cl.Roles.caption, tone: .tertiary) }
                Spacer()
                if on { ClIconView(icon: ClIcon.check, size: 18, color: ClDark.Colors.lume) }
            }
            .frame(minHeight: 56).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title + (on ? ", selected" : ""))
    }
}

/// Per-person volume (long-press a tile).
struct ParticipantVolumeSheet: View {
    let id: String
    let name: String
    @State private var vol: Float
    @State private var muted: Bool
    let onChange: () -> Void
    init(id: String, name: String, onChange: @escaping () -> Void) {
        self.id = id; self.name = name; self.onChange = onChange
        _vol = State(initialValue: CallAudio.userVolume(id)); _muted = State(initialValue: CallAudio.userMuted(id))
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ClText(name, Cl.Roles.title, lines: 1)
            ClText("Only changes what you hear. Remembered on this phone.", Cl.Roles.caption, tone: .tertiary)
            ClText("Volume", Cl.Roles.bodyStrong)
            HStack {
                ClSlider(value: Double(vol), onChange: { vol = Float($0); CallAudio.setUserVolume(id, vol); onChange() }, min: 0, max: 200, step: 5, resetValue: 100, enabled: !muted, label: "\(name) volume")
                ClText("\(Int(vol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 48)
            }
            HStack {
                VStack(alignment: .leading) { ClText("Mute for me", Cl.Roles.bodyStrong); ClText("They still hear you.", Cl.Roles.caption, tone: .tertiary) }
                Spacer()
                ClToggle(isOn: Binding(get: { muted }, set: { muted = $0; CallAudio.setUserMuted(id, $0); onChange() })).environment(\.clRowLabel, "Mute \(name) for me")
            }
            .frame(minHeight: 56)
            Spacer(minLength: 0)
        }
        .padding(20)
        .background(ClDark.Colors.deep.ignoresSafeArea())
    }
}
