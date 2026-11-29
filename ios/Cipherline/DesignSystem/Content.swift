import SwiftUI
import UIKit

// MARK: - Avatar

/// Desktop's `userColor` hash, byte-identical: `(hash * 31 + charCode) | 0` over UTF-16 units.
func avatarColor(_ id: String) -> Color {
    var h: Int32 = 0
    for u in id.utf16 { h = h &* 31 &+ Int32(u) }
    let idx = Int(abs(Int64(h)) % Int64(Cl.avatarPalette.count))
    return Cl.avatarPalette[idx]
}

func initialsFor(_ name: String) -> String {
    let words = name.split(whereSeparator: { $0.isWhitespace })
    switch words.count {
    case 0: return ""
    case 1: return String(words[0].prefix(2)).uppercased()
    default: return (String(words[0].prefix(1)) + String(words[1].prefix(1))).uppercased()
    }
}

/// THE one mapping from a presence string (`online` / `away` / `dnd` / `offline`, as the core and server send it) to the dot.
/// Every presence dot goes through this and `ClStatusDot` / `ClPresenceBadge`; anything unknown (an "invisible", nothing) is
/// offline, as desktop's `normalizeStatus` does. Twin of Android `clPresenceOf`.
func clPresenceOf(_ s: String?) -> ClPresence {
    switch s { case "online": return .online; case "away": return .away; case "dnd": return .dnd; default: return .offline }
}

enum ClPresence {
    case online, away, dnd, offline
    /// The THEME's dot colour (desktop `statusDotColor`: `--cl-ok-dot` / `--cl-idle-dot` / `--cl-dnd-dot` / `--cl-offline-dot`,
    /// darker shades in Light so a dot on white clears 3:1).
    var color: Color {
        switch self {
        case .online: Cl.Status.online
        case .away: Cl.Status.away
        case .dnd: Cl.Status.dnd
        case .offline: Cl.Status.offline
        }
    }
    /// The dot colour of where it sits: the island palette (Dark / HC dark) inside a dark island, else the theme.
    func color(island: Bool) -> Color {
        let e = ClTheme.here(island: island).ext
        switch self {
        case .online: return e.okDot
        case .away: return e.idleDot
        case .dnd: return e.dndDot
        case .offline: return e.offlineDot
        }
    }
    /// The wire value (`online` / `away` / `dnd` / `offline`).
    var key: String {
        switch self { case .online: "online"; case .away: "away"; case .dnd: "dnd"; case .offline: "offline" }
    }
    /// Desktop `STATUS_CONFIG` labels (StatusShape.swift).
    var label: String { clStatusLabelOf(key) }
    /// Desktop `statusShape` (StatusShape.swift).
    var shape: ClStatusShape { clStatusShapeOf(key) }
}

/// calls-3 (#6): avatar decorations can be switched off for a subtree (the call page: no decoration rings in calls).
private struct AvatarDecorationsKey: EnvironmentKey { static let defaultValue = true }
extension EnvironmentValues {
    var avatarDecorations: Bool {
        get { self[AvatarDecorationsKey.self] }
        set { self[AvatarDecorationsKey.self] = newValue }
    }
}

/// sheets-avatars (owner 2026-11-20, "in a chat view I don't want to see the animated gif profile"): an animated profile picture
/// can be held to its still first frame for a subtree — the message list sets it off; profiles, member / friends / DM lists keep
/// playing. Off = `ClAnimatedPicture(allowed: false)`: no frames are ever decoded for these avatars.
private struct AvatarAnimatesKey: EnvironmentKey { static let defaultValue = avatarAnimatesByDefault() }
extension EnvironmentValues {
    var avatarAnimates: Bool {
        get { self[AvatarAnimatesKey.self] }
        set { self[AvatarAnimatesKey.self] = newValue }
    }
}

extension View {
    /// The chat-message context for avatars: a still picture and no decoration ring (owner 2026-11-20). (Lists have no
    /// decoration either since avatar-rings: `ClPresenceStyle.noRings` is the default; only profile previews are `.ringed`.)
    func clChatAvatarContext() -> some View { environment(\.avatarAnimates, false).environment(\.avatarDecorations, false) }
}

