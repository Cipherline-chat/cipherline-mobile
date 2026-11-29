import ImageIO
import SwiftUI
import UIKit

/// Animated pictures (GIF / animated WebP / APNG) for server icons and banners, profile pictures and
/// profile banners — the iOS twin of Android `design/AnimatedPicture.kt` (compiled and run on the simulator since ios-compile;
/// ios-chrome-2 replaced the player: cached premultiplied frames played by Core Animation at the file's own frame times).
///
/// Desktop keeps the decrypted blob's real MIME and lets an `<img>` play it. The phone's old path ran every
/// image through `UIImage(data:)` / a thumbnail at index 0, which is the FIRST FRAME only.
///
/// Rules (the brief): nothing moves with Reduce Motion on, the page covered (`@AmbientActive`), the app in
/// the background, the picture off-screen or on a Home page that is not shown; at most `maxList` list pictures plus `maxPriority` priority
/// ones animate at once, the rest keep their still; frames are decoded at the display size; the raw bytes sit
/// in a small byte-bounded cache.
@MainActor
enum AnimatedMedia {
    static let maxList = 8
    static let maxPriority = 3
    private static let maxBytes = 12 * 1024 * 1024
    private static let maxOne = 10 * 1024 * 1024
    private static var store: [String: Data] = [:]
    private static var order: [String] = []
    private static var total = 0
    /// Keys known to hold an animation; survives the byte cache so a refetch is asked for.
    private static var animatedKeys = Set<String>()
    private static var listRunning = 0
    private static var priorityRunning = 0

    /// ios-chrome-pass B: server banners are PINNED outside the shared byte budget (the last `maxPinned`). A banner is loaded
    /// once, when the Servers page is first composed (the pager composes it at launch); the chat list's animated avatars then
    /// pushed its bytes out of the 12 MB budget, and the next time the banner had to (re)start — back from the app switcher,
    /// Control Centre, a covered page — it had no bytes and stayed a still for good.
    private static let maxPinned = 3
    private static var pinned: [String: Data] = [:]
    private static var pinOrder: [String] = []

    static func data(_ key: String) -> Data? {
        if let d = pinned[key] { return d }
        guard let d = store[key] else { return nil }
        // Recently used = kept longest.
        if order.last != key, let i = order.firstIndex(of: key) { order.remove(at: i); order.append(key) }
        return d
    }
    static func needsBytes(_ key: String?) -> Bool { key.map { animatedKeys.contains($0) && store[$0] == nil && pinned[$0] == nil } ?? false }

    /// Offer a freshly decrypted picture; kept only when it really animates. Returns whether it does. `pin`: a server banner.
    @discardableResult
    static func offer(_ key: String, _ d: Data, pin: Bool = false) -> Bool {
        if let old = store.removeValue(forKey: key) { total -= old.count; order.removeAll { $0 == key } }
        pinned.removeValue(forKey: key); pinOrder.removeAll { $0 == key }
        guard d.count <= maxOne, frameCount(d) > 1 else { animatedKeys.remove(key); return false }
        animatedKeys.insert(key)
        if pin {
            pinned[key] = d; pinOrder.append(key)
            while pinOrder.count > maxPinned { pinned.removeValue(forKey: pinOrder.removeFirst()) }
            return true
        }
        store[key] = d; total += d.count; order.append(key)
        while total > maxBytes, let first = order.first, first != key { order.removeFirst(); if let o = store.removeValue(forKey: first) { total -= o.count } }
        return true
    }

    static func clear() { store = [:]; order = []; total = 0; animatedKeys = []; pinned = [:]; pinOrder = []; dropDecoded() }

    nonisolated static func frameCount(_ d: Data) -> Int {
        guard let src = CGImageSourceCreateWithData(d as CFData, nil) else { return 0 }
        return CGImageSourceGetCount(src)
    }

