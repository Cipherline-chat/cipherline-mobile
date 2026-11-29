import SwiftUI
import UIKit

// Old-phone GPU budget (perf lane E). ONE answer to "how much decoration may this phone draw right now", read by every
// GPU-heavy effect (nav pill glass + shadows, embed blurs, card / cosmetic canvases, seasonal snow).
//
//   .full  — today's look, exactly. A capable phone (A13 or newer and > 3.3 GB) that is not in Low Power Mode and not hot.
//   .lite  — the same look at a glance, drawn cheaply: a solid tinted pill instead of a live blur / Liquid Glass, pre-rendered
//            shadows (a bitmap, no per-frame offscreen pass), pre-blurred embed backdrops, decorative canvases capped at 15 fps
//            and small ones still, no purely decorative loops (pill float, snow fall). Old phones (A12 and older, or 3 GB and less),
//            Low Power Mode, or a `serious` thermal state.
//   .still — `.lite` plus every decorative canvas a single still frame. `critical` thermal state, or an old phone that is `serious`.
//
// Functional motion (typing dots, spinners, the pager / pill spring, push / pop) is never tiered: it carries meaning.
// The tier is re-decided live when Low Power Mode or the thermal state changes (PerfTierMonitor). Pure rule: `PerfTier.decide`.
// Android twin (not built yet): core/DeviceClass.kt + the same table.
enum PerfTier: Int, Comparable {
    case full = 0, lite = 1, still = 2

    static func < (a: PerfTier, b: PerfTier) -> Bool { a.rawValue < b.rawValue }

    // MARK: pure rule

    /// The Apple chip generation (11 = A11) from a hardware model id ("iPhone10,3" → 11). iPhoneN,M carries an A(N+1) for every
    /// iPhone this app supports (iPhone10 = 8 / X = A11 ... iPhone17 = 16 series = A18). Not an iPhone (iPad, Mac, simulator
    /// "arm64") → nil: decide by memory alone.
    static func chipGeneration(machine: String) -> Int? {
        guard machine.hasPrefix("iPhone") else { return nil }
        let rest = machine.dropFirst("iPhone".count)
        guard let major = Int(rest.prefix { $0.isNumber }), major > 0 else { return nil }
        return major + 1
    }

    /// The newest chip still treated as old: A12 (XS / XR). From A13 on (11, SE 2nd gen's chip) the GPU carries the glass easily.
    static let oldChipMax = 12

    /// An old phone: an A12 or older chip, or the RAM rule of `DeviceClass` (3 GB and less: 8 / X / XR / SE 2nd gen).
    static func isOldDevice(machine: String, physicalMemory: UInt64) -> Bool {
        if let g = chipGeneration(machine: machine), g <= oldChipMax { return true }
        return DeviceClass.decide(physicalMemory: physicalMemory)
    }

    /// The tier for these inputs. `override` ("full" | "lite" | "still", DEV only) wins over everything.
    static func decide(machine: String, physicalMemory: UInt64, lowPower: Bool, thermal: ProcessInfo.ThermalState, override: String? = nil) -> PerfTier {
        if let o = override.flatMap(PerfTier.named) { return o }
        let old = isOldDevice(machine: machine, physicalMemory: physicalMemory)
        switch thermal {
        case .critical: return .still
        case .serious: return old ? .still : .lite
        default: break
        }
        return old || lowPower ? .lite : .full
    }

    static func named(_ s: String) -> PerfTier? {
        switch s.lowercased() { case "full": return .full; case "lite": return .lite; case "still": return .still; default: return nil }
    }

    // MARK: what each effect may do