/// `ClAvatar` — initials on the palette colour, the self ring, and a presence dot (online pings).
struct ClAvatar: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    let id: String
    let name: String
    var size: CGFloat = Cl.AvatarSizes.md
    var status: ClPresence? = nil
    var isSelf = false
    /// The ring behind the presence dot; nil = the panel colour of where it sits (Dark's inside a dark island).
    var surface: Color? = nil
    /// Draw this person's avatar decoration (off inside `DecoratedAvatar`, which draws its own).
    var decorate = true
    /// Desktop `MobileStatusGlyph`: a phone instead of the dot when they are on mobile (never for offline).
    var onMobile = false
    /// Desktop `GameControllerIcon` (SOC-068): a controller while they are playing something (never for offline).
    var playing = false
    @Environment(\.avatars) private var avatars
    /// calls-3 (#6): off inside a call (`.environment(\.avatarDecorations, false)` on the call page).
    @Environment(\.avatarDecorations) private var decorationsOn
    /// sheets-avatars: off in the message list (the still first frame only).
    @Environment(\.avatarAnimates) private var animates
    /// avatar-rings: decorations only where the subtree is `.ringed` (profile previews); lists are ring-free.
    @Environment(\.presenceStyle) private var ringStyle
    @ObservedObject private var decor = AvatarDecorStore.shared
    @State private var picture: UIImage?

    var body: some View {
        let fs = (size * 0.35).rounded()
        ZStack {
            Circle().fill(avatarColor(id))
            // Their profile picture when they have one, else initials (desktop's Avatar).
            if let img = picture ?? avatars?.cached(id) {
                ClAnimatedPicture(key: "avatar:\(id)", still: img, allowed: animates, maxPx: min(256, size * 3)).frame(width: size, height: size).clipShape(Circle())
            } else {
                Text(initialsFor(name)).font(.custom("Nunito-ExtraBold", fixedSize: fs)).foregroundStyle(ClDark.Colors.abyss).lineLimit(1).minimumScaleFactor(0.6).padding(.horizontal, size * 0.08)
            }
        }
        .frame(width: size, height: size)
        .background { if decorate, decorationsOn, ringStyle.decorations, size >= 28, let l = decor.look(id) { DecorationArt(look: l, size: size, layer: .back) } }
        .overlay { if decorate, decorationsOn, ringStyle.decorations, size >= 28, let l = decor.look(id) { DecorationArt(look: l, size: size, layer: .front) } }
        .task(id: "\(id)#\(avatars?.generation ?? -1)") { if let avatars { picture = await avatars.load(id) } }
        .overlay { if isSelf { Circle().strokeBorder(clK.colorsLume, lineWidth: 2).padding(-3) } }
        .overlay(alignment: .bottomTrailing) {
            if let status { ClPresenceBadge(avatar: size, status: status, surface: surface ?? clK.colorsDeep, onMobile: onMobile, playing: playing) }
        }
        .accessibilityElement()
        .accessibilityLabel(isSelf ? "\(name), you" : name)
    }
}

/// `ClPresenceStyle` (StatusShape.swift) for a subtree; default ring-free.
private struct PresenceStyleKey: EnvironmentKey { static let defaultValue = ClPresenceStyle.default }
extension EnvironmentValues {
    var presenceStyle: ClPresenceStyle {
        get { self[PresenceStyleKey.self] }
        set { self[PresenceStyleKey.self] = newValue }
    }
}

/// The presence dot (or phone / controller glyph) for an avatar of `avatar` points, ringed in `surface`; place it in the
/// avatar's bottom-trailing corner. ui-4 (twin of Android `ClPresenceBadge`): split out so `DecoratedAvatar` draws it
/// LAST, above a decoration's front layer. On mobile it is desktop's `MobileStatusGlyph` and the ring becomes a pill around it.
struct ClPresenceBadge: View {
    let avatar: CGFloat
    let status: ClPresence
    /// nil = the panel colour of where it sits (Dark's inside a dark island, e.g. a profile card).
    var surface: Color? = nil
    var onMobile = false
    var playing = false
    @Environment(\.clIsland) private var island
    @Environment(\.presenceStyle) private var style
    var body: some View {
        if status == .offline && !style.showOffline { EmptyView() } else { badge }
    }
    private var badge: some View {
        let surface = self.surface ?? ClTheme.here(island: island).tokens.colorsDeep
        let dot: CGFloat = avatar < 30 ? 8 : avatar >= 56 ? 16 : Cl.Geometry.PresenceDot.size
        let fullRing: CGFloat = avatar < 30 ? 2 : Cl.Geometry.PresenceDot.ring
        let ring: CGFloat = style.halo ? fullRing : 0
        let mobile = onMobile && !playing && status != .offline
        let g = ClMobileGlyphGeometry.of(dot)
        let w = (mobile ? g.w : dot) + ring * 2, h = (mobile ? g.h : dot) + ring * 2
        // Without the halo the dot keeps its place: the ring's width moves into the offset.
        let off: CGFloat = (avatar < 30 ? 1 : 2) - (style.halo ? 0 : fullRing)
        return ZStack {
            if style.halo { Capsule().fill(surface) }
            if status == .online && !mobile && style.halo { PresencePing(host: w) }
            if playing && status != .offline { ClIconView(icon: .gamepad, size: dot + 3, color: status.color(island: island)) }
            else if mobile { ClMobileGlyph(status: status, size: dot) }
            // The ring around the dot and the solid disc under its cut-outs are the same colour (desktop `--status-backing`).
            else { ClStatusDot(status: status, size: dot, backing: surface) }
        }
        .frame(width: w, height: h)
        .offset(x: off, y: off)
    }
}

