import SwiftUI
import PhotosUI
import UIKit

// Profile v2 on iOS (twin of Android ProfileParts / CosmeticArt / ProfileStyleShowcase): the
// cosmetics pickers, decoration + effect art, the Style / Showcase / Privacy tabs, badges with
// icons and colours, level bar, tappable links, group photo picker with pan-and-zoom crop.
// iOS: written blind — it has not been built or run. The art is a port of the desktop pieces (see Cosmetic*.swift).

extension Color { init(hexLoose hex: String) { var h = hex.replacingOccurrences(of: "#", with: ""); if h.count == 3 { h = h.map { "\($0)\($0)" }.joined() }
    var v: UInt64 = 0; Scanner(string: h).scanHexInt64(&v); self.init(red: Double((v >> 16) & 255) / 255, green: Double((v >> 8) & 255) / 255, blue: Double(v & 255) / 255) } }

// ── Look ────────────────────────────────────────────────────────────────────────────────────

struct CosmeticLook {
    var decoration: String?; var decoOpts: Opts = [:]; var effect: String?; var effectOpts: Opts = [:]
    /// The profile theme's primary colour (hex) — desktop's "match" tint, from which `itemTint` derives HSL.
    var tintHex: String?
    var tint: Color? { tintHex.map { Color(hexLoose: $0) } }
    init(decoration: String? = nil, decoOpts: Opts = [:], effect: String? = nil, effectOpts: Opts = [:], tintHex: String? = nil) { self.decoration = decoration; self.decoOpts = decoOpts; self.effect = effect; self.effectOpts = effectOpts; self.tintHex = tintHex }
    init(_ j: [String: Any]?) {
        func s(_ k: String) -> String? { (j?[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        decoration = s("avatar_decoration"); effect = s("profile_effect")
        let co = j?["cosmetic_options"] as? [String: Any]
        decoOpts = (co?["d"] as? [String: Any]) ?? [:]; effectOpts = (co?["e"] as? [String: Any]) ?? [:]
        let th = j?["profile_theme"] as? [String: Any]
        tintHex = matchTint(th?["primary"] as? String, th?["accent"] as? String)
    }
}

// ── Art hosts (the art itself: CosmeticDecorations.swift / CosmeticEffects.swift; clock: CosmeticMotion.swift) ──

enum ArtLayer { case back, front }

/// One layer of a decoration over an avatar `size` across. The art overflows the box (leave margin around it);
/// the canvas is 2.5x the avatar so nothing is clipped.
struct DecorationLayerView: View {
    let id: String; let look: CosmeticLook; let size: CGFloat; let back: Bool; var motion: ArtMotion = .card
    var body: some View {
        if hasDecorationArt(id), !back || hasBackLayer(id) {
            let pad = size * 0.75, total = size + pad * 2, compact = compactAt(size)
            ArtTimeline(motion: motion) { t, still in
                Canvas { ctx, _ in
                    var c = ctx
                    c.translateBy(x: pad, y: pad)
                    drawDecorationLayer(c, id: id, opts: look.decoOpts, tintHex: look.tintHex, size: size, back: back, compact: compact, t: t, still: still)
                }
                .frame(width: total, height: total)
            }
            .frame(width: size, height: size)
            .allowsHitTesting(false)
        }
    }
}

/// The art alone (one layer), for ClAvatar's background (back) and overlay (front).
struct DecorationArt: View {
    let look: CosmeticLook; let size: CGFloat
    var layer: ArtLayer = .back; var motion: ArtMotion = .row
    var body: some View {
        if let d = look.decoration { DecorationLayerView(id: d, look: look, size: size, back: layer == .back, motion: motion) }
    }
}

/// An avatar wearing its decoration: back layer behind, front layer in front (the status dot is cut out of both).
struct DecoratedAvatar: View {
    let id: String; let name: String; let size: CGFloat; let look: CosmeticLook
    var status: ClPresence? = nil
    /// Desktop ProfileAvatarBadge: the MobileStatusGlyph when they are present only on phones.
    var onMobile = false
    var motion: ArtMotion = .card
    /// ui-4: the colour around the avatar (its ring / the card), for the dot's ring.
    var ring: Color = ClDark.Colors.deep
    /// True on the profile views (page / card / own preview): the picture plays. False for picker thumbnails (still).
    var animate = true
    var body: some View {
        ZStack {
            if let d = look.decoration { DecorationLayerView(id: d, look: look, size: size, back: true, motion: motion) }
            ClAvatar(id: id, name: name, size: size, decorate: false).environment(\.avatarAnimates, animate)
            if let d = look.decoration { DecorationLayerView(id: d, look: look, size: size, back: false, motion: motion) }
        }
        .frame(width: size, height: size)
        // ui-4: the presence dot LAST, above the decoration's front layer, ringed in the colour around the avatar.
        .overlay(alignment: .bottomTrailing) { if let status { ClPresenceBadge(avatar: size, status: status, surface: ring, onMobile: onMobile).zIndex(1) } }
        // avatar-rings: the profile preview is the one place with rings (ringed dot, offline ring); lists default to `.noRings`.
        .environment(\.presenceStyle, .ringed)
    }
}

// ── Badges, level, links ────────────────────────────────────────────────────────────────────

let sfIcon: [String: String] = ["anchor": "anchor", "award": "rosette", "badge-check": "checkmark.seal.fill", "bot": "cpu", "bug": "ladybug.fill", "cake": "birthday.cake.fill", "camera": "camera.fill", "code": "chevron.left.forwardslash.chevron.right", "coffee": "cup.and.saucer.fill", "compass": "safari.fill", "cpu": "cpu", "crown": "crown.fill", "feather": "leaf.fill", "flame": "flame.fill", "gamepad-2": "gamecontroller.fill", "gem": "diamond.fill", "ghost": "theatermasks.fill", "gift": "gift.fill", "globe": "globe", "hammer": "hammer.fill", "headphones": "headphones", "heart": "heart.fill", "infinity": "infinity", "key": "key.fill", "leaf": "leaf.fill", "lock": "lock.fill", "medal": "medal.fill", "mic": "mic.fill", "moon": "moon.fill", "music": "music.note", "palette": "paintpalette.fill", "rocket": "paperplane.fill", "shield": "shield.fill", "sparkles": "sparkles", "star": "star.fill", "sun": "sun.max.fill", "terminal": "terminal.fill", "trophy": "trophy.fill", "wrench": "wrench.fill", "zap": "bolt.fill"]
func badgeColor(_ n: String?) -> Color {
    switch n { case "gold": ClDark.Colors.glow; case "red": ClDark.Colors.flash; case "orange": Color(hexLoose: "#FB923C"); case "green": ClDark.Colors.ok; case "cyan": Color(hexLoose: "#22D3EE"); case "blue": Color(hexLoose: "#60A5FA"); case "purple": Color(hexLoose: "#C084FC"); case "pink": Color(hexLoose: "#F472B6"); case "slate": Color(hexLoose: "#94A3B8"); default: ClDark.Colors.lume }
}
struct BadgeChip: View {
    let b: [String: Any]
    var body: some View {
        let c = badgeColor(b["color"] as? String)
        let count = (b["badge_id"] as? String) == "egg-hunter" ? (b["count"] as? Int) : nil
        HStack(spacing: 6) {
            Image(systemName: sfIcon[(b["icon"] as? String) ?? ""] ?? "seal.fill").font(.system(size: 12, weight: .semibold)).foregroundStyle(c)
            ClText(((b["label"] as? String) ?? "") + (count.map { " · \($0)" } ?? ""), Cl.Roles.caption, tone: .secondary, lines: 1)
        }
        .padding(.horizontal, 10).padding(.vertical, 5).background(c.opacity(0.14), in: Capsule()).overlay(Capsule().stroke(c.opacity(0.3), lineWidth: 1))
    }
}
struct LevelBar: View {
    let level: Int; let points: Int
    var body: some View {
        let next: Int? = level >= maxLevel ? nil : pointsForLevel(level + 1)
        let base = level <= 0 ? 0 : pointsForLevel(level)
        let frac = next.map { min(1, max(0, Double(points - base) / Double(max(1, $0 - base)))) } ?? 1
        VStack(alignment: .leading, spacing: 6) {
            HStack { Image(systemName: "sparkles").foregroundStyle(ClDark.Colors.lume); ClText(level > 0 ? "Level \(level)" : "No level yet", Cl.Roles.rowTitle); Spacer(); ClText(next.map { "\(points) of \($0) points" } ?? "Max level", Cl.Roles.monoSm, tone: .tertiary) }
            GeometryReader { g in ZStack(alignment: .leading) { Capsule().fill(ClDark.Colors.deep); Capsule().fill(ClDark.Colors.lume).frame(width: g.size.width * frac) } }.frame(height: 6)
        }.padding(12).background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
    }
}
/// SOC-025: desktop `ProfileLinkIcon` as the nearest SF Symbol per platform (discord = the gamepad, as desktop).
func linkGlyph(_ platform: String) -> String {
    switch platform {
    case "github": return "chevron.left.forwardslash.chevron.right"
    case "twitch": return "tv"
    case "youtube": return "play.rectangle"
    case "instagram": return "camera"
    case "discord": return "gamecontroller"
    case "steam": return "gamecontroller.fill"
    case "x": return "xmark"
    case "tiktok": return "music.note"
    case "reddit": return "bubble.left.and.bubble.right"
    case "spotify": return "dot.radiowaves.left.and.right"
    case "bluesky": return "cloud"
    case "medal": return "medal"
    default: return "globe"
    }
}
struct LinkChips: View {
    let links: [(String, String)]; let steamId: String?
    var body: some View {
        FlowLayoutV2(spacing: 8) {
            if let s = steamId { chip("Steam", "Verified", linkGlyph("steam")) { openExternalLink(steamProfileUrl(s).absoluteString) } }
            ForEach(Array(links.enumerated()), id: \.offset) { _, l in
                chip(linkRules[l.0]?.label ?? l.0, displayHandle(l.0, l.1), linkGlyph(l.0), profileLinkUrl(l.0, l.1).map { u in { openExternalLink(u.absoluteString) } })
            }
        }
    }
    private func chip(_ p: String, _ h: String, _ icon: String, _ tap: (() -> Void)?) -> some View {
        Button { tap?() } label: {
            // member-card lane #2: centred two-line block with real padding; long handles truncate.
            HStack(spacing: 10) { Image(systemName: icon).foregroundStyle(ClDark.Colors.lume); VStack(alignment: .leading, spacing: 2) { ClText(p, Cl.Roles.caption, tone: .tertiary, lines: 1); ClText(h, Cl.Roles.label, lines: 1).truncationMode(.middle) }.frame(maxWidth: 220, alignment: .leading) }
                .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 48).background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).stroke(ClDark.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain).disabled(tap == nil).accessibilityLabel("\(p) \(h)")
    }
}
/// A wrapping row layout (iOS 16 Layout).
struct FlowLayoutV2: Layout {
    var spacing: CGFloat = 8
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxW = proposal.width ?? 320; var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0
        for s in subviews { let sz = s.sizeThatFits(.unspecified); if x + sz.width > maxW && x > 0 { x = 0; y += rowH + spacing; rowH = 0 }; x += sz.width + spacing; rowH = max(rowH, sz.height) }
        return CGSize(width: maxW, height: y + rowH)
    }
    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = b.minX, y = b.minY, rowH: CGFloat = 0
        for s in subviews { let sz = s.sizeThatFits(.unspecified); if x + sz.width > b.maxX && x > b.minX { x = b.minX; y += rowH + spacing; rowH = 0 }; s.place(at: CGPoint(x: x, y: y), proposal: .unspecified); x += sz.width + spacing; rowH = max(rowH, sz.height) }
    }
}

