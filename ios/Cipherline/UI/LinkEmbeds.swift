import SwiftUI
import WebKit
import AVKit
import UniformTypeIdentifiers

// Link embeds (desktop 2026-11-23, monorepo staging-int-2026-11-23-s @ ece717be4: components/embeds/*,
// styles/sender-embeds.css, link-embeds.css, post-embeds.css; docs/plans/embeds.md §10 owner look). Android twin: LinkEmbeds.kt.
//
// Everything a SENDER-built card shows came from the encrypted message and was validated by the core
// (cl_sync::link_embeds, the desktop sanitizeLinkEmbeds rules) against the links THIS reader found in the text. Drawing
// contacts nobody but Cipherline's own storage (the picture: inline, or the encrypted attachment). Text is plain text.
// Videos / players reach their provider only after the user presses play: video files are pulled THROUGH THE CORE
// (AVAssetResourceLoader on a clmedia:// handle; guarded client), players run in a WKWebView whose URL the core builds.

/// Settings → Appearance → Link previews → "Compact embeds" (desktop embedPrefs; this device only).
final class EmbedPrefs: ObservableObject {
    static let shared = EmbedPrefs()
    @Published private(set) var compact = Core.shared.engine.compactEmbeds()
    func reload() { compact = Core.shared.engine.compactEmbeds() }
    func setCompact(_ on: Bool) { try? Core.shared.engine.setSetting(key: "appearance.compact_embeds", value: String(on)); compact = on }
}

/// One player at a time (desktop embedPlayback.ts): starting another returns the previous to its card.
final class EmbedPlayback: ObservableObject {
    static let shared = EmbedPlayback()
    @Published var current: String?
}

private let maxCard: CGFloat = 460
private let picRadius: CGFloat = 10

// ── pictures ─────────────────────────────────────────────────────────────────────────────────────────────────────────

private let picCache = NSCache<NSString, UIImage>()

/// A sender's preview picture: inline bytes or our own encrypted attachment, decoded with a bounded decode. nil = none / failed.
private struct EmbedPic: ViewModifier {
    let img: EmbedImageFfi?
    @Binding var out: UIImage?
    @Binding var failed: Bool
    var maxSide = 1024
    func body(content: Content) -> some View {
        content.task(id: img?.key) {
            guard let img else { return }
            if let hit = picCache.object(forKey: img.key as NSString) { out = hit; return }
            guard let d = try? await Core.shared.engine.embedImage(imageJson: img.json),
                  let ui = await Task.detached(operation: { ImageGuard.image(d, maxSide: maxSide) }).value else { failed = true; return }
            picCache.setObject(ui, forKey: img.key as NSString)
            out = ui
        }
    }
}

private extension View {
    func embedPic(_ img: EmbedImageFfi?, _ out: Binding<UIImage?>, failed: Binding<Bool> = .constant(false), maxSide: Int = 1024) -> some View {
        modifier(EmbedPic(img: img, out: out, failed: failed, maxSide: maxSide))
    }
}

private func formatClock(_ t: Double) -> String {
    let s = max(0, Int(t)); let h = s / 3600, m = (s % 3600) / 60, ss = s % 60
    return h > 0 ? String(format: "%d:%02d:%02d", h, m, ss) : String(format: "%d:%02d", m, ss)
}

private func embedHexColor(_ hex: String?) -> Color? {
    guard let hex, hex.count == 7, hex.first == "#", let v = UInt32(hex.dropFirst(), radix: 16) else { return nil }
    return Color(.sRGB, red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255, opacity: 1)
}

private func luminance(_ hex: String) -> Double {
    guard let v = UInt32(hex.dropFirst(), radix: 16) else { return 0 }
    func lin(_ x: UInt32) -> Double { let d = Double(x) / 255; return d <= 0.03928 ? d / 12.92 : pow((d + 0.055) / 1.055, 2.4) }
    let r: Double = lin((v >> 16) & 0xff), g: Double = lin((v >> 8) & 0xff), b: Double = lin(v & 0xff)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A picture that fills its box (crop) without ever growing the box: the layout comes from the frame / aspect around it.
private struct FillImage: View {
    let image: UIImage
    var body: some View { Color.clear.overlay { Image(uiImage: image).resizable().scaledToFill() }.clipped() }
}

// ── surface, site badge ──────────────────────────────────────────────────────────────────────────────────────────────

/// The card surface (desktop .cl-se): deep panel; dark = a 6 % hairline, light = no outline, a soft warm shadow; the page's
/// colour only as a faint corner light.
private struct EmbedSurface: ViewModifier {
    let glow: Color?
    var glowOn = true
    @ClPerfTier private var tier
    func body(content: Content) -> some View {
        if tier.liveShadows { live(content) } else { cheap(content) }
    }

    /// Below PerfTier.full: the light theme's soft shadow from a pre-rendered bitmap; dark has none.
    private func cheap(_ content: Content) -> some View {
        let light = ClTheme.palette.isLight
        return surface(content)
            .background { if light { Color.clear.prerenderedShadows([ClShadowSpec(Color(red: 0.19, green: 0.10, blue: 0).opacity(0.13), radius: 10, y: 4)], corner: 16) } }
    }

    private func surface(_ content: Content) -> some View {
        let light = ClTheme.palette.isLight
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return content
            .background {
                ZStack {
                    Cl.Colors.deep
                    if glowOn { RadialGradient(colors: [(glow ?? Cl.Colors.lume).opacity(0.12), .clear], center: .topLeading, startRadius: 0, endRadius: 340) }
                }
            }
            .clipShape(shape)
            .overlay { if !light { shape.strokeBorder(Cl.Colors.bright.opacity(0.06), lineWidth: 1) } }
    }

    /// `.full`: exactly the surface and shadow of before.
    private func live(_ content: Content) -> some View {
        let light = ClTheme.palette.isLight
        return surface(content)
            .shadow(color: light ? Color(red: 0.19, green: 0.10, blue: 0).opacity(0.13) : .clear, radius: light ? 10 : 0, y: light ? 4 : 0)
    }
}

/// The Ambient card's thumbnail shadow: SwiftUI's on `.full` (unchanged), a pre-rendered bitmap below it.
private struct ThumbShadow: ViewModifier {
    let live: Bool
    let size: CGSize
    func body(content: Content) -> some View {
        if live { content.shadow(color: .black.opacity(0.3), radius: 9, y: 6) }
        else { content.prerenderedShadows([ClShadowSpec(.black.opacity(0.3), radius: 9, y: 6)], corner: picRadius, size: size) }
    }
}

/// The site's badge: its icon (sender-fetched favicon, inside the message; never loaded from the site) on a small white plate in
/// both themes, else the generated letter in the page's colour.
private struct SiteMark: View {
    let label: String
    let color: String?
    var size: CGFloat = 16
    var icon: UIImage? = nil
    var letter: String? = nil
    var body: some View {
        if let icon {
            Image(uiImage: icon).resizable().scaledToFit().padding(size > 20 ? 4 : 1)
                .frame(width: size, height: size)
                .background(Color.white, in: RoundedRectangle(cornerRadius: size > 20 ? 9 : 5))
                .accessibilityHidden(true)
        } else {
            let ch = letter ?? label.trimmingCharacters(in: .whitespaces).first.map { String($0).uppercased() } ?? "•"
            let ink: Color = color == nil ? Cl.Colors.text : (luminance(color!) > 0.45 ? Color(red: 0.063, green: 0.075, blue: 0.11) : .white)
            Text(ch).font(.system(size: size * 0.62, weight: .black)).foregroundStyle(ink)
                .frame(width: size, height: size)
                .background(embedHexColor(color) ?? Cl.Colors.raise, in: RoundedRectangle(cornerRadius: size > 20 ? 8 : 5))
                .accessibilityHidden(true)
        }
    }
}

private struct SitePill: View {
    let label: String
    let color: String?
    var glass = false
    var icon: UIImage? = nil
    var letter: String? = nil
    var body: some View {
        HStack(spacing: 6) {
            SiteMark(label: label, color: color, icon: icon, letter: letter)
            if glass { Text(label).font(.custom("Nunito-ExtraBold", size: 11.5)).foregroundStyle(.white).lineLimit(1) }   // on a picture: always white
            else { ClText(label, Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11.5, lineHeight: 18, tracking: 0), color: Cl.Colors.muted, lines: 1) }
        }
        .padding(.leading, 3).padding(.trailing, 10).padding(.vertical, 2)
        .background(glass ? Color(red: 0.03, green: 0.05, blue: 0.10).opacity(0.62) : Cl.Colors.bright.opacity(0.06), in: Capsule())
    }
}