    /// Live backdrop blur (the pill's material / Liquid Glass, an embed's blurred picture, a blur filter inside a canvas).
    var liveBlur: Bool { self == .full }
    /// SwiftUI `.shadow` (an offscreen alpha pass per frame the view or anything under it changes). Else a pre-rendered bitmap.
    var liveShadows: Bool { self == .full }
    /// Purely decorative loops with no information (the pill's float, falling snow, a message card's animated style).
    var decorativeLoops: Bool { self == .full }
    /// The frame-rate ceiling for a decorative canvas clock. 0 = a still frame.
    func artFps(_ wanted: Int, small: Bool) -> Int {
        switch self {
        case .full: return wanted
        case .lite: return small ? 0 : min(wanted, 15)
        case .still: return 0
        }
    }

    // MARK: this device

    /// "iPhone12,8"; on the simulator the simulated model (SIMULATOR_MODEL_IDENTIFIER), so an SE 2nd gen simulator decides like the phone.
    static let machine: String = {
        if let sim = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return sim }
        var u = utsname()
        uname(&u)
        return withUnsafeBytes(of: &u.machine) { raw in String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self) }
    }()

    /// DEV: SIMCTL_CHILD_CL_DEV_PERF_TIER=full|lite|still pins the tier (side-by-side screenshots). Compiled out of Release.
    static let devOverride: String? = {
        #if DEBUG
        return ProcessInfo.processInfo.environment["CL_DEV_PERF_TIER"]
        #else
        return nil
        #endif
    }()

    static func decideNow() -> PerfTier {
        let p = ProcessInfo.processInfo
        return decide(machine: machine, physicalMemory: p.physicalMemory, lowPower: p.isLowPowerModeEnabled, thermal: p.thermalState, override: devOverride)
    }
}

/// The live tier. Low Power Mode and thermal notifications arrive on any thread; the published value changes on main only, and
/// only when the tier itself changes (a thermal `fair` → `nominal` flip wakes nobody).
final class PerfTierMonitor: ObservableObject {
    static let shared = PerfTierMonitor()
    @Published private(set) var tier: PerfTier = PerfTier.decideNow()
    private var tokens: [NSObjectProtocol] = []

    private init() {
        let nc = NotificationCenter.default
        for name in [Notification.Name.NSProcessInfoPowerStateDidChange, ProcessInfo.thermalStateDidChangeNotification] {
            tokens.append(nc.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in self?.refresh() })
        }
    }

    private func refresh() {
        let t = PerfTier.decideNow()
        if t != tier { tier = t }
    }

    /// For code outside a view body (a cache, a renderer). Views use `@ClPerfTier` so they redraw when it changes.
    static var current: PerfTier { shared.tier }
}

/// `@ClPerfTier private var tier` — the live tier; the view redraws when Low Power Mode / the thermal state moves it.
@propertyWrapper
struct ClPerfTier: DynamicProperty {
    @ObservedObject private var monitor = PerfTierMonitor.shared
    var wrappedValue: PerfTier { monitor.tier }
}

// MARK: - Cheap equivalents

/// One drop shadow, in SwiftUI `.shadow` terms.
struct ClShadowSpec: Hashable {
    let color: UIColor
    let radius: CGFloat
    var x: CGFloat = 0
    var y: CGFloat = 0
    init(_ color: Color, radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0) { self.color = UIColor(color); self.radius = radius; self.x = x; self.y = y }

    fileprivate var key: String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        color.getRed(&r, green: &g, blue: &b, alpha: &a)
        return String(format: "%.3f,%.3f,%.3f,%.3f|%.1f|%.1f,%.1f", r, g, b, a, radius, x, y)
    }
}

/// Shadows drawn ONCE into a bitmap (Core Graphics), then shown as a plain image behind the view: no offscreen pass per frame.
/// A SwiftUI / CALayer shadow `radius` r is a Gaussian of about r / 2 sigma, which Core Graphics calls blur 2r.
enum PrerenderedShadow {
    private static let cache: NSCache<NSString, UIImage> = { let c = NSCache<NSString, UIImage>(); c.countLimit = 32; return c }()

    /// How far the shadows reach past the shape (pt), so the image can be laid out around it.
    static func reach(_ specs: [ClShadowSpec]) -> CGFloat { ceil(specs.map { $0.radius * 2 + max(abs($0.x), abs($0.y)) }.max() ?? 0) }