// ── Group photo with pan-and-zoom crop ──────────────────────────────────────────────────────

struct GroupPhotoPicker: View {
    let conversationId: String?; let title: String
    @Binding var pending: Data?
    var onRemove: (() -> Void)? = nil
    /// ui-3 #8: what sits beside the photo (the group name field). No "Add photo" button or caption: the circle is the control.
    var trailing: AnyView? = nil
    @State private var item: PhotosPickerItem?
    @State private var picking = false
    @State private var cropping: UIImage?
    @State private var note: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
        HStack(spacing: 12) {
            // profile-polish A2 (shared picture picker): tap the photo → Upload new… / Remove (no separate Remove link).
            PictureMenu(has: pending != nil && onRemove != nil, what: "photo", onUpload: { KeyboardFocus.resign(); picking = true }, onRemove: { onRemove?() }) {
                ZStack {
                    if let d = pending, let img = UIImage(data: d) { Image(uiImage: img).resizable().scaledToFill() }
                    else if let c = conversationId { ClAvatar(id: c, name: title, size: 72) }
                    else { Circle().fill(ClDark.Colors.surface).overlay(ClIconView(icon: .camera, size: 24, color: ClDark.Colors.faint)) }
                }
                .frame(width: 72, height: 72).clipShape(Circle())
                .overlay(alignment: .bottomTrailing) { Circle().fill(ClDark.Colors.lume).frame(width: 24, height: 24).overlay(ClIconView(icon: .camera, size: 12, color: ClDark.Colors.onLume)) }
            }
            .accessibilityLabel(pending != nil || conversationId != nil ? "Change the group photo" : "Set a group photo")
            if let trailing { trailing.frame(maxWidth: .infinity) }
        }
        if let note { ClText(note, Cl.Roles.caption, tone: .careful) }
        }
        .photosPicker(isPresented: $picking, selection: $item, matching: .images)
        .onChange(of: item) { it in Task {
            guard let it else { return }
            if let d = try? await it.loadTransferable(type: Data.self), let img = UIImage(data: d) { note = nil; cropping = img } else { note = "Unsupported file type. Use JPG, PNG, WEBP, or GIF." }
            item = nil
        } }
        .fullScreenCover(item: Binding(get: { cropping.map { CropItem(image: $0) } }, set: { if $0 == nil { cropping = nil } })) { ci in
            PanZoomCrop(image: ci.image, circle: true, outW: 512, outH: 512, title: "Position the group photo") { data in pending = data; cropping = nil } onCancel: { cropping = nil }
        }
    }
}