private let titleRole = Cl.TypeRole(postScriptName: "Fredoka-SemiBold", size: 15, lineHeight: 19, tracking: 0)
private let descRole = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 13, lineHeight: 18.5, tracking: 0)
private let bylineRole = Cl.TypeRole(postScriptName: "Nunito-Bold", size: 12, lineHeight: 15, tracking: 0)

private struct TitleLink: View {
    let text: String
    let url: String
    let lines: Int
    var role = titleRole
    var body: some View {
        Button { openLink(url) } label: { ClText(text, role, tone: .body, lines: lines).multilineTextAlignment(.leading) }
            .buttonStyle(.plain).accessibilityHint("Opens the link")
    }
}

/// Desktop SenderEmbed: one validated sender-built preview, drawn by its display kind.
struct SenderEmbed: View {
    let e: LinkEmbedFfi
    @ObservedObject private var prefs = EmbedPrefs.shared
    var body: some View {
        switch e.display {
        case "youtube": if let id = e.playerId { YouTubeClip(url: e.url, id: id, start: e.startS, short: e.short, compact: prefs.compact, sender: e) }
        case "frame": if let p = e.playerProvider, let id = e.playerId { FrameClip(url: e.url, provider: p, id: id, compact: prefs.compact, sender: e) }
        case "video": VideoClip(url: e.url, compact: prefs.compact, sender: e)
        // 2026-11-24 (desktop embeds-media-everywhere): a GIF-like loop on any site (or its copy), a picture / GIF at its real size, KLIPY's GIF.
        case "gif": VideoClip(url: e.url, compact: prefs.compact, sender: e, gifLoop: true, autoLoad: e.gifAuto)
        case "image": SenderImage(e: e)
        case "klipy": if let m = e.mediaUrl { KlipyGifMessage(gif: KlipyGifFfi(slug: "link", media: KlipyMediaFfi(url: m, width: e.mediaWidth ?? 240, height: e.mediaHeight ?? 180, mime: "image/gif"), title: nil), onLongPress: {}) }
        case "post": PostEmbedCard(e: e, compact: prefs.compact)
        default: WebEmbedCard(e: e, compact: prefs.compact)
        }
    }
}

/// Desktop SenderEmbed `image`: the picture / GIF at its real size; the sender's copy when there is one, else the file under the auto-load rule.
private struct SenderImage: View {
    let e: LinkEmbedFfi
    @State private var poster: UIImage?
    var body: some View {
        ImageLinkEmbed(url: e.url, autoLoad: e.gifAuto, mediaUrl: e.mediaUrl ?? e.url, poster: poster, copyFile: e.mediaFile, copyMime: e.mediaMime, gifHint: e.mediaMime == "image/gif" || e.mediaAnimated)
            .embedPic(e.thumb.flatMap { $0.designed ? nil : $0 }, $poster)
    }
}

// ── web cards ────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Desktop WebEmbedCard: wide picture → Tile (compact) / Island (expanded); square → Ambient; none / failed → Tile with a letter well.
struct WebEmbedCard: View {
    let e: LinkEmbedFfi
    let compact: Bool
    @State private var pic: UIImage?
    @State private var failed = false
    /// A card's author_icon = the SITE's icon (sender-fetched, inside the message); failed = the letter.
    @State private var icon: UIImage?
    @State private var viewing: UIImage?
    /// Old phone / Low Power Mode / hot: pre-blurred backdrop and pre-rendered thumbnail shadow (perf lane E).
    @ClPerfTier private var tier
    var body: some View {
        // Always a picture (desktop embeds-always-thumb): none / gone / refused = the DESIGNED card picture, drawn here from the
        // embed's own text and the site icon already in the message. No request.
        let noPicture = e.thumb == nil || failed
        let designed = noPicture ? designedPicture(label: e.site ?? e.host, color: e.color, play: false, icon: icon) : nil
        let picture = noPicture ? designed : pic
        let shape: String = {
            if noPicture { return designed != nil ? "wide" : "none" }
            guard let t = e.thumb else { return "none" }
            return Double(t.width) / Double(t.height) >= 1.3 ? "wide" : "square"
        }()
        // The picture at its REAL shape where the layout allows (§11): hero / wide tile 1.3..2.4, Ambient's thumbnail 0.75..1.6 at
        // about the same area. A designed picture keeps its 16:9 drawing.
        let realAspect: CGFloat? = (!noPicture && (e.thumb?.height ?? 0) > 0) ? CGFloat(e.thumb!.width) / CGFloat(e.thumb!.height) : nil
        let wideAspect = realAspect.map { min(2.4, max(1.3, $0)) } ?? 16 / 9
        let ambAspect = realAspect.map { min(1.6, max(0.75, $0)) } ?? 1
        // Tap a real picture (the page's own, a snapshot) to enlarge it; a designed picture is not a picture of anything.
        let openable = !noPicture && e.thumb?.designed != true && pic != nil
        // Owner 2026-11-23 (page snapshots): expanded = Island for a wide picture; compact = Ambient for wide pictures too;
        // the no-picture Tile only for pages the sender could not show.
        let style = shape == "wide" ? (compact ? "ambient" : "island") : shape == "square" ? "ambient" : "tile"
        // The MINIMAL card: no title of its own: the host is the title, the path stands in for a description, no pill.
        let site = e.site ?? e.host, title = e.title ?? e.host
        let showPill = !e.minimal || site.lowercased() != e.host.lowercased()
        let byline = [e.author, e.tag].compactMap { $0 }.joined(separator: " · ")
        let glow = embedHexColor(e.color)
        Group {
            switch style {
            case "island":
                VStack(alignment: .leading, spacing: 0) {
                    ZStack(alignment: .topLeading) {
                        Cl.Colors.bright.opacity(0.06)
                        if let picture { FillImage(image: picture).onTapGesture { if openable { viewing = pic } } }
                        SitePill(label: site, color: e.color, glass: true, icon: icon, letter: e.siteLetter).padding(8)
                    }
                    .aspectRatio(wideAspect, contentMode: .fit).clipShape(RoundedRectangle(cornerRadius: picRadius)).padding([.horizontal, .top], 8)
                    .accessibilityAddTraits(openable ? .isButton : [])
                    VStack(alignment: .leading, spacing: 6) {
                        TitleLink(text: title, url: e.url, lines: 2, role: Cl.TypeRole(postScriptName: "Fredoka-SemiBold", size: 17, lineHeight: 22, tracking: 0))
                        if let d = e.description { ClText(d, descRole, tone: .secondary, lines: 3) }
                        HStack(spacing: 8) {
                            if !byline.isEmpty { ClText(byline, bylineRole, tone: .tertiary, lines: 1) }
                            Spacer(minLength: 0)
                            ClText(e.host, bylineRole, tone: .tertiary, lines: 1)
                        }
                    }
                    .padding(.horizontal, 14).padding(.top, 11).padding(.bottom, 12)
                }
                .modifier(EmbedSurface(glow: glow))
            case "ambient":
                HStack(alignment: .top, spacing: 10) {
                    VStack(alignment: .leading, spacing: 5) {
                        SitePill(label: site, color: e.color, icon: icon, letter: e.siteLetter)
                        TitleLink(text: title, url: e.url, lines: 2)
                        if let d = e.description { ClText(d, descRole, tone: .secondary, lines: 3) }
                        if !byline.isEmpty { ClText(byline, bylineRole, tone: .secondary, lines: 1) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    // Any shape from 3:4 to 1.6:1 at about a 72 pt square's area.
                    ZStack { Cl.Colors.bright.opacity(0.06); if let picture { FillImage(image: picture) } }
                        .frame(width: 72 * ambAspect.squareRoot(), height: 72 / ambAspect.squareRoot()).clipShape(RoundedRectangle(cornerRadius: picRadius))
                        .modifier(ThumbShadow(live: tier.liveShadows, size: CGSize(width: 72 * ambAspect.squareRoot(), height: 72 / ambAspect.squareRoot()))).padding(.top, 2)
                        .onTapGesture { if openable { viewing = pic } }
                }
                .padding(.leading, 14).padding(.trailing, 12).padding(.vertical, 12)
                .background {
                    // The picture blurred into the card's light, under a 90 % veil. Below PerfTier.full: the picture shrunk to a few pixels
                    // once and stretched back smoothly (looks the same through the veil; no per-frame 36 pt blur while the feed scrolls).
                    ZStack {
                        if let picture {
                            if tier.liveBlur { FillImage(image: picture).blur(radius: 36) }
                            else { Color.clear.overlay { Image(uiImage: PreBlurred.image(picture)).resizable().interpolation(.high).scaledToFill() }.clipped() }
                        }
                        Cl.Colors.deep.opacity(0.9)
                    }
                }
                .modifier(EmbedSurface(glow: glow, glowOn: false))
            default:
                HStack(alignment: e.minimal ? .center : .top, spacing: 10) {
                    if shape == "none" {
                        SiteMark(label: site, color: e.color, size: icon != nil ? 32 : 28, icon: icon, letter: e.siteLetter)
                            .frame(width: 48, height: 48)
                            .background((glow ?? Cl.Colors.lume).opacity(0.14), in: RoundedRectangle(cornerRadius: 14))
                    } else {
                        ZStack { Cl.Colors.bright.opacity(0.06); if let picture { FillImage(image: picture) } }
                            .frame(width: 118, height: 118 / (shape == "wide" ? wideAspect : 1)).clipShape(RoundedRectangle(cornerRadius: picRadius))
                            .onTapGesture { if openable { viewing = pic } }
                    }
                    VStack(alignment: .leading, spacing: e.minimal ? 3 : 5) {
                        if showPill { SitePill(label: site, color: e.color, icon: icon, letter: e.siteLetter) }
                        TitleLink(text: title, url: e.url, lines: 2)
                        if let d = e.description { ClText(d, descRole, tone: .secondary, lines: 2) }
                        if !e.pathLabel.isEmpty { ClText(e.pathLabel, Cl.TypeRole(postScriptName: "JetBrainsMono-Regular", size: 12, lineHeight: 16, tracking: 0), tone: .tertiary, lines: 1) }
                        if !byline.isEmpty { ClText(byline, bylineRole, tone: .tertiary, lines: 1) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 2).padding(.trailing, 4)
                }
                .padding(8)
                .modifier(EmbedSurface(glow: glow))
            }
        }
        .frame(maxWidth: maxCard, alignment: .leading)
        .embedPic(e.thumb, $pic, failed: $failed)
        .embedPic(e.kind == "card" ? e.authorIcon : nil, $icon, maxSide: 128)
        .embedPictureViewer($viewing)
    }
}

// ── the clip card ────────────────────────────────────────────────────────────────────────────────────────────────────

private struct VideoSitePill: View {
    let label: String
    var body: some View {
        HStack(spacing: 6) {
            ClIconView(icon: .play, size: 9, color: Cl.Colors.text).frame(width: 16, height: 16).background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 4.5))
            ClText(label, Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11.5, lineHeight: 18, tracking: 0), color: Cl.Colors.muted, lines: 1)
        }
        .padding(.leading, 3).padding(.trailing, 10).padding(.vertical, 2)
        .background(Cl.Colors.bright.opacity(0.06), in: Capsule())
    }
}

