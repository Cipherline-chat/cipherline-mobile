import AVKit
import CoreMedia
import LiveKit
import SwiftUI

/// Picture-in-Picture for video calls (gap-calls U6, twin of Android's PiP).
///
/// Leaving the app while the call page shows someone's video (a screen share first, else the last
/// speaker's camera, else any camera) keeps that video in a floating window. LiveKit's `VideoView`
/// has no PiP (not in 2.18.0, not in 2.19.0), so this is our own: an `AVSampleBufferDisplayLayer`
/// fed by a LiveKit `VideoRenderer` on the remote track — frames that LiveKit has already
/// E2EE-decrypted — inside an `AVPictureInPictureVideoCallViewController`, started by
/// `AVPictureInPictureController(contentSource: .init(activeVideoCallSourceView:…))` automatically
/// when the app goes to the background (`canStartPictureInPictureAutomaticallyFromInline`).
/// Needs the `audio` background mode (Info.plist) and the call's `.playAndRecord` session.
/// Part C: no remote picture = no controller at all (`PipGate`); an audio-only call never has one.
/// OUR camera pauses while in PiP unless Apple grants
/// `com.apple.developer.avfoundation.multitasking-camera-access` (owner-only, see the hand-off).
@MainActor
final class CallPip: NSObject, AVPictureInPictureControllerDelegate {
    static let shared = CallPip()

    private let sink = PipFrameSink()
    private let content = AVPictureInPictureVideoCallViewController()
    /// call-pip: a small name label over the picture (legible at the smallest PiP size).
    private let label = UILabel()
    /// call-pip: stable choice of whose camera to show (a new speaker after 1.5 s, at most every 4 s).
    let speakerPick = SpeakerPick(holdMs: 1_500, minShowMs: 4_000)
    private var controller: AVPictureInPictureController?
    private weak var source: UIView?
    private var track: VideoTrack?
    private(set) var active = false
    /// A frame has been painted for the current track (a track that exists but shows nothing is not a reason for a window).
    private var firstFrame = false
    private var foregroundObservers: [NSObjectProtocol] = []
    /// ios-call-pass: facts from the CALL (CallManager), not from the call page — the page is gone while minimised and used to
    /// leave a stale "allowed" behind. `remotePicture`: someone else's camera / share is on; `pageVisible`: the call page shows.
    private var remotePicture = false
    private var pageVisible = false
    /// The current track is a screen share (a still share sends few frames: not judged by freshness).
    private var isShare = false
    /// When the last frame of the current track arrived (main thread).
    private var lastFrameAt: Date?
    private var tick: Timer?
    private var remoteCameras = 0
    private var watchedShares = 0