    static func acquire(priority: Bool) -> Bool {
        if priority { if priorityRunning >= maxPriority { return false }; priorityRunning += 1 }
        else { if listRunning >= maxList { return false }; listRunning += 1 }
        return true
    }
    static func release(priority: Bool) { if priority { priorityRunning = max(0, priorityRunning - 1) } else { listRunning = max(0, listRunning - 1) } }

    /// ios-chrome-pass B: what the decoded frames of ONE animation may take (an 800 x 320 stored banner with 100 frames was
    /// ~100 MB at full size — on a 3 GB iPhone X that, not the picture, decided whether it moved).
    nonisolated static let frameBudgetBytes = 40 * 1024 * 1024
    /// ios-chrome-2: a picture the person opened (a server banner, a profile) may take more, so a 100-frame banner keeps its size.
    nonisolated static let priorityFrameBudgetBytes = 64 * 1024 * 1024
    /// ios-chrome-2: 100 = the cropper's MAX_OUTPUT_FRAMES (every stored banner / avatar has at most that many). It was 90: the core
    /// keeps every `ceil(frames / maxFrames)`-th frame, so a 91–100-frame banner showed every SECOND frame at double length — half
    /// its frame rate (measured: a 100-frame 20 fps banner played at 10.1 fps). The byte budget is met by decoding smaller instead.
    nonisolated static let maxFrames = 100

    // MARK: ios-chrome-2 item 2 — decoded frames are kept, not re-decoded on every appearance

    /// Decoded animations by "key#px", most recently used last, bounded by bytes. Before ios-chrome-2 every appearance (back from a
    /// pushed chat, a pager swipe back to Servers, the app returning) cancelled the run, dropped the frames and decoded the whole
    /// animation again on a background task before anything moved — on an A11 that is the "plays late, at a low frame rate" the
    /// owner saw, with the still (its colours from a different decoder) showing meanwhile.
    private static var decoded: [String: DecodedAnimation] = [:]
    private static var decodedOrder: [String] = []
    private static var decodedBytes = 0
    static let decodedBudget = 96 * 1024 * 1024
    private static var inflight: [String: Task<DecodedAnimation?, Never>] = [:]
    private static var memoryObserver: NSObjectProtocol?

    static func cacheKey(_ key: String, _ px: CGFloat, _ priority: Bool) -> String { "\(key)#\(Int(px.rounded()))\(priority ? "p" : "")" }

    static func cachedAnimation(_ key: String, maxPx: CGFloat, priority: Bool) -> DecodedAnimation? {
        let k = cacheKey(key, maxPx, priority)
        guard let a = decoded[k] else { return nil }
        if decodedOrder.last != k, let i = decodedOrder.firstIndex(of: k) { decodedOrder.remove(at: i); decodedOrder.append(k) }
        return a
    }

    /// The decoded animation for `key` at `maxPx`: from the cache, else decoded once off the main thread (callers asking at the same
    /// time share one decode). Nil when the bytes are gone or do not animate.
    static func animation(_ key: String, maxPx: CGFloat, priority: Bool) async -> DecodedAnimation? {
        if let a = cachedAnimation(key, maxPx: maxPx, priority: priority) { return a }
        let k = cacheKey(key, maxPx, priority)
        if let t = inflight[k] { return await t.value }
        guard let d = data(key) else { return nil }
        let budget = priority ? priorityFrameBudgetBytes : frameBudgetBytes
        let t = Task.detached(priority: .userInitiated) { () -> DecodedAnimation? in
            #if DEBUG
            let t0 = CFAbsoluteTimeGetCurrent()
            let a = AnimatedMedia.decode(d, maxPx: maxPx, budget: budget)
            if DevHooks.env["CL_DEV_ANIMLOG"] != nil { NSLog("CL_ANIM decode %@ px=%d frames=%d %dx%d %.0f ms", key, Int(maxPx), a?.frames.count ?? 0, a?.frames.first?.width ?? 0, a?.frames.first?.height ?? 0, (CFAbsoluteTimeGetCurrent() - t0) * 1000) }
            return a
            #else
            return AnimatedMedia.decode(d, maxPx: maxPx, budget: budget)
            #endif
        }
        inflight[k] = t
        let a = await t.value
        inflight[k] = nil
        if let a { keepDecoded(a, k) }
        return a
    }