private struct TagChip: View {
    let text: String
    var body: some View {
        ClText(text, Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11, lineHeight: 14, tracking: 0), tone: .secondary, lines: 1)
            .padding(.horizontal, 8).padding(.vertical, 2).background(Cl.Colors.bright.opacity(0.08), in: Capsule())
    }
}

private struct PlayDisc: View {
    let label: String
    let busy: Bool
    let onPlay: () -> Void
    var size: CGFloat = 48
    var body: some View {
        Button(action: onPlay) {
            ZStack {
                Circle().fill(Color.black.opacity(0.6)).overlay(Circle().strokeBorder(Color.white.opacity(0.55), lineWidth: 1.5))
                if busy { ProgressView().tint(.white) } else { ClIconView(icon: .play, size: 20, color: .white).environment(\.clIsland, true) }   // on a dark disc: always white
            }
            .frame(width: size, height: size).frame(width: 56, height: 56).contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(busy).accessibilityLabel(label)
    }
}

private struct DurationBadge: View {
    let text: String
    var body: some View {
        Text(text).font(.custom("JetBrainsMono-Bold", size: 10.5)).foregroundStyle(.white)
            .padding(.horizontal, 6).padding(.vertical, 1).background(Color.black.opacity(0.7), in: RoundedRectangle(cornerRadius: 6)).padding(6)
    }
}

/// Desktop ClipCard (2026-11-24 embeds-media-sizing: size follows the media; round-4 direction C "reel").
///   expanded idle  no surrounding card: the poster IS the embed, at the media's own shape (mediaBox, expanded caps); the site pill
///                  and duration at the top over the picture, the title and tags / author over a bottom gradient. Tap plays.
///   playing        the player at the same width and a caption strip under it (title, site, tags, author, Open on …, Collapse).
///   compact idle   the clip-card row: the thumbnail in the media's own shape (compact-thumb caps), pill, title (3 lines portrait).
/// Always a picture: no thumbnail (or one decoding to one flat colour) = the designed poster drawn here; a thumbnail still
/// decrypting = nothing meanwhile. Nothing streams before the press: `player` is built only while playing.
private struct ClipCard<Player: View>: View {
    let url: String
    let compact: Bool
    let host: String
    let site: String
    let title: String
    let tags: [String]
    let byline: [String]
    let thumb: UIImage?
    let duration: String?
    let playLabel: String
    let aspect: CGFloat
    var busy = false
    var error: String? = nil
    let playing: Bool
    let onPlay: () -> Void
    let onCollapse: () -> Void
    var color: String? = nil
    var thumbLoading = false
    var aspectKnown = true
    var minWidth: CGFloat = 0
    @ViewBuilder let player: () -> Player

    private var by: String { byline.filter { !$0.isEmpty }.joined(separator: " · ") }
    /// A thumbnail that decodes to one flat colour / near-black (Medal's black first frame) is no picture.
    private var real: UIImage? { thumb.flatMap { looksFlat($0) ? nil : $0 } }
    private var picture: UIImage? { real ?? (thumbLoading ? nil : designedPicture(label: site, color: color, play: true, icon: nil)) }
    private var shape: CGFloat {
        if !aspectKnown, let r = real, r.size.height > 0 { return min(2.4, max(0.45, r.size.width / r.size.height)) }
        return aspect
    }

    @ViewBuilder private var pictures: some View {
        if let picture { FillImage(image: picture); Color.black.opacity(0.18) }
    }

    @ViewBuilder private var errorBox: some View {
        if let error {
            VStack(alignment: .leading, spacing: 6) {
                ClText(error, Cl.Roles.caption, tone: .careful)
                Button { openLink(url) } label: {
                    ClText("Open in browser", bylineRole, tone: .accent).padding(.horizontal, 12).padding(.vertical, 8).background(Cl.Colors.bright.opacity(0.06), in: Capsule())
                }.buttonStyle(.plain)
            }.padding(.top, 6)
        }
    }