    override init() {
        super.init()
        content.preferredContentSize = CGSize(width: 1080, height: 1920)
        content.view.backgroundColor = UIColor(ClDark.Colors.abyss) // the app's dark background, not black
        sink.layer.frame = content.view.bounds
        sink.layer.videoGravity = .resizeAspect // letterboxed, never stretched
        content.view.layer.addSublayer(sink.layer)
        label.font = .systemFont(ofSize: 12, weight: .bold)
        label.textColor = .white
        label.backgroundColor = UIColor.black.withAlphaComponent(0.55)
        label.layer.cornerRadius = 9; label.layer.masksToBounds = true
        label.isHidden = true
        content.view.addSubview(label)
        sink.onFirstFrame = { [weak self] in self?.firstFrame = true; self?.reconcile("first frame") }
        sink.onFrame = { [weak self] in self?.lastFrameAt = Date() }
        // Back in the app = the window must go. iOS leaves a call PiP window floating over our own call page otherwise.
        let nc = NotificationCenter.default
        foregroundObservers = [UIApplication.didBecomeActiveNotification, UIApplication.willEnterForegroundNotification].map {
            nc.addObserver(forName: $0, object: nil, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.stopIfOpen() } }
        }
        // The last word before iOS decides on an automatic start: re-check the gate with the freshest facts.
        foregroundObservers.append(nc.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.reconcile("will resign active") }
        })
        sink.onSize = { [weak self] size in
            guard let self, size.width > 0, size.height > 0 else { return }
            self.content.preferredContentSize = size
        }
    }

    /// The in-call view PiP animates out of (and back into). Called when the call page / bar appears. Only REMEMBERED here: the
    /// controller is created by `reconcile` when (and only while) a remote picture is delivering.
    func attach(sourceView: UIView) {
        guard AVPictureInPictureController.isPictureInPictureSupported() else { NSLog("[pip] not supported on this device"); return }
        guard source !== sourceView else { return }
        source = sourceView
        if controller != nil { teardown("source view changed") } // rebuilt against the new view below, if still eligible
        // Frames stop without any state change (a peer's camera dies, the SFU pauses): re-judge once a second while a call page exists.
        if tick == nil {
            tick = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in MainActor.assumeIsolated { self?.reconcile("tick") } }
        }
        reconcile("attach")
    }

    /// From CallManager on every tile change: how many REMOTE cameras deliver and how many remote shares are WATCHED (`PipGate.remotePictures`).
    func setCallFacts(remoteCameras: Int, watchedShares: Int) {
        guard remoteCameras != self.remoteCameras || watchedShares != self.watchedShares else { return }
        self.remoteCameras = remoteCameras; self.watchedShares = watchedShares
        reconcile("facts cams=\(remoteCameras) shares=\(watchedShares)")
    }

    /// The single gate (`PipGate`): the controller exists only while a remote picture is delivering; an open window closes the moment
    /// that stops (4 s for a stalled camera), and the controller goes with it.
    private func reconcile(_ why: String) {
        guard source != nil else { return }
        let foreground = UIApplication.shared.applicationState == .active
        let since = firstFrame ? lastFrameAt.map { Int64(Date().timeIntervalSince($0) * 1000) } : nil
        let plan = PipGate.plan(remoteCameras: track != nil ? remoteCameras : 0, watchedRemoteShares: track != nil ? watchedShares : 0,
                                appForeground: foreground, windowOpen: controller?.isPictureInPictureActive == true,
                                firstFrameSeen: firstFrame, msSinceLastFrame: since, followingShare: isShare)
        if plan.stopWindow {
            NSLog("[pip] stop window: \(plan.reason) (\(why)) cams=\(remoteCameras) shares=\(watchedShares) msSinceFrame=\(since ?? -1)")
            teardown(plan.reason)
            return
        }
        if !plan.controllerAlive {
            if controller != nil { teardown("\(plan.reason) (\(why))") }
            return
        }
        if controller == nil, let source {
            let c = AVPictureInPictureController(contentSource: .init(activeVideoCallSourceView: source, contentViewController: content))
            c.delegate = self
            c.canStartPictureInPictureAutomaticallyFromInline = false
            controller = c
            NSLog("[pip] create controller: \(plan.reason) (\(why)) cams=\(remoteCameras) shares=\(watchedShares) share=\(isShare) msSinceFrame=\(since ?? -1)")
        }
        if let controller, controller.canStartPictureInPictureAutomaticallyFromInline != plan.autoStart {
            controller.canStartPictureInPictureAutomaticallyFromInline = plan.autoStart
            NSLog("[pip] auto-start \(plan.autoStart ? "armed" : "off"): \(plan.reason) (\(why))")
        }
    }

    /// Disarm, stop an open window and drop the controller (so iOS has nothing to auto-start).
    private func teardown(_ why: String) {
        guard let c = controller else { return }
        c.canStartPictureInPictureAutomaticallyFromInline = false
        if c.isPictureInPictureActive { c.stopPictureInPicture() }
        c.delegate = nil
        controller = nil
        if active { active = false; CallManager.shared.pipChanged() }
        NSLog("[pip] teardown controller: \(why)")
    }

    /// Close the window if it is open (the app is in front again, or the call page is visible again).
    func stopIfOpen() {
        if controller?.isPictureInPictureActive == true { NSLog("[pip] stop window: back in app"); teardown("back in app") }
    }

    /// Which remote video the window shows; nil = no video in the call (PiP stays off).
    func follow(_ next: VideoTrack?, isShare: Bool = false) {
        self.isShare = isShare
        if next === track { return }
        if let t = track { t.remove(videoRenderer: sink) }
        track = next
        firstFrame = false
        lastFrameAt = nil
        sink.reset()
        if let n = next { n.add(videoRenderer: sink) }
        reconcile("follow \(next == nil ? "none" : isShare ? "share" : "camera")")
    }

    /// A small name label over the picture. (Part C: there is no person card any more; no picture = no window.)
    func describe(name: String?) {
        label.text = name.map { "  \($0)  " }
        label.sizeToFit()
        label.frame.origin = CGPoint(x: 6, y: max(6, content.view.bounds.height - label.frame.height - 6))
        label.isHidden = name == nil
    }

    /// The call ended or the page went away for good.
    func detach() {
        teardown("call ended")
        follow(nil)
        source = nil
        tick?.invalidate(); tick = nil
        remoteCameras = 0; watchedShares = 0
    }

    nonisolated func pictureInPictureControllerDidStartPictureInPicture(_ c: AVPictureInPictureController) {
        NSLog("[pip] window started")
        Task { @MainActor in self.active = true; CallManager.shared.pipChanged() }
    }
    nonisolated func pictureInPictureControllerDidStopPictureInPicture(_ c: AVPictureInPictureController) {
        NSLog("[pip] window stopped")
        Task { @MainActor in self.active = false; CallManager.shared.pipChanged() }
    }
    nonisolated func pictureInPictureController(_ c: AVPictureInPictureController, failedToStartPictureInPictureWithError error: Error) {
        NSLog("[pip] failed to start: \(error.localizedDescription)")
    }
    /// Tapping "back to app": the call page is already the root of the UI; just un-minimise it.
    nonisolated func pictureInPictureController(_ c: AVPictureInPictureController, restoreUserInterfaceForPictureInPictureStopWithCompletionHandler done: @escaping (Bool) -> Void) {
        Task { @MainActor in CallManager.shared.minimized = false; done(true) }
    }
}