    private static func keepDecoded(_ a: DecodedAnimation, _ k: String) {
        if memoryObserver == nil {
            memoryObserver = NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { AnimatedMedia.dropDecoded() }
            }
        }
        if let old = decoded.removeValue(forKey: k) { decodedBytes -= old.cost; decodedOrder.removeAll { $0 == k } }
        decoded[k] = a; decodedOrder.append(k); decodedBytes += a.cost
        while decodedBytes > decodedBudget, let first = decodedOrder.first, first != k {
            decodedOrder.removeFirst()
            if let o = decoded.removeValue(forKey: first) { decodedBytes -= o.cost }
        }
    }

    /// Memory warning: every cached decode goes (views that are showing one keep their own reference until they leave).
    static func dropDecoded() { decoded = [:]; decodedOrder = []; decodedBytes = 0 }

    /// The animation's frames, each at most `maxPx` on its long side, inside `frameBudgetBytes`, as CGImages in the format Core
    /// Animation draws without converting (sRGB, 8-bit BGRA, PREMULTIPLIED alpha), with every frame's own duration.
    /// GIF / WebP: the core's compositing decoders (`decodeAnimationFrames`: gif with disposal, libwebp's WebPAnimDecoder with
    /// blend / dispose / frame offsets). ImageIO stays the path for anything else that animates (APNG).
    /// ios-chrome-2: the frames used to be straight-alpha CGImages over the raw bytes in one `UIImage.animatedImage` with ONE averaged
    /// frame time — every frame then had to be converted before it could be shown, and a file's own (uneven) timing was lost.
    nonisolated static func decode(_ d: Data, maxPx: CGFloat, budget: Int = frameBudgetBytes) -> DecodedAnimation? {
        if let a = decodeAnimationFrames(bytes: d, maxLong: UInt32(max(16, maxPx)), maxFrames: UInt32(maxFrames), budgetBytes: UInt64(budget)) {
            return DecodedAnimation(core: a)
        }
        return imageIOAnimation(d, maxPx: maxPx)
    }

    /// ImageIO (APNG and anything the core does not decode): FULL composited images per index (`CreateImageAtIndex`, which
    /// applies the format's own compositing), drawn down to `maxPx` into the display format.
    nonisolated static func imageIOAnimation(_ d: Data, maxPx: CGFloat) -> DecodedAnimation? {
        guard let src = CGImageSourceCreateWithData(d as CFData, nil) else { return nil }
        let n = CGImageSourceGetCount(src)
        guard n > 1 else { return nil }
        let step = max(1, Int((Double(n) / Double(maxFrames)).rounded(.up)))
        var frames: [CGImage] = []
        var times: [Double] = []
        var i = 0
        while i < n {
            var t = 0.0
            for j in i..<min(n, i + step) {
                let props = CGImageSourceCopyPropertiesAtIndex(src, j, nil) as? [CFString: Any]
                let gif = props?[kCGImagePropertyGIFDictionary] as? [CFString: Any]
                let webp = props?[kCGImagePropertyWebPDictionary] as? [CFString: Any]
                let png = props?[kCGImagePropertyPNGDictionary] as? [CFString: Any]
                let delay = (gif?[kCGImagePropertyGIFUnclampedDelayTime] ?? gif?[kCGImagePropertyGIFDelayTime] ?? webp?[kCGImagePropertyWebPUnclampedDelayTime] ?? webp?[kCGImagePropertyWebPDelayTime] ?? png?[kCGImagePropertyAPNGUnclampedDelayTime] ?? png?[kCGImagePropertyAPNGDelayTime]) as? Double
                t += max(delay ?? 0.1, 0.02)
            }
            if let cg = CGImageSourceCreateImageAtIndex(src, i, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary) {
                let long = CGFloat(max(cg.width, cg.height))
                let k = min(1, maxPx / max(long, 1))
                if let f = DecodedAnimation.displayable(cg, width: Int((CGFloat(cg.width) * k).rounded()), height: Int((CGFloat(cg.height) * k).rounded())) {
                    frames.append(f); times.append(t)
                }
            } else if let last = times.indices.last { times[last] += t }
            i += step
        }
        return frames.count > 1 ? DecodedAnimation(frames: frames, durations: times) : nil
    }
}