    var body: some View {
        let open = !compact || playing
        let portrait = shape < 0.98
        if !open {
            let tb = embedMediaBox(aspect: Double(shape), caps: "compactThumb", minWidth: 0)
            HStack(alignment: .top, spacing: 10) {
                ZStack {
                    Color.black
                    pictures
                    if error == nil { PlayDisc(label: playLabel, busy: busy, onPlay: onPlay, size: portrait ? 40 : 48) }
                }
                .overlay(alignment: .bottomTrailing) { if let duration { DurationBadge(text: duration) } }
                .frame(width: CGFloat(tb[0]), height: CGFloat(tb[1])).clipShape(RoundedRectangle(cornerRadius: picRadius))
                VStack(alignment: .leading, spacing: 5) {
                    VideoSitePill(label: site)
                    TitleLink(text: title, url: url, lines: portrait ? 3 : 2)
                    if error != nil { errorBox } else if !tags.isEmpty || !by.isEmpty {
                        HStack(spacing: 6) { ForEach(tags, id: \.self) { TagChip(text: $0) }; if !by.isEmpty { ClText(by, bylineRole, tone: .tertiary, lines: 1) } }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 2)
            }
            .padding(8)
            .modifier(EmbedSurface(glow: embedHexColor(color), glowOn: color != nil))
            .frame(maxWidth: maxCard, alignment: .leading)
        } else {
            // The reel: exactly as wide as the media (the chat column caps it further, keeping the shape).
            let box = embedMediaBox(aspect: Double(shape), caps: "expanded", minWidth: Double(minWidth))
            VStack(spacing: 0) {
                Group {
                    if playing { player() } else {
                        ZStack {
                            Color.black
                            pictures
                            if error == nil { PlayDisc(label: playLabel, busy: busy, onPlay: onPlay) }
                        }
                        .overlay(alignment: .top) {
                            HStack {
                                HStack(spacing: 6) {
                                    ClIconView(icon: .play, size: 9, color: .white).environment(\.clIsland, true).frame(width: 16, height: 16).background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: 4.5))
                                    Text(site).font(.custom("Nunito-ExtraBold", size: 11.5)).foregroundStyle(.white).lineLimit(1)
                                }
                                .padding(.leading, 3).padding(.trailing, 10).padding(.vertical, 2)
                                .background(Color(red: 0.03, green: 0.05, blue: 0.10).opacity(0.62), in: Capsule())
                                Spacer(minLength: 0)
                                if let duration { Text(duration).font(.custom("JetBrainsMono-Bold", size: 10.5)).foregroundStyle(.white).padding(.horizontal, 6).padding(.vertical, 1).background(Color.black.opacity(0.7), in: RoundedRectangle(cornerRadius: 6)) }
                            }.padding(8)
                        }
                        .overlay(alignment: .bottomLeading) {
                            if error == nil {
                                VStack(alignment: .leading, spacing: 2) {
                                    Button { openLink(url) } label: {
                                        Text(title).font(.custom("Fredoka-SemiBold", size: 15)).foregroundStyle(.white).lineLimit(2).multilineTextAlignment(.leading)
                                    }.buttonStyle(.plain).accessibilityHint("Opens the link")
                                    let cap = (tags + [by]).filter { !$0.isEmpty }.joined(separator: " · ")
                                    if !cap.isEmpty { Text(cap).font(.custom("Nunito-Bold", size: 12)).foregroundStyle(.white).lineLimit(1) }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 12).padding(.top, 28).padding(.bottom, 10)
                                .background(LinearGradient(colors: [.clear, .black.opacity(0.85)], startPoint: .top, endPoint: .bottom))
                            }
                        }
                        .overlay { if error != nil { errorBox.padding(10).background(Cl.Colors.deep.opacity(0.92), in: RoundedRectangle(cornerRadius: 12)).padding(12) } }
                        .contentShape(Rectangle())
                        .onTapGesture { if !busy && error == nil { onPlay() } }
                    }
                }
                .aspectRatio(CGFloat(box[0] / box[1]), contentMode: .fit)
                .clipShape(UnevenRoundedRectangle(topLeadingRadius: 14, bottomLeadingRadius: playing ? 0 : 14, bottomTrailingRadius: playing ? 0 : 14, topTrailingRadius: 14))
                if playing {
                    HStack(spacing: 0) {
                        VStack(alignment: .leading, spacing: 4) {
                            TitleLink(text: title, url: url, lines: 1)
                            HStack(spacing: 6) {
                                VideoSitePill(label: site)
                                ForEach(tags, id: \.self) { TagChip(text: $0) }
                                if !by.isEmpty { ClText(by, bylineRole, tone: .tertiary, lines: 1) }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        iconButton(.external, "Open on \(host)") { openLink(url) }
                        if compact { iconButton(.minimize, "Collapse player", onCollapse) }
                    }
                    .padding(.leading, 10).padding(.vertical, 6)
                    .background(Cl.Colors.deep, in: UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: 14, bottomTrailingRadius: 14, topTrailingRadius: 0))
                }
            }
            .frame(maxWidth: CGFloat(box[0]))
            .frame(maxWidth: maxCard, alignment: .leading)
        }
    }

    private func iconButton(_ icon: ClIcon, _ label: String, _ f: @escaping () -> Void) -> some View {
        Button(action: f) {
            ClIconView(icon: icon, size: 16, color: Cl.Colors.muted).frame(width: 34, height: 34)
                .background(Cl.Colors.bright.opacity(0.06), in: RoundedRectangle(cornerRadius: 10)).frame(width: 48, height: 48).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityLabel(label)
    }
}

// ── the designed picture (desktop designedThumb.ts: "always a thumbnail") ────────────────────────────────────────────────

/// Desktop isFlatPicture over a 32 × 18 sample: one flat colour (luma σ < 6), near-black (mean < 14) or near-white (> 245).
func looksFlat(_ img: UIImage) -> Bool {
    if let hit = flatCache.object(forKey: img) { return hit.boolValue }
    let w = 32, h = 18
    var px = [UInt8](repeating: 0, count: w * h * 4)
    let ok: Bool = px.withUnsafeMutableBytes { buf in
        guard let cg = img.cgImage, let ctx = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                                        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h)); return true
    }
    guard ok else { return false }
    var sum = 0.0, sq = 0.0
    for i in stride(from: 0, to: px.count, by: 4) {
        let y = 0.2126 * Double(px[i]) + 0.7152 * Double(px[i + 1]) + 0.0722 * Double(px[i + 2]); sum += y; sq += y * y
    }
    let n = Double(w * h), mean = sum / n, std = max(0, sq / n - mean * mean).squareRoot()
    let flat = std < 6 || mean < 14 || mean > 245
    flatCache.setObject(NSNumber(value: flat), forKey: img)
    return flat
}
private let flatCache = NSCache<UIImage, NSNumber>()
private let designedCache = NSCache<NSString, UIImage>()

private func uiHex(_ hex: String) -> UIColor {
    let v = UInt32(hex.dropFirst(), radix: 16) ?? 0
    return UIColor(red: CGFloat((v >> 16) & 0xff) / 255, green: CGFloat((v >> 8) & 0xff) / 255, blue: CGFloat(v & 0xff) / 255, alpha: 1)
}

/// The designed card picture, drawn HERE from the embed's own text (and, on a card, the site icon already decrypted from the
/// message): the accent sunk into a deep neutral, a faint big letter, the icon on a white plate (or the letter on the accent),
/// the site's name. 640 × 360, desktop's geometry. `play` = a video poster (tile and name at the lower left). No request.
func designedPicture(label: String, color: String?, play: Bool, icon: UIImage?) -> UIImage? {
    let key = "\(label)|\(color ?? "")|\(play)|\(icon.map { String(ObjectIdentifier($0).hashValue) } ?? "")" as NSString
    if let hit = designedCache.object(forKey: key) { return hit }
    let c = embedDesignedColours(label: label, color: color)
    guard c.count == 4 else { return nil }
    let (accent, bg, ink, letter) = (c[0], c[1], c[2], c[3])
    let w: CGFloat = 640, h: CGFloat = 360
    let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1
    let img = UIGraphicsImageRenderer(size: CGSize(width: w, height: h), format: fmt).image { ctx in
        uiHex(bg).setFill(); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        func draw(_ s: String, size: CGFloat, color: UIColor, _ place: (CGSize) -> CGPoint) {
            let a: [NSAttributedString.Key: Any] = [.font: UIFont.systemFont(ofSize: size, weight: .bold), .foregroundColor: color]
            let t = NSAttributedString(string: s, attributes: a)
            t.draw(at: place(t.size()))
        }
        // A large faint letter for texture (right, bleeding off the edge; baseline at 1.02 h).
        let big = (h * 1.15).rounded()
        let bf = UIFont.systemFont(ofSize: big, weight: .bold)
        draw(letter, size: big, color: uiHex(accent).withAlphaComponent(0.1)) { sz in CGPoint(x: w + h * 0.08 - sz.width, y: h * 1.02 - bf.ascender) }
        let tile = (h * (play ? 0.2 : 0.3)).rounded()
        let fontPx = (h * (play ? 0.07 : 0.075)).rounded()
        let tx = play ? (h * 0.09).rounded() : ((w - tile) / 2).rounded()
        let ty = play ? (h - h * 0.09 - tile).rounded() : (h * 0.38 - tile / 2).rounded()
        let r = (tile * 0.24).rounded()
        let plate = UIBezierPath(roundedRect: CGRect(x: tx, y: ty, width: tile, height: tile), cornerRadius: r)
        (icon != nil ? UIColor.white : uiHex(accent)).setFill(); plate.fill()
        if let icon {
            let inner = (tile * 0.62).rounded()
            icon.draw(in: CGRect(x: tx + (tile - inner) / 2, y: ty + (tile - inner) / 2, width: inner, height: inner))
        } else {
            draw(letter, size: (tile * 0.56).rounded(), color: uiHex(ink)) { sz in CGPoint(x: tx + tile / 2 - sz.width / 2, y: ty + tile / 2 + tile * 0.03 - sz.height / 2) }
        }
        // The site's name.
        var name = label.trimmingCharacters(in: .whitespaces)
        if name.lowercased().hasPrefix("www.") { name = String(name.dropFirst(4)) }
        if name.isEmpty { name = letter }
        let nf = UIFont.systemFont(ofSize: fontPx, weight: .bold)
        func fit(_ s: String, _ maxW: CGFloat) -> String {
            func width(_ t: String) -> CGFloat { (t as NSString).size(withAttributes: [.font: nf]).width }
            if width(s) <= maxW { return s }
            var t = s
            while t.count > 1 && width(t + "…") > maxW { t.removeLast() }
            return t + "…"
        }
        let ink2 = UIColor.white.withAlphaComponent(0.88)
        if play {
            let x = tx + tile + (h * 0.045).rounded()
            draw(fit(name, w - x - h * 0.09), size: fontPx, color: ink2) { sz in CGPoint(x: x, y: ty + tile / 2 - sz.height / 2) }
        } else {
            draw(fit(name, w * 0.8), size: fontPx, color: ink2) { sz in CGPoint(x: w / 2 - sz.width / 2, y: ty + tile + h * 0.13 - sz.height / 2) }
        }
    }
    designedCache.setObject(img, forKey: key)
    return img
}