    /// The shadows of a rounded rect `size` with `corner`, on a canvas `reach` larger on every side.
    static func image(size: CGSize, corner: CGFloat, specs: [ClShadowSpec], scale: CGFloat) -> UIImage {
        let key = "\(Int(size.width * 2))x\(Int(size.height * 2))|\(corner)|\(scale)|" + specs.map(\.key).joined(separator: ";")
        if let hit = cache.object(forKey: key as NSString) { return hit }
        let p = reach(specs)
        let canvas = CGSize(width: size.width + 2 * p, height: size.height + 2 * p)
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = scale
        fmt.opaque = false
        let img = UIGraphicsImageRenderer(size: canvas, format: fmt).image { r in
            let cg = r.cgContext
            // Each shadow comes from a fill of the shape; the shape itself is then cut out (the view sits there and covers it, and a
            // translucent view must not show a dark slab through it). Offset and blur are in user space here (UIKit renderer context).
            let rect = CGRect(x: p, y: p, width: size.width, height: size.height)
            let path = UIBezierPath(roundedRect: rect, cornerRadius: min(corner, min(size.width, size.height) / 2)).cgPath
            for s in specs {
                cg.saveGState()
                cg.setShadow(offset: CGSize(width: s.x, height: s.y), blur: s.radius * 2, color: s.color.cgColor)
                cg.addPath(path)
                cg.setFillColor(UIColor.black.cgColor)
                cg.fillPath()
                cg.restoreGState()
            }
            cg.setBlendMode(.clear)
            cg.addPath(path)
            cg.fillPath()
        }
        cache.setObject(img, forKey: key as NSString)
        return img
    }
}

/// A picture already blurred: shrunk to a few pixels once and stretched back with smooth filtering. Under a veil that lets
/// 10 % through it reads the same as a live 36 pt Gaussian blur, and it costs one tiny texture instead of a per-frame filter.
enum PreBlurred {
    private static let cache: NSCache<UIImage, UIImage> = { let c = NSCache<UIImage, UIImage>(); c.countLimit = 64; return c }()

    static func image(_ src: UIImage, side: CGFloat = 12) -> UIImage {
        if let hit = cache.object(forKey: src) { return hit }
        let w = max(src.size.width, 1), h = max(src.size.height, 1)
        let k = side / max(w, h)
        let size = CGSize(width: max(1, (w * k).rounded()), height: max(1, (h * k).rounded()))
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = 1
        let small = UIGraphicsImageRenderer(size: size, format: fmt).image { _ in src.draw(in: CGRect(origin: .zero, size: size)) }
        cache.setObject(small, forKey: src)
        return small
    }
}

extension View {
    /// The cheap twin of a stack of `.shadow`s (call it on the tiers where `liveShadows` is false; keep the real `.shadow`s on
    /// `.full`, so a capable phone draws exactly what it drew before). `size` = the view's size when it is fixed (the nav pill);
    /// nil = measured.
    func prerenderedShadows(_ specs: [ClShadowSpec], corner: CGFloat, size: CGSize? = nil) -> some View {
        modifier(PrerenderedShadows(specs: specs, corner: corner, size: size))
    }
}

private struct PrerenderedShadows: ViewModifier {
    let specs: [ClShadowSpec]
    let corner: CGFloat
    let size: CGSize?
    @Environment(\.displayScale) private var scale

    func body(content: Content) -> some View {
        content.background {
            if let size { bitmap(size) }
            else { GeometryReader { g in bitmap(g.size) } }
        }
    }

    @ViewBuilder private func bitmap(_ size: CGSize) -> some View {
        if size.width >= 1, size.height >= 1 {
            let p = PrerenderedShadow.reach(specs)
            Image(uiImage: PrerenderedShadow.image(size: size, corner: corner, specs: specs, scale: scale))
                .resizable()
                .frame(width: size.width + 2 * p, height: size.height + 2 * p)
                .frame(width: size.width, height: size.height)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}