/// One decoded animation: frames ready for Core Animation + each frame's time. Immutable, shared between views.
final class DecodedAnimation: @unchecked Sendable {
    let frames: [CGImage]
    /// Seconds per frame, from the file (never below 20 ms, the core's MIN_FRAME_MS / ImageIO's clamp).
    let durations: [Double]
    let total: Double
    /// Bytes held by the frames.
    let cost: Int
    /// Frame 0 — the still the picture shows when it is not moving (the SAME pixels the animation starts on).
    var poster: UIImage? { frames.first.map { UIImage(cgImage: $0) } }

    init(frames: [CGImage], durations: [Double]) {
        self.frames = frames
        self.durations = durations
        total = max(durations.reduce(0, +), 0.05)
        cost = frames.reduce(0) { $0 + $1.bytesPerRow * $1.height }
    }

    /// Straight-RGBA sRGB core frames → premultiplied BGRA CGImages (drawn once here, so Core Animation never converts them).
    convenience init?(core a: AnimationFramesFfi) {
        let w = Int(a.width), h = Int(a.height)
        guard w > 0, h > 0, a.frames.count > 1, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        var frames: [CGImage] = []
        var times: [Double] = []
        frames.reserveCapacity(a.frames.count)
        for (i, px) in a.frames.enumerated() {
            let ms = i < a.durationsMs.count ? Double(max(a.durationsMs[i], 20)) : 100
            guard px.count == w * h * 4, let provider = CGDataProvider(data: Data(px) as CFData),
                  let straight = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: space,
                                         bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue | CGBitmapInfo.byteOrderDefault.rawValue),
                                         provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent),
                  let f = Self.displayable(straight, width: w, height: h) else {
                if let last = times.indices.last { times[last] += ms / 1000 }
                continue
            }
            frames.append(f); times.append(ms / 1000)
        }
        guard frames.count > 1 else { return nil }
        self.init(frames: frames, durations: times)
    }

    /// `cg` drawn at `width` x `height` into sRGB, 8-bit, premultiplied BGRA (Core Animation's native format).
    static func displayable(_ cg: CGImage, width: Int, height: Int) -> CGImage? {
        guard width > 0, height > 0, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        ctx.interpolationQuality = .high
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: width, height: height))
        return ctx.makeImage()
    }

    /// Core Animation key times for a discrete keyframe animation: one more than the frames, 0 … 1 (AnimationTiming).
    var keyTimes: [NSNumber] { AnimationTiming.keyTimes(durations).map { NSNumber(value: $0) } }
}

/// Plays a `DecodedAnimation` with Core Animation (a discrete keyframe animation of the layer's contents: the frames are handed to
/// the render server once and every frame shows for ITS OWN time; the app does no per-frame work). `running == false` freezes it on
/// the frame it reached (no work at all) and `true` resumes from there at once — nothing is decoded or restarted.
final class FramesPlayerView: UIView {
    private let content = CALayer()
    private(set) var animation: DecodedAnimation?
    var running = false { didSet { if running != oldValue { apply() } } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        isUserInteractionEnabled = false
        content.contentsGravity = .resizeAspectFill
        content.masksToBounds = true
        layer.addSublayer(content)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin(); CATransaction.setDisableActions(true)
        content.frame = bounds
        content.contentsScale = window?.screen.scale ?? UIScreen.main.scale
        CATransaction.commit()
    }