/// Desktop EmbedPictureViewer: an embed's real picture (decrypted from the message) full screen, pinch / double-tap zoom.
struct EmbedPictureItem: Identifiable { let image: UIImage; var id: ObjectIdentifier { ObjectIdentifier(image) } }

struct EmbedPictureViewer: View {
    let image: UIImage
    let onClose: () -> Void
    @State private var scale: CGFloat = 1
    @State private var base: CGFloat = 1
    var body: some View {
        MediaLightbox(favourite: nil, onFavourite: {}, onClose: onClose) {
            Image(uiImage: image).resizable().scaledToFit()
                .scaleEffect(scale)
                .gesture(MagnificationGesture().onChanged { scale = min(6, max(1, base * $0)) }.onEnded { _ in base = scale })
                .onTapGesture(count: 2) { withAnimation(.spring()) { scale = scale > 1 ? 1 : 2.5; base = scale } }
                .accessibilityLabel("Picture")
        }
    }
}

extension View {
    /// Present [EmbedPictureViewer] full screen for the bound picture.
    func embedPictureViewer(_ shown: Binding<UIImage?>) -> some View {
        fullScreenCover(item: Binding(get: { shown.wrappedValue.map { EmbedPictureItem(image: $0) } }, set: { if $0 == nil { shown.wrappedValue = nil } })) { it in
            EmbedPictureViewer(image: it.image) { shown.wrappedValue = nil }
        }
    }
}

// ── YouTube / Twitch / TikTok ────────────────────────────────────────────────────────────────────────────────────────

/// Desktop YouTubeEmbed: the clip card; the youtube-nocookie player only on play, at `?t=`; a Short is 9:16. With the sender's
/// preview nothing is fetched for the card; without it the poster (img.youtube.com) + title (oEmbed) come through the core's
/// guarded fetch, never under "Load images from links: Never".
struct YouTubeClip: View {
    let url: String
    let id: String
    let start: UInt32
    let short: Bool
    let compact: Bool
    var sender: LinkEmbedFfi? = nil
    @ObservedObject private var playback = EmbedPlayback.shared
    @State private var pic: UIImage?
    @State private var picFailed = false
    @State private var meta: [String]?
    var body: some View {
        let key = "yt:\(url)"
        let playing = playback.current == key
        let title = sender?.title ?? meta?.first
        ClipCard(url: url, compact: compact, host: "youtube.com", site: "YouTube", title: title ?? "YouTube video", tags: short ? ["Short"] : [],
                 byline: [sender?.author ?? (meta?.count == 2 ? meta![1] : ""), start > 0 ? "Starts at \(formatClock(Double(start)))" : ""],
                 thumb: pic, duration: nil, playLabel: title.map { "Play YouTube video: \($0)" } ?? "Play YouTube video", aspect: short ? 9 / 16 : 16 / 9,
                 playing: playing, onPlay: { playback.current = key }, onCollapse: { if playing { playback.current = nil } },
                 color: sender?.color, thumbLoading: sender?.thumb != nil && pic == nil && !picFailed) {
            if let src = Core.shared.engine.embedPlayerUrl(provider: "youtube", id: id, startS: start, parentHost: "cipherline.chat") {
                EmbedWebPlayer(src: src, html: nil, referer: "https://cipherline.chat/", allow: { LinkGuard.youtubeNavigationAllowed($0) })
            }
        }
        .embedPic(sender?.thumb, $pic, failed: $picFailed)
        .task(id: id) {
            guard sender == nil, Core.shared.engine.imageAutoLoad() != "never" else { return }
            if let d = try? await Core.shared.engine.youtubeThumbnail(id: id) { pic = await Task.detached { ImageGuard.image(d, maxSide: 1280) }.value }
            meta = try? await Core.shared.engine.youtubeMeta(id: id)
        }
    }
}

/// Desktop FramePlayerEmbed: the clip card; the provider's own player (URL built by the core from the validated id) on play.
struct FrameClip: View {
    let url: String
    let provider: String
    let id: String
    let compact: Bool
    let sender: LinkEmbedFfi?
    @ObservedObject private var playback = EmbedPlayback.shared
    @State private var pic: UIImage?
    @State private var picFailed = false
    @State private var icon: UIImage?
    @State private var iconFailed = false
    var body: some View {
        let key = "fr:\(url)"
        let playing = playback.current == key
        let twitch = provider == "twitch"
        let site = twitch ? "Twitch" : "TikTok", host = twitch ? "twitch.tv" : "tiktok.com"
        let channel = twitch && id.hasPrefix("channel:")
        let noun = twitch && id.hasPrefix("clip:") ? "Twitch clip" : channel ? "Twitch channel" : "\(site) video"
        let title = sender?.title ?? noun
        let handle = sender?.authorHandle.flatMap { $0 == "@\(sender?.author ?? "")" ? nil : $0 } ?? ""
        let src = Core.shared.engine.embedPlayerUrl(provider: provider, id: id, startS: 0, parentHost: "cipherline.chat")
        // The box's shape (desktop §11): a TikTok or a Twitch clip has the video's own shape (media size, else its non-designed
        // thumbnail's; TikTok usually 9:16). A Twitch video / channel is Twitch's 16:9 player whatever the picture.
        let providerAspect = provider == "tiktok" ? 9.0 / 16.0 : 16.0 / 9.0
        let shape = provider == "tiktok" || id.hasPrefix("clip:")
            ? embedPickAspect(mediaWidth: Double(sender?.mediaWidth ?? 0), mediaHeight: Double(sender?.mediaHeight ?? 0), thumbWidth: Double(sender?.thumb?.width ?? 0),
                              thumbHeight: Double(sender?.thumb?.height ?? 0), thumbDesigned: sender?.thumb?.designed == true, provider: 0, providerDefault: providerAspect)
            : embedPickAspect(mediaWidth: 0, mediaHeight: 0, thumbWidth: 0, thumbHeight: 0, thumbDesigned: false, provider: providerAspect, providerDefault: 0)
        ClipCard(url: url, compact: compact, host: host, site: site, title: title, tags: sender?.tag.map { [$0] } ?? [], byline: [sender?.author ?? "", handle],
                 thumb: pic ?? icon, duration: nil, playLabel: channel ? "Watch \(sender?.author ?? "this channel") on Twitch" : "Play \(noun): \(title)",
                 aspect: CGFloat(shape[0]), error: playing && src == nil ? "This \(site) player can't open here." : nil,
                 playing: playing && src != nil, onPlay: { playback.current = key }, onCollapse: { if playing { playback.current = nil } },
                 color: sender?.color,
                 thumbLoading: (sender?.thumb != nil && pic == nil && !picFailed) || (sender?.thumb == nil && sender?.authorIcon != nil && icon == nil && !iconFailed),
                 aspectKnown: shape[1] > 0.5,
                 // TikTok's own player needs 252 pt for its control bar (desktop mediaSize.ts).
                 minWidth: provider == "tiktok" ? 252 : 0) {
            if let src {
                // The provider's player page itself (URL built by the core from the validated id), scheme+host Referer like YouTube's
                // (Android: an iframe inside a local page rendered black, seen live 2026-11-23; same approach on both).
                EmbedWebPlayer(src: src, html: nil, referer: "https://cipherline.chat/", allow: { u in frameHostAllowed(provider, u) })
            }
        }
        .embedPic(sender?.thumb, $pic, failed: $picFailed)
        .embedPic(sender?.thumb == nil ? sender?.authorIcon : nil, $icon, failed: $iconFailed)
    }
}

private func frameHostAllowed(_ provider: String, _ url: URL?) -> Bool {
    guard let url, url.scheme == "https", let h = url.host?.lowercased() else { return false }
    return provider == "twitch" ? (h == "twitch.tv" || h.hasSuffix(".twitch.tv") || h.hasSuffix(".ttvnw.net") || h.hasSuffix(".jtvnw.net"))
        : (h == "tiktok.com" || h.hasSuffix(".tiktok.com") || h.hasSuffix(".tiktokcdn.com") || h.hasSuffix(".tiktokv.com"))
}

private final class EmbedNavPolicy: NSObject, WKNavigationDelegate, WKUIDelegate {
    let allow: (URL?) -> Bool
    init(allow: @escaping (URL?) -> Bool) { self.allow = allow }
    func webView(_ webView: WKWebView, decidePolicyFor a: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        // Sub-frames (the provider's own iframe) may load; a top-level navigation must stay on the provider.
        if a.targetFrame?.isMainFrame == false || a.request.url?.absoluteString == "about:blank" { decisionHandler(.allow); return }
        if a.navigationType == .other && webView.url == nil { decisionHandler(.allow); return }
        decisionHandler(allow(a.request.url) ? .allow : .cancel)
    }
    // No popups opened by script.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }
}