/// Desktop `MobileStatusGlyph` (components/MobileStatusGlyph.tsx) for a dot of `size`: a small phone filled with the status colour
/// (the theme's dot colour) with a dark screen (`rgba(10, 15, 28, 0.78)`), a little narrower and taller than the dot.
struct ClMobileGlyph: View {
    let status: ClPresence
    let size: CGFloat
    @Environment(\.clIsland) private var island
    var body: some View {
        let g = ClMobileGlyphGeometry.of(size)
        ZStack(alignment: .top) {
            RoundedRectangle(cornerRadius: g.radius).fill(status.color(island: island))
            RoundedRectangle(cornerRadius: g.screenRadius).fill(Color(.sRGB, red: 10 / 255, green: 15 / 255, blue: 28 / 255, opacity: 0.78))
                .frame(width: g.w - 2 * g.inset, height: g.h - 2 * g.inset - g.chin).padding(.top, g.inset)
        }
        .frame(width: g.w, height: g.h)
        .accessibilityLabel("\(status.label) — on mobile")
    }
}

/// The bare status dot, desktop `StatusDot` / `statusDotFill` (utils/userStatusModel.ts, 2f858c195 + 38dad3378) at any size,
/// twin of Android `ClStatusDot`. Every status has its own SHAPE so presence never relies on colour alone (desktop shows them to
/// everyone, not a setting): online = filled dot, idle = crescent (a disc bitten out of its top right), dnd = a minus bar in the
/// theme's `dot-hole` colour (black on Dark, white on Light), offline = ring. The bite and the ring's hole are NOT transparent:
/// they show a solid `backing` disc, the surface the avatar sits on (desktop `--status-backing`, `--cl-deep` when nothing is
/// set), never the avatar picture under the dot.
struct ClStatusDot: View {
    let status: ClPresence
    let size: CGFloat
    /// nil = the panel colour of where it sits (desktop's `--cl-deep` default; Dark's inside a dark island).
    var backing: Color? = nil
    @Environment(\.clIsland) private var island
    var body: some View {
        let pal = ClTheme.here(island: island)
        let color = status.color(island: island)
        let back = backing ?? pal.tokens.colorsDeep
        let g = ClStatusDotGeometry.self
        ZStack {
            if status.shape != .crescent { Circle().fill(color) }
            switch status.shape {
            case .dot: EmptyView()
            case .crescent:
                // Backing, then the dot with the bite cut OUT of its path (painting the bite over a full dot, or an even-odd path, left the
                // dot's anti-aliased rim as a hairline around the bite). ios-120-all: a path subtraction, not a destination-out MASK: the mask +
                // compositing group was an offscreen pass per idle avatar on every frame a list scrolled or a page slid.
                Circle().fill(back)
                CrescentShape().fill(color)
            case .minus:
                Rectangle().fill(pal.ext.dotHole).frame(width: size * g.minusW, height: size * g.minusH)
            case .ring:
                Circle().fill(back).frame(width: size * g.ringHole, height: size * g.ringHole)
            }
        }
        .frame(width: size, height: size)
        // ios-120-all: no `.clipShape(Circle())` any more: every part is drawn inside the dot already (the crescent is the dot's own path
        // minus the bite; the minus bar and ring hole are well inside), and a shape clip per avatar is another per-frame mask.
        .accessibilityHidden(true)
    }
}