/// Drag to pan, pinch to zoom; renders the visible window at the output size (desktop's ImageCropper,
/// Android ImageCrop.kt): title + hint on top, the window as wide as fits with the surround dimmed,
/// Cancel / Use this at the bottom, thumb-reachable.
struct PanZoomCrop: View {
    let image: UIImage; let circle: Bool; let outW: Int; let outH: Int; let title: String
    /// The picked file's own bytes, when this surface keeps animations (desktop `allowAnimated`: avatar, profile
    /// banner, server icon, server banner). A GIF / animated WebP is then cropped frame by frame in the core and
    /// stays an animated WebP; otherwise (group photo, onboarding) it flattens to the first frame, like desktop.
    var animatedSource: Data? = nil
    let onDone: (Data) -> Void; let onCancel: () -> Void
    @State private var animated = false
    @State private var cropping = false
    @State private var progress: Double = 0
    @State private var cropError: String?
    private let animKey = "crop:\(UUID().uuidString)"
    @State private var zoom: CGFloat = 1; @State private var base: CGFloat = 1
    @State private var pan: CGSize = .zero; @State private var panBase: CGSize = .zero
    /// The window's own safe area, read once on appear (never inside `body`: reading UIApplication windows there caused an
    /// AttributeGraph cycle elsewhere, ios-compile-2).
    @State private var windowInsets = EdgeInsets()
    var body: some View {
        // light-server-settings: presented from Server Settings (a page whose scroll view ignores the top safe area), this cover
        // came up with ZERO safe-area insets, so "Position the server banner" sat under the status bar and Cancel / Use this on
        // the home indicator. Pad by whatever the window has that the layout was not given (0 wherever the insets arrive).
        GeometryReader { g in
            stage
                .padding(.top, max(0, windowInsets.top - g.safeAreaInsets.top))
                .padding(.bottom, max(0, windowInsets.bottom - g.safeAreaInsets.bottom))
        }
        .background(ClDark.Colors.abyss.ignoresSafeArea())
        .clIsland()
        .onAppear {
            if let w = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first {
                windowInsets = EdgeInsets(top: w.safeAreaInsets.top, leading: 0, bottom: w.safeAreaInsets.bottom, trailing: 0)
            }
        }
    }