/// The provider's player in a WKWebView created only after the press: no persistent website data, inline playback; its own
/// fullscreen button goes to the system's full-screen player.
private struct EmbedWebPlayer: UIViewRepresentable {
    let src: String?
    let html: String?
    let referer: String?
    let allow: (URL?) -> Bool
    func makeCoordinator() -> EmbedNavPolicy { EmbedNavPolicy(allow: allow) }
    func makeUIView(context: Context) -> WKWebView {
        let cfg = WKWebViewConfiguration()
        cfg.allowsInlineMediaPlayback = true
        cfg.mediaTypesRequiringUserActionForPlayback = []
        // Created only after the user pressed play, and the provider player autoplays with sound: hold the media session (silent switch)
        // for as long as the web view lives (a page cannot tell us when its video pauses).
        MediaAudioSession.shared.begin(context.coordinator, video: true)
        cfg.websiteDataStore = .nonPersistent()
        cfg.preferences.javaScriptCanOpenWindowsAutomatically = false
        if #available(iOS 15.4, *) { cfg.preferences.isElementFullscreenEnabled = true }
        let w = WKWebView(frame: .zero, configuration: cfg)
        w.navigationDelegate = context.coordinator
        w.uiDelegate = context.coordinator
        w.isOpaque = false; w.backgroundColor = .black; w.scrollView.isScrollEnabled = false
        if let html { w.loadHTMLString(html, baseURL: URL(string: "https://cipherline.chat/")) }
        else if let src, let u = URL(string: src) { var r = URLRequest(url: u); if let referer { r.setValue(referer, forHTTPHeaderField: "Referer") }; w.load(r) }
        return w
    }
    func updateUIView(_ w: WKWebView, context: Context) {}
    static func dismantleUIView(_ w: WKWebView, coordinator: EmbedNavPolicy) { MediaAudioSession.shared.end(coordinator); w.stopLoading(); w.loadHTMLString("", baseURL: nil) }
}

// ── video files and clip pages ───────────────────────────────────────────────────────────────────────────────────────

/// Desktop VideoLinkEmbed (+ GifLoopEmbed): a clip page / video file, played only on the press, pulled through the core.
struct VideoClip: View {
    let url: String
    let compact: Bool
    let sender: LinkEmbedFfi?
    var localSite: String? = nil
    var localHost: String? = nil
    var gifLoop = false
    var autoLoad = false
    @ObservedObject private var playback = EmbedPlayback.shared
    @State private var pic: UIImage?
    @State private var picFailed = false
    @State private var src: String?
    @State private var busy = false
    @State private var playError: String?
    @State private var triedFresh = false
    @State private var learned: CGFloat?
    var body: some View {
        if gifLoop || sender?.gifLoop == true { GifLoop(url: url, compact: compact, sender: sender, autoLoad: autoLoad || sender?.gifAuto == true) } else { clip }
    }
    private var clip: some View {
        let key = "v:\(url)"
        let playing = playback.current == key
        let host = sender?.host ?? localHost ?? ""
        let site = sender?.clipProvider ?? (localSite?.isEmpty == false ? localSite! : host)
        let file = URL(string: url)?.lastPathComponent
        let title = sender?.title ?? ((sender?.clipProvider == nil && (localSite ?? "").isEmpty) ? (file.map { String($0.prefix(80)) } ?? "Video") : "\(site) clip")
        // The video's own shape: the sender's media size, else its (non-designed) thumbnail's, else the decoded thumbnail's natural
        // size (ClipCard), else 16:9; the file's real size replaces it once known (play).
        let initial = embedPickAspect(mediaWidth: Double(sender?.mediaWidth ?? 0), mediaHeight: Double(sender?.mediaHeight ?? 0), thumbWidth: Double(sender?.thumb?.width ?? 0),
                                      thumbHeight: Double(sender?.thumb?.height ?? 0), thumbDesigned: sender?.thumb?.designed == true, provider: 0, providerDefault: 0)
        let aspect = learned ?? CGFloat(initial[0])
        return ClipCard(url: url, compact: compact, host: host, site: site, title: title, tags: sender?.tag.map { [$0] } ?? [], byline: [sender?.author ?? ""],
                        thumb: pic, duration: sender?.durationS.map(formatClock), playLabel: "Play video: \(title)", aspect: aspect, busy: busy, error: playError,
                        playing: playing && src != nil, onPlay: { start(fresh: false) }, onCollapse: { if playing { playback.current = nil } },
                        color: sender?.color, thumbLoading: sender?.thumb != nil && pic == nil && !picFailed, aspectKnown: learned != nil || initial[1] > 0.5) {
            if let src {
                EmbedVideoPlayer(handle: src, muted: sender?.mediaNoAudio == true, loop: false, controls: true, play: true, onSize: { sz in if sz.width > 0 && sz.height > 0 { learned = min(2.4, max(0.45, sz.width / sz.height)) } }) {
                    // A sender's signed file URL that expired (Medal: ~6.5 h): read the clip page now, once.
                    if !triedFresh, sender?.mediaFile == nil, sender?.mediaUrl != nil, sender?.clipProvider != nil { triedFresh = true; self.src = nil; start(fresh: true) }
                    else { playError = "This video can't be played here."; playback.current = nil }
                }
            }
        }
        .embedPic(sender?.thumb, $pic, failed: $picFailed)
        .onChange(of: playing) { if !$0 { src = nil } }
    }
    private func start(fresh: Bool) {
        busy = true; playError = nil
        Task { @MainActor in
            // The sender's COPY (an expiring link): decrypted from Cipherline's storage, played from memory; no linked host is contacted.
            do {
                if let copy = sender?.mediaFile { src = try await Core.shared.engine.playEmbedCopy(fileJson: copy, mime: sender?.mediaMime ?? "video/mp4") }
                else { src = try await Core.shared.engine.playEmbedMedia(link: url, senderMedia: sender?.mediaUrl, fresh: fresh) }
                playback.current = "v:\(url)"
            }
            catch { self.playError = "This video can't be played here."; if playback.current == "v:\(url)" { playback.current = nil } }
            busy = false
        }
    }
}