/// The idle crescent: the dot's circle minus the bite circle (`ClStatusDotGeometry`), one filled path.
private struct CrescentShape: Shape {
    func path(in r: CGRect) -> Path {
        let g = ClStatusDotGeometry.self
        let size = min(r.width, r.height)
        let dot = CGPath(ellipseIn: CGRect(x: r.midX - size / 2, y: r.midY - size / 2, width: size, height: size), transform: nil)
        let d = size * g.biteR
        let c = CGPoint(x: r.midX + size / 2 * g.biteDX, y: r.midY + size / 2 * g.biteDY)
        let bite = CGPath(ellipseIn: CGRect(x: c.x - d / 2, y: c.y - d / 2, width: d, height: d), transform: nil)
        return Path(dot.subtracting(bite))
    }
}

/// The profile card's presence line (desktop `ProfilePresence`): a 7 pt shaped dot on `backing` (`.pcd-status-dot`,
/// `--status-backing: var(--pcd-ring)`), the bold label in the status colour and "· on mobile"; `lastSeen` replaces it all.
struct ClPresenceLine: View {
    let status: ClPresence
    var onMobile = false
    var lastSeen: String? = nil
    var backing: Color? = nil
    @Environment(\.clIsland) private var island
    var body: some View {
        if let lastSeen {
            ClText(lastSeen, Cl.Roles.caption, tone: .secondary)
        } else {
            HStack(spacing: 6) {
                ClStatusDot(status: status, size: 7, backing: backing)   // profile surfaces only: they keep their rings
                ClText(status.label, Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: Cl.Roles.caption.size, lineHeight: Cl.Roles.caption.lineHeight, tracking: 0), color: status.color(island: island))
                if onMobile && status != .offline { ClText("· on mobile", Cl.Roles.caption, tone: .secondary) }
            }
        }
    }
}

private struct PresencePing: View {
    let host: CGFloat
    @ClReduceMotion private var reduceMotion
    @AmbientActive private var ambient
    @State private var progress = 0.0
    var body: some View {
        if !(reduceMotion || ClStill.on) {
            // Bounded: three pings each time the avatar appears / its page is uncovered, then still (Ambient.swift).
            // Was a per-frame TimelineView on EVERY online avatar, forever.
            PingRing(progress: progress).frame(width: host, height: host)
                .onAppear { run(ambient) }
                .onChange(of: ambient) { run($0) }
        }
    }

    private func run(_ on: Bool) {
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) { progress = 0 }
        guard on else { return }
        DispatchQueue.main.async { withAnimation(.linear(duration: Double(Cl.Timings.ping) / 1000).repeatCount(3, autoreverses: false)) { progress = 1 } }
    }
}

/// The ring at `progress` 0...1 of one ping cycle (animatable, so the loop is driven by an implicit animation).
private struct PingRing: View, Animatable {
    var progress: Double
    var animatableData: Double { get { progress } set { progress = newValue } }
    var body: some View {
        let t = progress / 0.7
        if progress > 0, t < 1 {
            let e = 1 - (1 - t) * (1 - t)
            let s = 1 + (e * 7 * 2) / Double(Cl.Geometry.PresenceDot.size + Cl.Geometry.PresenceDot.ring * 2)
            Circle().fill(Color(.sRGB, red: 74 / 255, green: 222 / 255, blue: 128 / 255, opacity: 0.45))
                .scaleEffect(s).opacity(1 - e)
        }
    }
}

// MARK: - Badges, chips, labels

enum ClBadgeTone {
    case mention, unread, warm, accent
    var fill: Color { switch self { case .mention, .unread: Cl.Colors.flash; case .warm: Cl.Colors.glow; case .accent: Cl.Colors.lume } }
    var label: Color { switch self { case .mention, .unread: Cl.Colors.onFlash; case .warm: Cl.Colors.onGlow; case .accent: Cl.Colors.onLume } }
}

struct ClBadge: View {
    let count: Int
    var tone: ClBadgeTone = .unread
    var max = 99
    var dot = false
    var body: some View {
        if dot {
            Circle().fill(tone.fill).frame(width: 8, height: 8)
        } else if count > 0 {
            // The number rolls when it changes.
            ClText(count > max ? "\(max)+" : "\(count)", Cl.Roles.badge, color: tone.label)
                .contentTransition(.numericText())
                .padding(.horizontal, Cl.Controls.Badge.paddingH)
                .frame(minWidth: Cl.Controls.Badge.minWidth, minHeight: Cl.Controls.Badge.height)
                .background(tone.fill, in: Capsule())
                .animation(.cl(Cl.Easings.decelerate, Cl.Timings.viewEnter), value: count)
        }
    }
}

