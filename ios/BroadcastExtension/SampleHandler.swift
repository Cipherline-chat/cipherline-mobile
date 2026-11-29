import CoreMedia
import CoreVideo
import LiveKit
import ReplayKit
import VideoToolbox

/// ReplayKit Broadcast Upload Extension: the system screen-recording process. It holds NO keys, NO network code and no call
/// state — frames go over a local socket inside the app group to the Cipherline app, which publishes them through the room's
/// E2EE frame cryptor exactly like the camera. Nothing leaves this process unencrypted-to-the-network.
///
/// ios-call-2 #9 (owner: "screenshare quality is bad"): LiveKit's `LKSampleHandler` JPEG-encodes EVERY frame at the screen's
/// native size (up to 1290x2796) in software, one frame in flight, and its `processSampleBuffer` is not overridable. So the
/// system talks to THIS handler, which owns the lifecycle and hands LiveKit's handler (the uploader) frames that are already
///  - scaled down in hardware (VTPixelTransferSession) to the preset's long edge (Smooth 1280 / Sharp 1920 px),
///  - paced to the preset's frame rate (Smooth 30 / Sharp 15 fps),
/// and publishes numbers-only counters (frames in / sent / dropped, size, peak memory) to the app group every 2 s.
/// Stop: the app's request (Darwin "iOS_BroadcastRequestStop") and a closed socket both end the broadcast HERE (the inner
/// handler is not the system's object and cannot end it).
@available(macCatalyst 13.1, *)
class SampleHandler: RPBroadcastSampleHandler {
    private let inner = Uploader()
    private let preset: SharePreset
    private var pacer: FramePacer
    private var transfer: VTPixelTransferSession?
    private var pool: CVPixelBufferPool?
    private var poolKey = ""
    private var stats = ShareExtStats()
    private var lastStatsMs = 0.0
    private var finished = false

    override init() {
        let raw = UserDefaults(suiteName: SharePreset.appGroup)?.string(forKey: SharePreset.defaultsKey)
        preset = SharePreset(rawValue: raw ?? "") ?? .smooth
        pacer = FramePacer(fps: preset.fps)
        super.init()
        stats.preset = preset.rawValue
        inner.onClosed = { [weak self] error in self?.end(error) }
        let me = Unmanaged.passUnretained(self).toOpaque()
        CFNotificationCenterAddObserver(CFNotificationCenterGetDarwinNotifyCenter(), me, { _, observer, _, _, _ in
            guard let observer else { return }
            Unmanaged<SampleHandler>.fromOpaque(observer).takeUnretainedValue().end(nil)
        }, "iOS_BroadcastRequestStop" as CFString, nil, .deliverImmediately)
    }

    deinit {
        CFNotificationCenterRemoveEveryObserver(CFNotificationCenterGetDarwinNotifyCenter(), Unmanaged.passUnretained(self).toOpaque())
    }