    override func didMoveToWindow() { super.didMoveToWindow(); apply() }

    func show(_ a: DecodedAnimation?) {
        guard a !== animation else { return }
        animation = a
        CATransaction.begin(); CATransaction.setDisableActions(true)
        content.removeAnimation(forKey: "frames")
        content.speed = 1; content.timeOffset = 0; content.beginTime = 0
        content.contents = a?.frames.first
        if let a, a.frames.count > 1 {
            let k = CAKeyframeAnimation(keyPath: "contents")
            k.values = a.frames
            k.keyTimes = a.keyTimes
            k.calculationMode = .discrete
            k.duration = a.total
            k.repeatCount = .infinity
            k.isRemovedOnCompletion = false
            content.add(k, forKey: "frames")
            // Frozen on frame 0 until `apply` says it may move.
            content.speed = 0; content.timeOffset = 0
        }
        CATransaction.commit()
        apply()
    }

    private func apply() {
        let move = running && window != nil && (animation?.frames.count ?? 0) > 1
        if move { resume() } else { pause() }
    }

    private func pause() {
        guard content.speed != 0 else { return }
        let t = content.convertTime(CACurrentMediaTime(), from: nil)
        content.speed = 0
        content.timeOffset = t
    }

    private func resume() {
        guard content.speed == 0 else { return }
        let paused = content.timeOffset
        content.speed = 1
        content.timeOffset = 0
        content.beginTime = 0
        content.beginTime = content.convertTime(CACurrentMediaTime(), from: nil) - paused
    }
}

private struct FramesView: UIViewRepresentable {
    let animation: DecodedAnimation
    let running: Bool
    func makeUIView(context: Context) -> FramesPlayerView {
        let v = FramesPlayerView()
        v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        v.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        v.show(animation)
        v.running = running
        return v
    }
    func updateUIView(_ v: FramesPlayerView, context: Context) { v.show(animation); v.running = running }
}

/// A picture that plays when `key` names an animation in `AnimatedMedia` and motion is allowed; otherwise `still`
/// (aspect-fill). `priority` = a surface the person opened (a profile, a server's banner).
struct ClAnimatedPicture: View {
    let key: String?
    let still: UIImage?
    var priority = false
    /// False = never decode frames: `still` stays (server icons of other servers, see `shouldAnimateServerIcon`).
    var allowed = true
    /// Long side the frames are decoded at (points x scale); the view's own size is used when it is smaller.
    var maxPx: CGFloat = 256
    @ClReduceMotion private var reduceMotion
    /// Settings → Accessibility → Animated images: pictures, banners and server icons stop only for "Never".
    @ObservedObject private var a11y = A11yStore.shared
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.clHomePage) private var homePage
    @ObservedObject private var pages = HomePageVisibility.shared
    @AmbientActive private var ambient
    @State private var onScreen = false
    /// The decoded frames this view shows (kept while it is covered / scrolled off by the pager / the app is away: frozen, not dropped).
    @State private var frames: DecodedAnimation?
    @State private var framesKey: String?

    /// ios-chrome-2: a picture on a Home page that is not on screen (the Servers banner while Messages is shown) stays still.
    private var pageShown: Bool { homePage.map { pages.isVisible($0) } ?? true }
    private var want: Bool { allowed && a11y.avatarsMayAnimate && !reduceMotion && scenePhase == .active && ambient && onScreen && pageShown && key.map { AnimatedMedia.data($0) != nil } == true }

    var body: some View {
        let shown = (framesKey == key) ? frames : nil
        ZStack {
            if let shown, allowed, a11y.avatarsMayAnimate, !reduceMotion { FramesView(animation: shown, running: want && running) }
            // ui-4: high-quality resampling (a 1200 px banner is drawn 2-3x smaller on the cards; linear aliased fine detail).
            else if let still { Image(uiImage: still).resizable().interpolation(.high).scaledToFill() }
        }
        .clipped()
        .onAppear { onScreen = true }
        .onDisappear { onScreen = false; running = false; frames = nil; framesKey = nil }
        .task(id: "\(key ?? "")#\(want)") { await run() }
    }

    /// A slot is held only while this view is MOVING (`maxList` / `maxPriority` animations at once); frozen frames hold none.
    @State private var running = false

    private func run() async {
        guard want, let key else { running = false; return }
        guard AnimatedMedia.acquire(priority: priority) else { running = false; return }
        // The slot is this run's; `running` is NOT reset here: a cancelled run ends after the next one started, and resetting it then
        // froze the new run's animation (ios-chrome-pass B's per-run ownership). The next run (or onDisappear) sets it.
        defer { AnimatedMedia.release(priority: priority) }
        if framesKey != key || frames == nil {
            // A cached decode shows at once (back from a chat, a pager swipe); otherwise it is decoded once, off the main thread.
            guard let a = await AnimatedMedia.animation(key, maxPx: maxPx, priority: priority), !Task.isCancelled else { return }
            frames = a; framesKey = key
        }
        running = true
        // Hold the slot until this task is cancelled (a state change, the page covered, the app backgrounded).
        while !Task.isCancelled { try? await Task.sleep(nanoseconds: 1_000_000_000) }
    }
}