enum ClChipTone { case neutral, accent, careful, warm, ok }

private func rgba(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> Color { Color(.sRGB, red: r / 255, green: g / 255, blue: b / 255, opacity: a) }

struct ClChip: View {
    let label: String
    var tone: ClChipTone = .neutral
    var icon: ClIcon? = nil
    var body: some View {
        let (fill, border, fg): (Color, Color, Color) = {
            switch tone {
            case .neutral: return (Cl.Colors.bright.opacity(0.04), Cl.Colors.border, Cl.Colors.muted)
            case .accent: return (Cl.Colors.lumeTint, rgba(37, 224, 200, 0.30), Cl.Colors.lume)
            case .careful: return (Cl.Colors.flashTint, rgba(255, 107, 94, 0.30), Cl.Colors.flash)
            case .warm: return (rgba(255, 201, 77, 0.12), rgba(255, 201, 77, 0.30), Cl.Colors.glow)
            case .ok: return (rgba(74, 222, 128, 0.12), rgba(74, 222, 128, 0.30), Cl.Colors.ok)
            }
        }()
        HStack(spacing: Cl.Spacing.xs + 2) {
            if let icon { ClIconView(icon: icon, size: 13, color: fg) }
            ClText(label, Cl.Roles.chip, color: fg, uppercase: true)
        }
        .padding(.horizontal, 13).padding(.vertical, 5)
        .background(fill, in: Capsule())
        .overlay(Capsule().strokeBorder(border, lineWidth: Cl.Borders.hairlineWidth))
    }
}

struct ClSectionLabel: View {
    let text: String
    var tone: ClTone = .tertiary
    var padded = true
    var body: some View {
        ClText(text, Cl.Roles.sectionLabel, tone: tone, uppercase: true)
            .padding(.horizontal, padded ? 16 : 0).padding(.top, padded ? 12 : 0).padding(.bottom, padded ? 4 : 0)
            .accessibilityAddTraits(.isHeader)
    }
}

struct ClDivider: View {
    var label: String? = nil
    var body: some View {
        if let label {
            HStack(spacing: Cl.Spacing.md) {
                Rectangle().fill(Cl.Colors.border).frame(height: Cl.Borders.hairlineWidth)
                ClText(label, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).fixedSize()
                Rectangle().fill(Cl.Colors.border).frame(height: Cl.Borders.hairlineWidth)
            }.padding(.vertical, Cl.Spacing.sm)
        } else {
            Rectangle().fill(Cl.Colors.border).frame(height: Cl.Borders.hairlineWidth)
        }
    }
}

// MARK: - Rows, empty states, bars

struct ClListRow<Leading: View>: View {
    let title: String
    var subtitle: String? = nil
    var meta: String? = nil
    var badge = 0
    var displayTitle = false
    var active = false
    var compact = false
    var dim = false
    var destructive = false
    var chevron: Bool? = nil
    var onTap: (() -> Void)? = nil
    @ViewBuilder var leading: () -> Leading

    var body: some View {
        let g = Cl.Geometry.Row.self
        let titleTone: ClTone = destructive ? .careful : dim ? .secondary : .body
        HStack(spacing: g.gap) {
            leading()
            VStack(alignment: .leading, spacing: 2) {
                ClText(title, displayTitle ? Cl.Roles.rowTitleDisplay : Cl.Roles.rowTitle, tone: titleTone, lines: 1)
                if let subtitle { ClText(subtitle, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if meta != nil || badge > 0 {
                VStack(alignment: .trailing, spacing: 4) {
                    if let meta { ClText(meta, Cl.Roles.rowMeta, tone: .tertiary) }
                    if badge > 0 { ClBadge(count: badge) }
                }
            }
            if chevron ?? (onTap != nil) { ClIconView(icon: .chevronRight, size: 18, color: Cl.Colors.faint) }
        }
        .padding(.horizontal, g.paddingH)
        .padding(.vertical, compact ? g.paddingVCompact : g.paddingV)
        .frame(minHeight: compact ? g.minHeightCompact : g.minHeight)
        .background(active ? Cl.Colors.surface : .clear, in: RoundedRectangle(cornerRadius: Cl.Radii.row, style: .continuous))
        .overlay(alignment: .leading) {
            if active { Capsule().fill(Cl.Colors.lume).frame(width: g.ActiveBar.width, height: g.ActiveBar.height).offset(x: g.ActiveBar.left) }
        }
        .contentShape(Rectangle())
        .onTapGesture { onTap?() }
    }
}

extension ClListRow where Leading == EmptyView {
    init(title: String, subtitle: String? = nil, meta: String? = nil, badge: Int = 0, displayTitle: Bool = false, compact: Bool = false, destructive: Bool = false, chevron: Bool? = nil, onTap: (() -> Void)? = nil) {
        self.init(title: title, subtitle: subtitle, meta: meta, badge: badge, displayTitle: displayTitle, compact: compact, destructive: destructive, chevron: chevron, onTap: onTap) { EmptyView() }
    }
}

struct ClEmptyState<Action: View>: View {
    let title: String
    var body_: String? = nil
    @ViewBuilder var action: () -> Action
    var body: some View {
        VStack(spacing: 0) {
            ClText(title, Cl.Roles.emptyTitle, align: .center).accessibilityAddTraits(.isHeader)
            if let body_ { ClText(body_, Cl.Roles.caption, tone: .tertiary, align: .center).frame(maxWidth: 320).padding(.top, 6) }
            action().padding(.top, Cl.Spacing.lg)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, Cl.Spacing.xxl).padding(.vertical, 40)
    }
}

struct ClTopBar<Right: View>: View {
    let title: String
    var subtitle: String? = nil
    var onBack: (() -> Void)? = nil
    /// ui-3 #11: a tappable title (a channel's title shows its topic). Additive; nil = not tappable.
    var onTitleTap: (() -> Void)? = nil
    /// ios-chrome-pass D: a small `chevron.right` right after the title says "tapping this opens a panel" (DM → profile panel,
    /// group → details). Same look as Android. `titleTapHint` is VoiceOver's hint for the title button.
    var titleChevron = false
    var titleTapHint: String? = nil
    /// dm-status: a picture before the title (a DM's avatar with its presence badge, a group's picture), INSIDE the title's
    /// tap target so avatar + name + chevron are one control. `titleStatus` is spoken with the title ("chrb, Online, opens profile").
    var titleLeading: AnyView? = nil
    var titleStatus: String? = nil
    /// desktop-gaps: small chips right after the title (a channel's "18+" / slowmode). Additive; nil = none.
    var titleTrailing: AnyView? = nil
    @ViewBuilder var right: () -> Right
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                if let onBack { ClIconButton(icon: .back, label: "Back", action: onBack) }
                HStack(spacing: 8) {
                    if let titleLeading { titleLeading }
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 4) {
                            ClText(title, Cl.Roles.topBarTitle, lines: 1).accessibilityAddTraits(.isHeader)
                            if titleChevron {
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(Cl.Colors.muted)
                                    .layoutPriority(1)
                                    .accessibilityHidden(true)
                            }
                            if let titleTrailing { titleTrailing.layoutPriority(1) }
                        }
                        if let subtitle { ClText(subtitle, Cl.Roles.spaceSub, tone: .tertiary, lines: 2) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.leading, onBack == nil ? 8 : 0)
                // The whole title block (full free width, at least 44 pt high) is the tap target, not just the glyphs.
                .frame(maxWidth: .infinity, minHeight: onTitleTap != nil ? 44 : nil, alignment: .leading)
                .contentShape(Rectangle())
                .onTapGesture { onTitleTap?() }
                .allowsHitTesting(onTitleTap != nil)
                .modifier(TitleTapA11y(title: titleStatus.map { "\(title), \($0)" } ?? title, subtitle: subtitle, hint: titleTapHint, action: onTitleTap))
                right()
            }
            .padding(.leading, 6).padding(.trailing, 8).padding(.vertical, 10)
            .frame(minHeight: Cl.Geometry.TopBar.minHeight)
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
        }
        .background(Cl.Colors.abyss)
    }
}

/// A tappable top-bar title with a hint reads as ONE button to VoiceOver: label "<title>, opens profile", value = the subtitle.
private struct TitleTapA11y: ViewModifier {
    let title: String
    let subtitle: String?
    let hint: String?
    let action: (() -> Void)?
    func body(content: Content) -> some View {
        if let hint, let action {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(title), \(hint)")
                .accessibilityValue(subtitle ?? "")
                .accessibilityAddTraits([.isButton, .isHeader])
                .accessibilityAction { action() }
        } else {
            content
        }
    }
}

// MARK: - Fields

/// `ClInput` — label, 13-radius field, helper/error/note; focus turns lume and inhales a glow.
struct ClInput: View {
    // call-popups-dark: inside a dark island (a call and what opens from it) this paints with the island palette, else the theme.
    @Environment(\.clIsland) private var clIslandHere
    private var clK: ClTokenColors { ClTheme.here(island: clIslandHere).tokens }

    @Binding var text: String
    var label: String? = nil
    var placeholder: String? = nil
    var helper: String? = nil
    var error: String? = nil
    var note: String? = nil
    var secure = false
    var enabled = true
    var keyboard: UIKeyboardType = .default
    /// Codes, usernames, links: no autocorrect, no auto-capitalisation (also implied by a non-default
    /// keyboard and by secure fields).
    var plain = false
    /// Optional AutoFill hint. The Register page passes `.oneTimeCode` on its two password fields: left to its heuristics, iOS puts
    /// a "Use Strong Password?" sheet over the form on first focus and the characters typed while it settles are lost (ios-compile).
    var contentType: UITextContentType? = nil
    /// Take focus (keyboard up) when the field appears (srv-settings: the in-place rename).
    var autoFocus = false
    @FocusState private var textFocused: Bool
    @State private var secureFocused = false
    @State private var revealed = false
    private var focused: Bool { textFocused || secureFocused }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Cl.Controls.Input.radius, style: .continuous)
        let r = Cl.Roles.fieldInput
        VStack(alignment: .leading, spacing: 6) {
            if let label { ClText(label, Cl.Roles.fieldLabel, tone: error != nil ? .careful : focused ? .accent : .secondary) }
            HStack(spacing: 0) {
                ZStack(alignment: .leading) {
                    if text.isEmpty, let placeholder { ClText(placeholder, r, tone: .tertiary, lines: 1) }
                    Group {
                        if secure && !revealed { ClSecureEntry(text: $text, focused: $secureFocused, fontName: r.postScriptName, fontSize: r.size, label: label ?? placeholder ?? "", contentType: contentType).frame(maxWidth: .infinity, alignment: .leading) } else { TextField("", text: $text) }
                    }
                    .clFont(r)
                    .foregroundStyle(clK.colorsText)
                    .tint(clK.colorsLume)
                    .textContentType(contentType)
                    .keyboardType(keyboard)
                    .autocorrectionDisabled(plain || secure || keyboard != .default)
                    .textInputAutocapitalization(plain || secure || keyboard != .default ? .never : .sentences)
                    .focused($textFocused)
                    .disabled(!enabled)
                    // The visible label / placeholder is drawn by us, so give the field its name for VoiceOver.
                    .accessibilityLabel(label ?? placeholder ?? "")
                }
                .padding(.vertical, Cl.Controls.Input.paddingV)
                if secure {
                    ClIconButton(icon: revealed ? .hide : .reveal, label: revealed ? "Hide" : "Show") { revealed.toggle() }.scaleEffect(0.82)
                }
            }
            .padding(.leading, Cl.Controls.Input.paddingH).padding(.trailing, Cl.Spacing.xs)
            .frame(minHeight: Cl.Controls.minTouchTargetCompact)
            .background(clK.colorsSurface, in: shape)
            .overlay(shape.strokeBorder(error != nil ? clK.colorsFlash : focused ? clK.colorsLume : clK.colorsBorder, lineWidth: Cl.Borders.hairlineWidth))
            .shadow(color: clK.glowLumeSoft.opacity(focused ? 1 : 0), radius: focused ? 7 : 0)   // ios-120-all: no shadow pass while unfocused
            .animation(.cl(Cl.Easings.decelerate, Cl.Timings.focusIn), value: focused)
            if let m = error ?? note ?? helper { ClText(m, Cl.Roles.fieldNote, tone: error != nil ? .careful : note != nil ? .accent : .tertiary) }
        }
        .opacity(enabled ? 1 : 0.6)
        .onAppear { if autoFocus { DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { textFocused = true } } }
    }
}