    override func broadcastStarted(withSetupInfo setupInfo: [String: NSObject]?) { inner.broadcastStarted(withSetupInfo: setupInfo) }
    override func broadcastPaused() { inner.broadcastPaused() }
    override func broadcastResumed() { inner.broadcastResumed() }
    override func broadcastFinished() { publishStats(force: true); inner.broadcastFinished() }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with type: RPSampleBufferType) {
        guard !finished else { return }
        guard type == .video else {
            // ios-share-audio-2: `.audioApp` (and a stray `.audioMic`) go straight to the uploader, which counts, orders and bounds them.
            if type == .audioMic { stats.micBuffers += 1 }
            inner.processSampleBuffer(sampleBuffer, with: type)
            let now = CACurrentMediaTime() * 1000
            if now - lastStatsMs > 2000 { lastStatsMs = now; publishStats(force: false) }
            return
        }
        stats.framesIn += 1
        let now = CACurrentMediaTime() * 1000
        defer { if now - lastStatsMs > 2000 { lastStatsMs = now; publishStats(force: false) } }
        guard pacer.admit(nowMs: now) else { stats.droppedPace += 1; return }
        guard let out = scaled(sampleBuffer) else { stats.droppedError += 1; return }
        stats.framesSent += 1
        inner.processSampleBuffer(out, with: .video)
    }

    /// The frame at the preset's size (the original when it is already small enough). Same pixel format, same timing and the
    /// same ReplayKit orientation attachment (the app rotates by it).
    private func scaled(_ sb: CMSampleBuffer) -> CMSampleBuffer? {
        guard let src = CMSampleBufferGetImageBuffer(sb) else { return nil }
        let w = CVPixelBufferGetWidth(src), h = CVPixelBufferGetHeight(src)
        let t = ShareFramePlan.target(width: w, height: h, longEdge: preset.longEdge)
        stats.w = t.w; stats.h = t.h
        if t.w == w && t.h == h { return sb }
        let fmt = CVPixelBufferGetPixelFormatType(src)
        let key = "\(t.w)x\(t.h)/\(fmt)"
        if pool == nil || poolKey != key {
            pool = nil; poolKey = key
            let attrs: [String: Any] = [kCVPixelBufferPixelFormatTypeKey as String: fmt, kCVPixelBufferWidthKey as String: t.w,
                                        kCVPixelBufferHeightKey as String: t.h, kCVPixelBufferIOSurfacePropertiesKey as String: [:]]
            CVPixelBufferPoolCreate(nil, [kCVPixelBufferPoolMinimumBufferCountKey as String: 3] as CFDictionary, attrs as CFDictionary, &pool)
        }
        if transfer == nil {
            VTPixelTransferSessionCreate(allocator: nil, pixelTransferSessionOut: &transfer)
            if let s = transfer { VTSessionSetProperty(s, key: kVTPixelTransferPropertyKey_ScalingMode, value: kVTScalingMode_Letterbox) }
        }
        guard let pool, let transfer else { return nil }
        var dst: CVPixelBuffer?
        // A small pool: when every buffer is still in flight, drop this frame rather than grow (the 50 MB extension limit).
        let auxAttrs = [kCVPixelBufferPoolAllocationThresholdKey as String: 4] as CFDictionary
        guard CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(nil, pool, auxAttrs, &dst) == kCVReturnSuccess, let dst else { return nil }
        guard VTPixelTransferSessionTransferImage(transfer, from: src, to: dst) == noErr else { return nil }
        var desc: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: dst, formatDescriptionOut: &desc) == noErr, let desc else { return nil }
        var timing = CMSampleTimingInfo()
        CMSampleBufferGetSampleTimingInfo(sb, at: 0, timingInfoOut: &timing)
        var out: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: dst, formatDescription: desc, sampleTiming: &timing, sampleBufferOut: &out) == noErr, let out else { return nil }
        if let o = CMGetAttachment(sb, key: RPVideoSampleOrientationKey as CFString, attachmentModeOut: nil) {
            CMSetAttachment(out, key: RPVideoSampleOrientationKey as CFString, value: o, attachmentMode: kCMAttachmentMode_ShouldPropagate)
        }
        return out
    }

    private func publishStats(force: Bool) {
        stats.peakMB = max(stats.peakMB, Self.residentMB())
        let a = inner.audioCounters
        stats.audioIn = a.received; stats.audioForwarded = a.forwarded; stats.audioSkipped = a.skippedNotWanted
        stats.audioDropped = a.droppedBackpressure; stats.audioFailed = a.failed; stats.audioWanted = a.wanted; stats.audioWantChanges = a.wantChanges
        stats.audioRate = a.firstRate; stats.audioChannels = a.firstChannels; stats.audioBits = a.firstBits; stats.audioFlags = a.firstFlags
        stats.atMs = Int64(Date().timeIntervalSince1970 * 1000)
        guard let d = try? JSONEncoder().encode(stats) else { return }
        UserDefaults(suiteName: SharePreset.appGroup)?.set(d, forKey: SharePreset.statsKey)
    }

    private static func residentMB() -> Int {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let r = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) } }
        return r == KERN_SUCCESS ? Int(info.phys_footprint / 1_048_576) : 0
    }

    /// End the broadcast once (the app asked, or the app's socket closed).
    private func end(_ error: Error?) {
        DispatchQueue.main.async { [self] in
            guard !finished else { return }
            finished = true
            publishStats(force: true)
            if let error { finishBroadcastWithError(error); return }
            // A nil error ends the broadcast without the system's error alert (undocumented; LiveKit does the same through ObjC).
            _ = perform(NSSelectorFromString("finishBroadcastWithError:"), with: nil)
        }
    }
}

/// LiveKit's handler, used only as the uploader (socket + JPEG frames). It is not the system's object, so it reports a closed
/// connection to the real handler instead of trying to end the broadcast itself.
@available(macCatalyst 13.1, *)
final class Uploader: LKSampleHandler {
    var onClosed: ((Error?) -> Void)?
    override var enableLogging: Bool { false }
    override func connectionDidClose(error: Error?) { onClosed?(error) }
}
