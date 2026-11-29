import Foundation
import LiveKit
import UIKit

// ios-round-4 — twin of Android calls-3's camera watchdog (CameraHealth.kt + CallRoom.watchFirstFrames).
// The owner's real failure: the camera track stayed PUBLISHED and "on" while the capturer delivered nothing, so the
// peer saw a frozen / black picture and nothing in the app said so. No error callback fires in that case; only the
// absence of frames shows it. So while the camera is on we count the frames the local track actually delivers:
//   no frame for 3 s (5 s grace after a start / flip / coming back to the foreground)
//     → first time: rebuild the capturer once ("Your camera stopped — restarting it…")
//     → again: camera off + the reason ("…couldn't be restarted…"), `camera_failed {stage: no_frames}` in the beta report.
// 30 s of healthy frames re-arms the one rebuild. Pure decision in `CameraHealth` (unit-testable, no LiveKit).

/// Counts the frames the local camera track delivers (a renderer that draws nothing).
final class FrameCounter: NSObject, VideoRenderer, @unchecked Sendable {
    private let lock = NSLock()
    private var count: UInt64 = 0
    var frames: UInt64 { lock.lock(); defer { lock.unlock() }; return count }
    @MainActor var isAdaptiveStreamEnabled: Bool { false }
    @MainActor var adaptiveStreamSize: CGSize { .zero }
    func render(frame: VideoFrame) { lock.lock(); count &+= 1; lock.unlock() }
}

@MainActor
final class CameraWatch {
    private weak var call: CallRoom?
    private var task: Task<Void, Never>?
    private var counter: FrameCounter?
    private weak var track: LocalVideoTrack?
    private var health = CameraHealth(now: Date())
    private var seen: UInt64 = 0
    /// A rebuild is in flight (no decisions until the new track is being watched).
    private var busy = false
    /// The next `start` is the watchdog's own rebuild (keeps the one-rebuild budget).
    var rebuilding = false
    /// ios-call-pass: the app was not in front (or the screen was dark at the ear) on an earlier tick.
    private var away = false

    init(_ call: CallRoom) { self.call = call }

    /// The camera just started (or was flipped / rebuilt): watch its new track.
    func start() {
        let rebuild = rebuilding
        rebuilding = false; busy = false
        stopObserving()
        guard let call, let t = call.room.localParticipant.firstCameraVideoTrack as? LocalVideoTrack else { return }
        let c = FrameCounter()
        t.add(videoRenderer: c)
        counter = c; track = t; seen = 0
        if rebuild { health.restarted(now: Date()) } else { health = CameraHealth(now: Date()) }
        task = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                self?.tick()
            }
        }
    }

    /// Back from the background: a fresh grace window (iOS pauses the capturer while the app is not active).
    func resumed() { health.restarted(now: Date()) }
    /// A flip swaps the device under the same track: a fresh grace window.
    func flipped() { health.restarted(now: Date()) }

    func stop() { stopObserving() }

    private func stopObserving() {
        task?.cancel(); task = nil
        if let c = counter { track?.remove(videoRenderer: c) }
        counter = nil; track = nil
    }

    private func tick() {
        guard !busy, let call, call.cameraOn, let c = counter else { return }
        let now = Date()
        // ios-call-pass (owner: "it stopped the camera"): iOS pauses the capturer whenever the app is not in front — background,
        // Control Center, the lock button, the screen dark at the ear. Silence then is the system's, not a broken camera: judging it
        // rebuilt the camera and then switched it OFF for good. Judge only while the app is active and the screen is lit; coming back
        // starts a fresh grace window (`resumed`, which nothing called before).
        if !CameraHealth.canJudge(appActive: UIApplication.shared.applicationState == .active, screenDarkAtEar: UIDevice.current.proximityState) {
            away = true; return
        }
        if away { away = false; seen = c.frames; resumed(); return }
        let n = c.frames
        if n != seen { seen = n; health.frame(now: now) }
        switch health.check(now: now) {
        case .none: break
        case .rebuild:
            NSLog("CameraWatch: no frames — rebuilding the camera once")
            call.noteCameraProblem("no_frames")
            CallManager.shared.announce("Your camera stopped — restarting it…")
            busy = true; rebuilding = true
            // setCamera(true) builds a fresh capturer + track and calls start() again (which clears busy).
            Task { @MainActor in
                do { try await call.setCamera(true) } catch { self.busy = false; self.fail(call) }
            }
        case .fail:
            fail(call)
        }
    }

    private func fail(_ call: CallRoom) {
        NSLog("CameraWatch: camera still sends nothing after a rebuild — turning it off")
        stopObserving()
        call.noteCameraProblem("no_frames", failed: true)
        diagRecordFailure(kind: "camera", message: "camera failed: stage=no_frames")
        CallManager.shared.announce("Your camera stopped sending pictures and couldn't be restarted. Turn it on again, or check that no other app is using it.")
        Task { @MainActor in try? await call.setCamera(false) }
    }
}