/// Receives the remote track's decoded (and already decrypted) frames and shows them on a
/// sample-buffer layer, timestamped "display immediately".
final class PipFrameSink: NSObject, VideoRenderer, @unchecked Sendable {
    let layer = AVSampleBufferDisplayLayer()
    var onSize: (@MainActor (CGSize) -> Void)?
    var onFirstFrame: (@MainActor () -> Void)?
    var onFrame: (@MainActor () -> Void)?
    private var announced = false
    private var lastSize = CGSize.zero
    private var lastRotation: VideoRotation = ._0

    // Counts as a visible renderer for adaptive stream, so the SFU keeps sending a PiP-sized layer
    // after the in-app VideoViews leave the screen.
    @MainActor var isAdaptiveStreamEnabled: Bool { true }
    @MainActor var adaptiveStreamSize: CGSize { CGSize(width: 480, height: 480) }

    func reset() {
        DispatchQueue.main.async { self.announced = false; self.layer.flushAndRemoveImage() }
    }

    func render(frame: VideoFrame) {
        guard let pb = frame.toCVPixelBuffer() else { return }
        var fmt: CMFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: kCFAllocatorDefault, imageBuffer: pb, formatDescriptionOut: &fmt) == noErr, let fmt else { return }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()), decodeTimeStamp: .invalid)
        var out: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: kCFAllocatorDefault, imageBuffer: pb, formatDescription: fmt, sampleTiming: &timing, sampleBufferOut: &out) == noErr, let sb = out else { return }
        if let atts = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: true), CFArrayGetCount(atts) > 0 {
            let d = unsafeBitCast(CFArrayGetValueAtIndex(atts, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(d, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(), Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        }
        let rotation = frame.rotation
        let quarter = rotation == ._90 || rotation == ._270
        let size = quarter ? CGSize(width: CGFloat(frame.dimensions.height), height: CGFloat(frame.dimensions.width))
                           : CGSize(width: CGFloat(frame.dimensions.width), height: CGFloat(frame.dimensions.height))
        DispatchQueue.main.async {
            if self.layer.status == .failed { self.layer.flush() }
            if rotation != self.lastRotation {
                self.lastRotation = rotation
                let angle: CGFloat = switch rotation { case ._90: .pi / 2; case ._180: .pi; case ._270: -.pi / 2; default: 0 }
                self.layer.setAffineTransform(CGAffineTransform(rotationAngle: angle))
            }
            if let host = self.layer.superlayer { self.layer.frame = host.bounds }
            self.layer.enqueue(sb)
            self.onFrame?()
            if !self.announced { self.announced = true; self.onFirstFrame?() }
            if size != self.lastSize { self.lastSize = size; self.onSize?(size) }
        }
    }
}

/// A transparent anchor (the call page, or the minimised call bar): PiP's source view. ios-call-2: the track it shows is chosen
/// for the whole call by CallManager (PipSelector), so a minimised call can still have its window.
struct CallPipAnchor: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let v = Attach(); v.isUserInteractionEnabled = false; v.backgroundColor = .clear
        return v
    }
    func updateUIView(_ v: UIView, context: Context) {}
    /// Attaches once it is really in a window (the page and the bar swap places; the newest one in a window wins).
    final class Attach: UIView {
        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { let me = self; DispatchQueue.main.async { if me.window != nil { CallPip.shared.attach(sourceView: me) } } }
        }
    }
}
