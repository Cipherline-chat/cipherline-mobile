import Foundation

/// The order of the phone's capture post-processing frame, as the one place that decides it (pure: no LiveKit, no Rust, unit-tested in
/// `CipherlineLogicTests/CaptureStageOrderTests.swift`).
///
/// Owner 2026-11-24: the sound of a screen share (music, a game, a video) must never go through voice processing on the sending phone, exactly like
/// desktop, which sends it as its own track. In the MIXED fallback the share sound still rides the microphone stream, so it is ADDED as the very
/// last step of the frame, after everything that treats the frame as a voice: the cl-audio engine (noise suppression, AGC / leveller, manual gate,
/// mic volume), the legacy gate / gain and the EQ. The old wiring mixed it into the microphone input before libwebrtc's processing and before this
/// hook, which is how it got noise-suppressed, levelled and gated.
enum CaptureStageOrder {
    /// `voice` runs first (whatever it does, including doing nothing because the engine is still warming up), `share` runs second, always, once.
    /// The voice stage therefore never sees the share sound.
    static func run(voice: () -> Void, share: () -> Void) {
        voice()
        share()
    }
}