/// `ClSearchField` — 44 pt, glyph inset 13, lume border + glow on focus.
struct ClSearchField: View {
    @Binding var text: String
    let placeholder: String
    var onTap: (() -> Void)? = nil
    /// dm-status (friend pickers): an "×" that clears the query (desktop ClSearch's clear). Opt-in; other search fields unchanged.
    var clearable = false
    @FocusState private var focused: Bool
    var body: some View {
        let g = Cl.Geometry.Search.self
        let showClear = clearable && onTap == nil && !text.isEmpty
        let shape = RoundedRectangle(cornerRadius: Cl.Radii.search, style: .continuous)
        let r = Cl.Roles.search
        ZStack(alignment: .leading) {
            ClIconView(icon: .search, size: 16, color: Cl.Colors.faint).padding(.leading, g.iconInset - 1.5).accessibilityHidden(true)
            ZStack(alignment: .leading) {
                if text.isEmpty { ClText(placeholder, r, tone: .secondary, lines: 1).accessibilityHidden(onTap == nil) }
                if onTap == nil {
                    TextField("", text: $text).clFont(r)
                        .foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume).focused($focused)
                        .accessibilityLabel(placeholder)   // the visible placeholder is ours, so the field had no name for VoiceOver
                }
            }
            .padding(.leading, g.paddingLeft - 1.5).padding(.trailing, showClear ? 44 : 14)
        }
        .frame(maxWidth: .infinity, minHeight: g.minHeight, alignment: .leading)
        .overlay(alignment: .trailing) {
            if showClear { ClIconButton(icon: .close, label: "Clear search") { text = "" } }
        }
        .background(Cl.Colors.surface, in: shape)
        .overlay(shape.strokeBorder(focused ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 1.5))
        .shadow(color: Cl.Glow.lumeSoft.opacity(focused ? 1 : 0), radius: focused ? 7 : 0)   // ios-120-all: no shadow pass while unfocused
        .contentShape(shape)
        .onTapGesture { onTap?() }
        // A search field that only opens search (onTap) is a button to VoiceOver.
        .accessibilityAddTraits(onTap != nil ? .isButton : [])
    }
}