/// A GIF published as a muted loop (Tenor / GIPHY / Imgur .gifv, X GIF): frameless, sized like the app's GIFs, plays under the GIF rules.
private struct GifLoop: View {
    @Environment(\.embedRow) private var embedRow
    let url: String
    let compact: Bool
    let sender: LinkEmbedFfi?
    let autoLoad: Bool
    @ObservedObject private var a11y = A11yStore.shared
    @State private var src: String?
    @State private var failed = false
    @State private var pic: UIImage?
    /// The file's own shape once it loads (when the sender gave no size).
    @State private var measured: CGFloat?
    @State private var triedPage = false
    var body: some View {
        // Desktop GifLoopEmbed (2026-11-23 fixes): a GIF host's link is a GIF at its REAL shape (the sender's media size, else the
        // file's), inside the GIF box, muted loop, no chrome, under the GIF rules.
        let box: (CGFloat, CGFloat) = compact ? (240, 180) : (400, 300)
        let known: CGFloat? = { if let w = sender?.mediaWidth, let h = sender?.mediaHeight, h > 0 { return CGFloat(w) / CGFloat(h) }; return nil }()
        let aspect: CGFloat = min(4, max(0.3, measured ?? known ?? sender?.thumb.map { CGFloat($0.width) / CGFloat($0.height) } ?? 4 / 3))
        let playing = a11y.legacyAutoplayGifs && !a11y.reduced
        let w = min(box.0, box.1 * aspect)
        ZStack {
            Cl.Colors.bright.opacity(0.05)
            if let src, !failed {
                EmbedVideoPlayer(handle: src, muted: true, loop: true, controls: false, play: playing, onSize: { sz in if known == nil, sz.width > 0, sz.height > 0 { measured = sz.width / sz.height } }) {
                    // The sender's file first; only if refused / expired, the page once (desktop GifLoopEmbed).
                    if !triedPage, sender?.mediaFile == nil, sender?.mediaUrl != nil, sender?.clipProvider != nil { triedPage = true; self.src = nil; load(fresh: true) } else { failed = true }
                }
            } else {
                if let pic { FillImage(image: pic) }
                Button { failed = false; load() } label: {
                    VStack(spacing: 4) {
                        ClIconView(icon: .image, size: 18, color: Cl.Colors.muted)
                        ClText(failed ? "Couldn't load this GIF. Tap to retry." : "Load GIF", Cl.Roles.caption, tone: .secondary)
                    }.padding(12).contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
        }
        .overlay(alignment: .bottomLeading) {
            // The "GIF" tag only while it is not moving (frozen by the animated-images setting / Reduce Motion, or not loaded).
            if src == nil || failed || !playing {
                Text("GIF").font(.custom("Nunito-ExtraBold", size: 11)).foregroundStyle(.white).padding(.horizontal, 5).padding(.vertical, 2)
                    .background(Color.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 5)).padding(6)
            }
        }
        .aspectRatio(aspect, contentMode: .fit)
        .frame(maxWidth: w).clipShape(RoundedRectangle(cornerRadius: picRadius))
        .frame(maxWidth: .infinity, alignment: .leading)
        .embedPic(sender?.thumb, $pic)
        .task(id: url) { if autoLoad && src == nil { load() } }
        // A poster on screen or the loop playing is a rendered picture (desktop GifLoopEmbed marks itself rendered).
        .onChange(of: (src != nil && !failed) || pic != nil) { if $0 { EmbedRendered.shared.mark("\(embedRow)|\(url)") } }
    }
    private func load(fresh: Bool = false) { Task { @MainActor in do {
        if let copy = sender?.mediaFile { src = try await Core.shared.engine.playEmbedCopy(fileJson: copy, mime: sender?.mediaMime ?? "video/mp4") }
        else { src = try await Core.shared.engine.playEmbedMedia(link: url, senderMedia: sender?.mediaUrl, fresh: fresh) }
        failed = false
    } catch { failed = true } } }
}

/// AVAssetResourceLoader for a `clmedia://<token>` handle: every byte comes through the core (embedMediaOpen / Read / Close —
/// guarded client, per-hop host + public-address checks, no cookies / referrer), never from a connection AVPlayer makes itself.
final class EmbedMediaLoader: NSObject, AVAssetResourceLoaderDelegate {
    static let queue = DispatchQueue(label: "chat.cipherline.embed-media")
    func resourceLoader(_ resourceLoader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource req: AVAssetResourceLoadingRequest) -> Bool {
        guard let url = req.request.url, url.scheme == "clmedia" else { return false }
        Task { await Self.serve(req, url.absoluteString) }
        return true
    }
    private static func serve(_ req: AVAssetResourceLoadingRequest, _ handleUrl: String) async {
        let dr = req.dataRequest
        let offset = UInt64(max(0, dr?.requestedOffset ?? 0))
        let length: UInt64? = dr.flatMap { $0.requestsAllDataToEndOfResource ? nil : UInt64($0.requestedLength) }
        do {
            let o = try await Core.shared.engine.embedMediaOpen(handleUrl: handleUrl, offset: offset, length: length)
            defer { Core.shared.engine.embedMediaClose(handle: o.handle) }
            if let info = req.contentInformationRequest {
                info.contentType = UTType(mimeType: o.mime)?.identifier ?? UTType.mpeg4Movie.identifier
                if let total = o.total ?? o.length.map({ $0 + offset }) { info.contentLength = Int64(total) }
                info.isByteRangeAccessSupported = true
            }
            while !req.isCancelled {
                let chunk = try await Core.shared.engine.embedMediaRead(handle: o.handle, max: 256 * 1024)
                if chunk.isEmpty { break }
                dr?.respond(with: Data(chunk))
            }
            if !req.isCancelled { req.finishLoading() }
        } catch {
            if !req.isCancelled { req.finishLoading(with: error) }
        }
    }
}

/// AVPlayer on a core `clmedia://` handle; stopped when it leaves the screen. Fullscreen through the system player controller.
private struct EmbedVideoPlayer: UIViewControllerRepresentable {
    let handle: String
    let muted: Bool
    let loop: Bool
    let controls: Bool
    let play: Bool
    var onSize: (CGSize) -> Void = { _ in }
    let onError: () -> Void
    final class Coordinator { let loader = EmbedMediaLoader(); var end: NSObjectProtocol?; var fail: NSObjectProtocol?; var status: NSKeyValueObservation?; var size: NSKeyValueObservation?; var session: PlayerSessionTracker? }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let vc = AVPlayerViewController()
        guard let u = URL(string: handle) else { return vc }
        let asset = AVURLAsset(url: u)
        asset.resourceLoader.setDelegate(context.coordinator.loader, queue: EmbedMediaLoader.queue)
        let item = AVPlayerItem(asset: asset)
        let p = AVPlayer(playerItem: item)
        p.isMuted = muted
        context.coordinator.session = PlayerSessionTracker(p)   // muted previews never take the session; a clip with sound plays on the silent switch
        vc.player = p
        vc.showsPlaybackControls = controls
        vc.videoGravity = controls ? .resizeAspect : .resizeAspectFill
        let onSize = self.onSize
        context.coordinator.size = item.observe(\.presentationSize) { it, _ in let sz = it.presentationSize; DispatchQueue.main.async { onSize(sz) } }
        let onError = self.onError
        context.coordinator.status = item.observe(\.status) { it, _ in if it.status == .failed { DispatchQueue.main.async { onError() } } }
        context.coordinator.fail = NotificationCenter.default.addObserver(forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main) { _ in onError() }
        if loop { context.coordinator.end = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { _ in p.seek(to: .zero); p.play() } }
        if play { p.play() }
        return vc
    }
    func updateUIViewController(_ vc: AVPlayerViewController, context: Context) {
        if play { if vc.player?.timeControlStatus == .paused, loop { vc.player?.play() } } else if loop { vc.player?.pause() }
    }
    static func dismantleUIViewController(_ vc: AVPlayerViewController, coordinator: Coordinator) {
        vc.player?.pause(); vc.player = nil
        [coordinator.end, coordinator.fail].compactMap { $0 }.forEach { NotificationCenter.default.removeObserver($0) }
        coordinator.status = nil; coordinator.size = nil; coordinator.session = nil
    }
}

// ── X / Reddit posts ─────────────────────────────────────────────────────────────────────────────────────────────────

private func compactCount(_ n: Int64) -> String {
    let a = abs(n)
    if a >= 1_000_000 { return String(format: "%.1fM", Double(n) / 1_000_000).replacingOccurrences(of: ".0M", with: "M") }
    if a >= 10_000 { return "\(n / 1000)K" }
    if a >= 1_000 { return String(format: "%.1fK", Double(n) / 1000).replacingOccurrences(of: ".0K", with: "K") }
    return "\(n)"
}

private func postDate(_ iso: String) -> String? {
    guard let d = ISO8601DateFormatter().date(from: iso) ?? { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f.date(from: iso) }() else { return nil }
    let f = DateFormatter(); f.dateFormat = "MMM d, yyyy, h:mm a"
    return f.string(from: d)
}