// MARK: - Which Home page is on screen (ios-chrome-2 item 2)

private struct ClHomePageKey: EnvironmentKey { static let defaultValue: Int? = nil }
extension EnvironmentValues {
    /// The Home pager page (Servers · Messages · Group chats · Friends) this view lives on; nil outside the pager.
    var clHomePage: Int? { get { self[ClHomePageKey.self] } set { self[ClHomePageKey.self] = newValue } }
}

/// The Home pages any part of which is on screen. Changes only when the pager crosses a page boundary (not per frame), so the
/// pictures that observe it re-render a couple of times per swipe at most.
final class HomePageVisibility: ObservableObject {
    static let shared = HomePageVisibility()
    @Published private(set) var range = PagerVisible.range(CGFloat(homeDefaultPage), count: navPages.count)
    func isVisible(_ page: Int) -> Bool { range.contains(page) }
    func update(_ position: CGFloat) {
        let r = PagerVisible.range(position, count: navPages.count)
        if r != range { range = r }
    }
}

#if DEBUG
extension AnimatedMedia {
    /// DEV (`CL_DEV_DUMP_ANIM=1`, Debug only): writes an animated server picture's bytes plus its two candidate stills as raw sRGB RGBA
    /// (`<att>.bin`, `<att>-imageio-WxH.rgba`, `<att>-core0-WxH.rgba`) to `tmp/cl-anim-dump/`, to compare against the source file
    /// numerically (ios-chrome-2 item 2: the yellow still).
    static func devDump(_ att: String, _ d: Data, imageIO: UIImage?, core: DecodedAnimation) {
        guard DevHooks.env["CL_DEV_DUMP_ANIM"] != nil else { return }
        let dir = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("cl-anim-dump")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let safe = att.replacingOccurrences(of: "/", with: "_")
        try? d.write(to: dir.appendingPathComponent("\(safe).bin"))
        func rgba(_ cg: CGImage?, _ name: String) {
            guard let cg, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return }
            let w = cg.width, h = cg.height
            var px = [UInt8](repeating: 0, count: w * h * 4)
            guard let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            try? Data(px).write(to: dir.appendingPathComponent("\(safe)-\(name)-\(w)x\(h).rgba"))
            NSLog("CL_ANIM_DUMP %@ %@ %dx%d bpc=%d space=%@ alpha=%d", safe, name, w, h, cg.bitsPerComponent, (cg.colorSpace?.name as String?) ?? "nil", cg.alphaInfo.rawValue)
        }
        rgba(imageIO?.cgImage, "imageio")
        rgba(core.frames.first, "core0")
    }
}
#endif