/// A UIKit secure text field behind `ClInput(secure:)`. SwiftUI's `SecureField` kept only the LAST character of a password typed
/// at human speed on the Register page (iOS clears a secure field's existing text when it re-gains focus, and that page
/// re-renders on every keystroke). Edits are applied by hand in `shouldChangeCharactersIn`, which iOS's clear-on-refocus
/// cannot touch. (ios-compile, measured on the simulator.)
struct ClSecureEntry: UIViewRepresentable {
    @Binding var text: String
    @Binding var focused: Bool
    let fontName: String
    let fontSize: CGFloat
    let label: String
    var contentType: UITextContentType? = nil

    func makeUIView(context: Context) -> UITextField {
        let f = UITextField()
        f.isSecureTextEntry = true
        f.clearsOnBeginEditing = false
        f.autocorrectionType = .no
        f.autocapitalizationType = .none
        f.spellCheckingType = .no
        f.smartDashesType = .no; f.smartQuotesType = .no
        f.textContentType = contentType
        f.returnKeyType = .done
        f.textColor = UIColor(Cl.Colors.text)
        f.tintColor = UIColor(Cl.Colors.lume)
        f.font = UIFont(name: fontName, size: fontSize) ?? .systemFont(ofSize: fontSize)
        f.accessibilityLabel = label
        f.delegate = context.coordinator
        f.setContentHuggingPriority(.defaultLow, for: .horizontal)
        // A long password must not widen the page: let SwiftUI shrink the field to the proposed width (round-6 B: 27 chars pushed the Register page ~20 pt off-screen).
        f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        f.addTarget(context.coordinator, action: #selector(Coordinator.changed(_:)), for: .editingChanged)
        return f
    }

    func updateUIView(_ f: UITextField, context: Context) {
        context.coordinator.parent = self
        if f.text != text { f.text = text }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, UITextFieldDelegate {
        var parent: ClSecureEntry
        init(_ p: ClSecureEntry) { parent = p }
        func textFieldDidBeginEditing(_ f: UITextField) { DispatchQueue.main.async { self.parent.focused = true } }
        func textFieldDidEndEditing(_ f: UITextField) { DispatchQueue.main.async { self.parent.focused = false } }
        func textFieldShouldReturn(_ f: UITextField) -> Bool { f.resignFirstResponder(); return true }
        func textField(_ f: UITextField, shouldChangeCharactersIn range: NSRange, replacementString string: String) -> Bool {
            // iOS clears a secure field's text when it re-gains focus: the first character typed then REPLACES everything
            // (range = the whole old text). Treat that as an append to what the user already typed, applied by hand.
            let cur = f.text ?? ""
            let n = cur.utf16.count
            if n > 1, range.location == 0, range.length == n, string.utf16.count == 1 {
                let new = cur + string
                f.text = new
                parent.text = new
                return false
            }
            return true
        }
        @objc func changed(_ f: UITextField) { if parent.text != (f.text ?? "") { parent.text = f.text ?? "" } }
    }
}