    private var stage: some View {
        VStack(spacing: 0) {
            ClText(title, Cl.Roles.title, align: .center)
            ClText("Drag to move, pinch to zoom." + (animated ? " Animated: every frame is cropped, and it plays below. Anything past 15 seconds is trimmed." : ""), Cl.Roles.caption, tone: .tertiary, align: .center).padding(.top, 4).padding(.bottom, animated || cropError != nil ? 6 : 12)
            if let cropError { ClText(cropError, Cl.Roles.bodySm, tone: .careful, align: .center).padding(.bottom, 6) }
            GeometryReader { g in
                let aspect = CGFloat(outW) / CGFloat(outH)
                let boxW = min(g.size.width - 8, g.size.height * aspect), boxH = boxW / aspect
                let fit = max(boxW / image.size.width, boxH / image.size.height)
                ZStack {
                    if animated {
                        ClAnimatedPicture(key: animKey, still: image, priority: true, maxPx: 1024)
                            .frame(width: image.size.width * fit * zoom, height: image.size.height * fit * zoom)
                            .offset(pan)
                    } else {
                        Image(uiImage: image).resizable()
                            .frame(width: image.size.width * fit * zoom, height: image.size.height * fit * zoom)
                            .offset(pan)
                    }
                    // The surround, dimmed; the window keeps the picture bright.
                    Color.black.opacity(0.55)
                        .mask {
                            Rectangle().overlay {
                                (circle ? AnyShape(Circle()) : AnyShape(RoundedRectangle(cornerRadius: 12))).frame(width: boxW, height: boxH).blendMode(.destinationOut)
                            }.compositingGroup()
                        }
                        .allowsHitTesting(false)
                    (circle ? AnyShape(Circle()) : AnyShape(RoundedRectangle(cornerRadius: 12))).stroke(ClDark.Colors.lume.opacity(0.7), lineWidth: 1.5).frame(width: boxW, height: boxH).allowsHitTesting(false)
                }
                .frame(width: g.size.width, height: g.size.height)
                .clipped()
                .contentShape(Rectangle())
                .gesture(DragGesture().onChanged { v in pan = clamp(CGSize(width: panBase.width + v.translation.width, height: panBase.height + v.translation.height), fit, boxW, boxH) }.onEnded { _ in panBase = pan }
                    .simultaneously(with: MagnificationGesture().onChanged { s in zoom = max(1, min(5, base * s)); pan = clamp(pan, fit, boxW, boxH) }.onEnded { _ in base = zoom; panBase = pan }))
                .accessibilityElement().accessibilityLabel("Crop area. Drag to move, pinch to zoom.")
                .onAppear { boxSize = CGSize(width: boxW, height: boxH); fitScale = fit }
                .onChange(of: g.size) { _ in boxSize = CGSize(width: boxW, height: boxH); fitScale = fit }
            }
            HStack(spacing: 10) {
                ClButton("Cancel", variant: .ghost, fullWidth: true) { if cropping { animatedCropCancel() } else { onCancel() } }
                ClButton(cropping ? "Cropping \(Int(progress * 100))%" : "Use this", enabled: !cropping, loading: cropping, fullWidth: true) { confirm() }
            }
            .padding(.top, 12)
        }
        .padding(16)
        .background(ClDark.Colors.abyss.ignoresSafeArea())
        // light-server-chrome: the stage paints Dark (ClDark) but its title / hint / buttons followed the theme, so in Light the
        // "Position the server banner" title was dark ink on the dark stage and Cancel a cream cap. The whole page is a dark island.
        .clIsland()
        .task(id: animatedSource?.count) {
            guard let d = animatedSource, isAnimatedImage(bytes: d) else { return }
            _ = AnimatedMedia.offer(animKey, d); animated = true
        }
        .task(id: cropping) { while cropping { progress = animatedCropProgress(); try? await Task.sleep(nanoseconds: 150_000_000) } }
        .onDisappear { if cropping { animatedCropCancel() } }
    }
    /// "Use this": an animated pick is cropped in the core (off the main thread); a still renders here.
    private func confirm() {
        guard animated, let src = animatedSource else { onDone(render(fitScale, boxSize.width, boxSize.height)); return }
        let s = fitScale * zoom
        let iw = image.size.width, ih = image.size.height
        let left = iw / 2 + (-boxSize.width / 2 - pan.width) / s, top = ih / 2 + (-boxSize.height / 2 - pan.height) / s
        func f(_ v: CGFloat, _ n: CGFloat) -> Double { Double(min(1, max(0, v / n))) }
        let (x0, y0, x1, y1) = (f(left, iw), f(top, ih), f(left + boxSize.width / s, iw), f(top + boxSize.height / s, ih))
        let (w, h) = (UInt32(outW), UInt32(outH))
        cropping = true; cropError = nil; progress = 0
        Task {
            do {
                let r = try await Task.detached(priority: .userInitiated) { try cropAnimatedImage(bytes: src, x0: x0, y0: y0, x1: x1, y1: y1, outW: w, outH: h) }.value
                cropping = false
                onDone(r.bytes)
            } catch {
                cropping = false
                let m = (error as? ClError).flatMap { e -> String? in if case .Failed(let m) = e { return m } else { return nil } } ?? "Something went wrong cropping that animation."
                if m != "Cancelled" { cropError = m }
            }
        }
    }
    @State private var boxSize: CGSize = .zero
    @State private var fitScale: CGFloat = 1
    private func clamp(_ p: CGSize, _ fit: CGFloat, _ bw: CGFloat, _ bh: CGFloat) -> CGSize {
        let mx = max(0, (image.size.width * fit * zoom - bw) / 2), my = max(0, (image.size.height * fit * zoom - bh) / 2)
        return CGSize(width: min(mx, max(-mx, p.width)), height: min(my, max(-my, p.height)))
    }
    private func render(_ fit: CGFloat, _ bw: CGFloat, _ bh: CGFloat) -> Data {
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1   // the output is outW×outH pixels, not points
        let r = UIGraphicsImageRenderer(size: CGSize(width: outW, height: outH), format: fmt)
        let k = CGFloat(outW) / max(bw, 1)
        let img = r.image { _ in
            let w = image.size.width * fit * zoom * k, h = image.size.height * fit * zoom * k
            image.draw(in: CGRect(x: (CGFloat(outW) - w) / 2 + pan.width * k, y: (CGFloat(outH) - h) / 2 + pan.height * k, width: w, height: h))
        }
        return img.jpegData(compressionQuality: 0.9) ?? Data()
    }
}

/// Desktop `matchTint` (utils/profileTheme.ts): the brighter of the theme's two colours, lifted towards white until its
/// luminance is >= 0.2 — the "match theme" colour decorations and effects take when no hue option is set.
func matchTint(_ primary: String?, _ accent: String?) -> String? {
    func rgb(_ h: String) -> [Double]? {
        guard h.count == 7, h.hasPrefix("#"), let v = UInt32(h.dropFirst(), radix: 16) else { return nil }
        return [Double((v >> 16) & 255), Double((v >> 8) & 255), Double(v & 255)]
    }
    func lum(_ c: [Double]) -> Double {
        let l = c.map { (x: Double) -> Double in let v = x / 255; return v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    }
    guard let p = primary.flatMap(rgb), let a = accent.flatMap(rgb) else { return nil }
    var c = lum(a) >= lum(p) ? a : p
    var t = 0.1
    while lum(c) < 0.2 && t <= 1 { let k = t; c = c.map { ($0 + (255 - $0) * k).rounded() }; t += 0.1 }
    return String(format: "#%02x%02x%02x", Int(c[0]), Int(c[1]), Int(c[2]))
}