/// Desktop PostEmbedCard: an X tweet / Reddit post from the sender's preview; media blurred for NSFW / spoiler until tapped.
struct PostEmbedCard: View {
    let e: LinkEmbedFfi
    let compact: Bool
    @State private var revealed = false
    @State private var avatar: UIImage?
    @State private var lightbox: UIImage?
    /// Below PerfTier.full a veiled post's media is not drawn at all under a solid panel (instead of a live 28 pt blur of it).
    @ClPerfTier private var tier
    var body: some View {
        let site = e.postProvider == "reddit" ? "Reddit" : "X"
        let name = e.author ?? site
        let veiled = (e.nsfw || e.spoiler) && !revealed
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                ZStack {
                    Cl.Colors.raise
                    if let avatar { FillImage(image: avatar) }
                    else { ClText(String(name.replacingOccurrences(of: "r/", with: "").replacingOccurrences(of: "u/", with: "").trimmingCharacters(in: .whitespaces).prefix(1)).uppercased(), Cl.Roles.label) }
                }
                .frame(width: 36, height: 36).clipShape(Circle()).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 0) {
                    ClText(name, Cl.Roles.rowTitle, tone: .body, lines: 1)
                    ClText([e.authorHandle, site].compactMap { $0 }.joined(separator: " · "), Cl.Roles.rowSub, tone: .tertiary, lines: 1)
                }
            }
            if let t = e.title { TitleLink(text: t, url: e.url, lines: 3) }
            if let d = e.description { ClText(d, Cl.Roles.bodySm, tone: .body) }
            if e.mediaUrl != nil || !e.images.isEmpty {
                ZStack {
                    Group {
                        if e.mediaUrl != nil { PostVideo(e: e, compact: compact) } else { PostImages(images: e.images) { lightbox = $0 } }
                    }
                    .blur(radius: veiled && tier.liveBlur ? 28 : 0).opacity(veiled && !tier.liveBlur ? 0 : 1)
                    .background { if veiled && !tier.liveBlur { Cl.Colors.raise } }
                    .allowsHitTesting(!veiled)
                    if veiled {
                        Button { revealed = true } label: {
                            ZStack {
                                Color.black.opacity(0.35)
                                Text("\(e.nsfw ? "NSFW" : "Spoiler") · Tap to show").font(.custom("Nunito-ExtraBold", size: 15)).foregroundStyle(.white).padding(.horizontal, 14).padding(.vertical, 8).background(Color.black.opacity(0.7), in: Capsule())
                            }
                        }.buttonStyle(.plain).accessibilityLabel(e.nsfw ? "Adult content: show the media" : "Spoiler: show the media")
                    }
                }
                .clipShape(RoundedRectangle(cornerRadius: picRadius))
            }
            HStack(spacing: 10) {
                if let at = e.publishedAt.flatMap(postDate) { ClText(at, bylineRole, tone: .tertiary, lines: 1) }
                if let s = e.score { ClText("▲ \(compactCount(s))", bylineRole, tone: .tertiary, lines: 1).fixedSize().accessibilityLabel("Score \(s)") }
                if let c = e.comments { ClText("\(compactCount(c)) comment\(c == 1 ? "" : "s")", bylineRole, tone: .tertiary, lines: 1).fixedSize() }
                Spacer(minLength: 0)
                Button { openLink(e.url) } label: {
                    HStack(spacing: 4) { ClText("Open on \(site)", Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 12, lineHeight: 15, tracking: 0), tone: .secondary); ClIconView(icon: .external, size: 13, color: Cl.Colors.muted) }
                        .frame(minHeight: 40).padding(.horizontal, 6).contentShape(Rectangle())
                }.buttonStyle(.plain).fixedSize()
            }
        }
        .padding(12)
        .modifier(EmbedSurface(glow: nil, glowOn: false))
        // The card hugs its one medium (§11), never under 280: the video's / single picture's media box, a GIF's GIF box (+ padding).
        .frame(maxWidth: min(maxCard, hug.map { max(280, $0 + 24) } ?? maxCard), alignment: .leading)
        .embedPic(e.authorIcon, $avatar, maxSide: 256)
        .embedPictureViewer($lightbox)
    }

    private var hug: CGFloat? {
        let pick = { embedPickAspect(mediaWidth: Double(e.mediaWidth ?? 0), mediaHeight: Double(e.mediaHeight ?? 0), thumbWidth: Double(e.thumb?.width ?? 0),
                                     thumbHeight: Double(e.thumb?.height ?? 0), thumbDesigned: e.thumb?.designed == true, provider: 0, providerDefault: 0)[0] }
        if e.mediaUrl != nil && e.mediaLoop { let a = pick(); let (mw, mh) = compact ? (240.0, 180.0) : (400.0, 300.0); return CGFloat(min(mw, mh * a).rounded()) }
        if e.mediaUrl != nil { return CGFloat(embedMediaBox(aspect: pick(), caps: EmbedPlayback.shared.current == "pv:\(e.url)" || !compact ? "expanded" : "compactPicture", minWidth: 0)[0]) }
        if e.images.count == 1 { return CGFloat(embedMediaBox(aspect: Double(e.images[0].width) / Double(max(1, e.images[0].height)), caps: compact ? "compactPicture" : "expanded", minWidth: 0)[0]) }
        return nil
    }
}

private struct PostImages: View {
    let images: [EmbedImageFfi]
    let onOpen: (UIImage) -> Void
    var body: some View {
        let list = Array(images.prefix(4))
        Group {
            switch list.count {
            // A single picture at its own shape (§11): the expanded media box, or the compact picture box.
            case 1:
                let b = embedMediaBox(aspect: Double(list[0].width) / Double(max(1, list[0].height)), caps: EmbedPrefs.shared.compact ? "compactPicture" : "expanded", minWidth: 0)
                PostCell(img: list[0], i: 0, n: 1, onOpen: onOpen).aspectRatio(CGFloat(b[0] / b[1]), contentMode: .fit).frame(maxWidth: CGFloat(b[0]))
            case 2: HStack(spacing: 3) { ForEach(0..<2, id: \.self) { PostCell(img: list[$0], i: $0, n: 2, onOpen: onOpen) } }.aspectRatio(16 / 9, contentMode: .fit)
            case 3: HStack(spacing: 3) {
                PostCell(img: list[0], i: 0, n: 3, onOpen: onOpen)
                VStack(spacing: 3) { PostCell(img: list[1], i: 1, n: 3, onOpen: onOpen); PostCell(img: list[2], i: 2, n: 3, onOpen: onOpen) }
            }.aspectRatio(16 / 9, contentMode: .fit)
            default: VStack(spacing: 3) {
                HStack(spacing: 3) { PostCell(img: list[0], i: 0, n: 4, onOpen: onOpen); PostCell(img: list[1], i: 1, n: 4, onOpen: onOpen) }
                HStack(spacing: 3) { PostCell(img: list[2], i: 2, n: 4, onOpen: onOpen); PostCell(img: list[3], i: 3, n: 4, onOpen: onOpen) }
            }.aspectRatio(16 / 9, contentMode: .fit)
            }
        }
        .frame(maxWidth: .infinity)
    }
}

private struct PostCell: View {
    let img: EmbedImageFfi
    let i: Int
    let n: Int
    let onOpen: (UIImage) -> Void
    @State private var pic: UIImage?
    var body: some View {
        Button { if let pic { onOpen(pic) } } label: {
            ZStack { Cl.Colors.bright.opacity(0.06); if let pic { FillImage(image: pic) } }
                .frame(maxWidth: .infinity, maxHeight: .infinity).clipShape(RoundedRectangle(cornerRadius: 6)).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel("Picture \(i + 1) of \(n)")
        .embedPic(img, $pic)
    }
}

/// A post's video (X video / Reddit v.redd.it, muted with a note when it has no sound) or an X GIF loop.
private struct PostVideo: View {
    let e: LinkEmbedFfi
    let compact: Bool
    @ObservedObject private var playback = EmbedPlayback.shared
    @State private var src: String?
    @State private var busy = false
    @State private var failedPlay = false
    @State private var poster: UIImage?
    @State private var posterFailed = false
    var body: some View {
        if e.mediaLoop { GifLoop(url: e.url, compact: compact, sender: e, autoLoad: Core.shared.engine.imageAutoLoad() == "always") } else { video }
    }
    private var video: some View {
        let key = "pv:\(e.url)"
        let playing = playback.current == key
        let site = e.postProvider == "reddit" ? "Reddit" : "X"
        // Size follows the media (§11): the video's own size, else the poster's (not a designed one), else 16:9; playing / expanded =
        // the media box, a compact poster = the compact picture box.
        let a = embedPickAspect(mediaWidth: Double(e.mediaWidth ?? 0), mediaHeight: Double(e.mediaHeight ?? 0), thumbWidth: Double(e.thumb?.width ?? 0),
                                thumbHeight: Double(e.thumb?.height ?? 0), thumbDesigned: e.thumb?.designed == true, provider: 0, providerDefault: 0)[0]
        let box = embedMediaBox(aspect: a, caps: playing || !compact ? "expanded" : "compactPicture", minWidth: 0)
        let aspect = CGFloat(box[0] / box[1])
        // Always a picture: no poster (or a flat / black one) = the designed poster; a poster still decrypting = nothing meanwhile.
        let real = poster.flatMap { looksFlat($0) ? nil : $0 }
        let shownPoster = real ?? ((e.thumb == nil || posterFailed || poster != nil) ? designedPicture(label: site, color: e.color, play: true, icon: nil) : nil)
        return VStack(alignment: .leading, spacing: 6) {
            ZStack {
                Color.black
                if playing, let src { EmbedVideoPlayer(handle: src, muted: e.mediaNoAudio, loop: false, controls: true, play: true) { failedPlay = true; playback.current = nil } }
                else {
                    if let shownPoster { FillImage(image: shownPoster) }
                    if !failedPlay {
                        PlayDisc(label: "Play \(site) video", busy: busy) {
                            busy = true
                            Task { @MainActor in
                                do { src = try await Core.shared.engine.playEmbedMedia(link: e.url, senderMedia: e.mediaUrl, fresh: false); playback.current = key } catch { failedPlay = true }
                                busy = false
                            }
                        }
                    }
                }
            }
            .aspectRatio(aspect, contentMode: .fit).clipped().frame(maxWidth: CGFloat(box[0]))
            .overlay(alignment: .bottomLeading) { if !playing, let d = e.durationS { DurationBadge(text: formatClock(d)) } }
            if failedPlay || (playing && e.mediaNoAudio) {
                HStack(spacing: 8) {
                    ClText(failedPlay ? "This video can't be played here." : "Playing without sound.", Cl.Roles.caption, tone: .secondary)
                    Button { openLink(e.url) } label: { ClText(failedPlay ? "Open on \(site)" : "Open on \(site) for sound", bylineRole, tone: .accent).padding(.vertical, 8) }.buttonStyle(.plain)
                }
            }
        }
        .embedPic(e.thumb, $poster, failed: $posterFailed)
        .onChange(of: playing) { if !$0 { src = nil } }
    }
}
