import AVFoundation
import Foundation
import LiveKit

/// The FALLBACK share-audio path (no helper connection: server flag off, route missing, helper failed): the broadcast extension's
/// app audio rides the call's own microphone stream, exactly like Android's mixed mode. It is heard whether or not the share is
/// watched and is silent while the microphone is off, which is why viewers on phones start watching such a share on their own
/// (`ShareAutoWatch`, metadata `share_audio_mixed`).
///
/// ORDER (owner 2026-11-24: share sound must never go through voice processing): the sound is NOT mixed into the microphone input any more
/// (`AudioManager.mixer.capture(appAudio:)` mixes BEFORE libwebrtc's audio processing and before our capture post-processor, so the engine's noise
/// suppression / AGC / gate and the mic volume all acted on it). The extension's `.audioApp` packets arrive through `ShareAudioTap`,
/// `ShareAudioPCM.Converter` turns any ReplayKit layout into 48 kHz mono Int16, and that is pushed into a `ShareMixer` (Rust, lock-free), which the
/// capture post-processing hook adds to the outgoing frame as its LAST step (`CaptureStageOrder`, `VoiceProcessor`). Nothing here changes the audio session.
final class ShareAudioMixedFeed: @unchecked Sendable {
    private let lock = NSLock()
    private var converter = ShareAudioPCM.Converter()
    private let mixer: ShareMixer?
    private(set) var packets = 0
    private(set) var unreadable = 0
    /// 48 kHz samples handed to the share mixer so far.
    private(set) var frames = 0

    /// Registers itself as THE share mixer for the capture hook; gone again when this feed is released (the tap handler dies with `detach`).
    init() {
        mixer = ShareMixer(primeMs: 60)
        if let mixer { ShareMixing.shared.attach(mixer) } else { NSLog("[share-audio] mixed fallback: native share mixer unavailable, no share sound") }
    }
    deinit {
        if let mixer {
            ShareMixing.shared.detach(mixer)
            let s = mixer.stats()
            NSLog("[share-audio] share mixer stopped: pushed=\(s[0]) dropped=\(s[1]) mixed=\(s[2]) underruns=\(s[3]) stale=\(s[4]) clipped=\(s[5])")
        }
    }

    /// One extension packet -> the share mixer. Called on LiveKit's receive task.
    func ingest(_ p: ShareAudioPacket) { ingest(format: p.format, frames: p.frames, data: p.data) }

    func ingest(format: AudioStreamBasicDescription, frames n: Int, data: Data) {
        lock.lock()
        let samples = converter.convert(format: format, frames: n, data: data)
        packets += 1
        if samples.isEmpty { unreadable += 1 } else { frames += samples.count }
        lock.unlock()
        guard !samples.isEmpty else { return }
        mixer?.push(samples)
    }
}
