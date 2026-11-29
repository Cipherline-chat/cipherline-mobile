import SwiftUI
import WebKit

/// The link embeds under a text message (desktop MessageEmbed): invite, YouTube, KLIPY, image, link.
struct MessageEmbeds: View {
    let embeds: [EmbedFfi]
    let onLongPress: () -> Void
    @ObservedObject private var prefs = EmbedPrefs.shared
    var body: some View {
        if !embeds.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(embeds.enumerated()), id: \.offset) { _, e in
                    switch e {
                    case let .invite(code): InviteCard(code: code)
                    case let .youTube(id, url, start, short): YouTubeClip(url: url, id: id, start: start, short: short, compact: prefs.compact)
                    // Sender-built previews and in-place media (LinkEmbeds.swift; desktop SenderEmbed / VideoLinkEmbed / FramePlayerEmbed).
                    case let .sender(embed): SenderEmbed(e: embed)
                    case let .video(url, site, host, gifLoop, autoLoad): VideoClip(url: url, compact: prefs.compact, sender: nil, localSite: site, localHost: host, gifLoop: gifLoop, autoLoad: autoLoad)
                    case let .frame(url, provider, id): FrameClip(url: url, provider: provider, id: id, compact: prefs.compact, sender: nil)
                    case let .klipy(url): KlipyGifMessage(gif: KlipyGifFfi(slug: "link", media: KlipyMediaFfi(url: url, width: 300, height: 225, mime: "image/webp"), title: nil), onLongPress: onLongPress)
                    case let .image(url, autoLoad, _): ImageLinkEmbed(url: url, autoLoad: autoLoad)
                    case let .link(url, domain, path): if themeIsLink(url: url) { ThemeLinkCard(url: url) } else { LinkCard(url: url, domain: domain, path: path) }
                    }
                }
            }
            .padding(.top, 6)
        }
    }
}

private struct LinkCard: View {
    let url: String
    let domain: String
    let path: String
    var body: some View {
        // ios-round-3: the card opened look-alike links WITHOUT the LinkGuard check (seen: a Cyrillic "аpple.com" card went straight
        // to Safari). Same path as a tapped link now, and a look-alike host is shown as the browser will see it (punycode).
        let shown = LinkGuard.needsConfirm(url) ? LinkGuard.asciiHost(url) : domain
        Button { openLink(url) } label: {
            HStack(alignment: .top, spacing: 12) {
                ClIconView(icon: .link, size: 16, color: Cl.Colors.lume.opacity(0.7))
                VStack(alignment: .leading, spacing: 2) {
                    ClText(shown, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 12, lineHeight: 16, tracking: 0), tone: .accent, lines: 1)
                    if !path.isEmpty { ClText(path, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                    ClText(url.count > 55 ? String(url.prefix(55)) + "…" : url, Cl.Roles.caption, tone: .tertiary, lines: 1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .overlay(alignment: .leading) { Rectangle().fill(Cl.Colors.lume).frame(width: 3) }
            .background(Cl.Colors.bright.opacity(0.02), in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.bright.opacity(0.06), lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .frame(maxWidth: 360, alignment: .leading)
        }
        .buttonStyle(.plain).accessibilityLabel("Link to \(shown)")
    }
}

/// An image link: loads when the auto-load rule allows, else desktop's "Load image" placeholder
/// (with the host). Tap opens the viewer; a linked GIF can be favourited and honours "Automatically play GIFs".
/// Which bare media links really rendered a picture (desktop `[data-embed-rendered="media"]`, 2026-11-24 "never an invisible message"): a
/// message that is nothing but such a link hides its text only while its picture is on screen (ThreadView / `MessageFfi.bareMedia`).
/// Which message row the embeds below belong to (a rendered picture counts for ITS message only, never another with the same link).
private struct EmbedRowKey: EnvironmentKey { static let defaultValue = "" }
extension EnvironmentValues { var embedRow: String { get { self[EmbedRowKey.self] } set { self[EmbedRowKey.self] = newValue } } }

@MainActor final class EmbedRendered: ObservableObject {
    static let shared = EmbedRendered()
    @Published private(set) var urls: Set<String> = []
    func mark(_ url: String) { if !urls.contains(url) { urls.insert(url) } }
    func has(_ url: String) -> Bool { urls.contains(url) }
}

/// An image link (desktop ImageLinkEmbed). For a SENDER's `image` embed (2026-11-24): `mediaUrl` is the file the sender found (the link
/// itself, on its own site or a known CDN), `poster` the sender's picture shown until the file loads and if it can't, `copyFile` the sender's
/// encrypted COPY (then nothing loads from any linked host).
struct ImageLinkEmbed: View {
    let url: String
    let autoLoad: Bool
    var mediaUrl: String? = nil
    var poster: UIImage? = nil
    var copyFile: String? = nil
    var copyMime: String? = nil
    var gifHint = false
    @Environment(\.embedRow) private var embedRow
    @ClReduceMotion private var reduce
    @State private var load = false
    @State private var animated: UIImage?
    @State private var still: UIImage?
    @State private var data: Data?
    @State private var failed = false
    @State private var viewer = false
    @State private var started = false
    @State private var savedId: String?
    /// gif-freeze: an animation (any budget) / over the budget (a "GIF" tag, never moves) / holds one of the app-wide moving slots.
    @State private var gifKind = false
    @State private var frozen = false
    @State private var slot = false
    private var host: String? { URL(string: url)?.host.map { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 } }
    /// Reduced motion is already in `autoplayGifs()` (→ "Only when tapped"); a tap plays even then (desktop: hover / focus plays).
    private var playing: Bool { autoplayGifs() || started }
    private var isGif: Bool { gifKind }
    private func toggleFav() {
        if let id = savedId { try? Core.shared.engine.removeSavedGif(id: id); savedId = nil }
        else if let data { savedId = try? Core.shared.engine.addSavedGifFile(bytes: data, label: nil).id }
    }
    private var wantsLoad: Bool { load || autoLoad || copyFile != nil }
    var body: some View {
        Group {
            if (!wantsLoad || failed), let poster {
                // The sender's picture until the file loads and if it can't (desktop: never an empty box).
                // A GIF sits in the GIF box (240 × 180 compact / 400 × 300 expanded); any other picture in the media box (desktop ImageLinkEmbed).
                let pw = max(1, Double(poster.size.width)), ph = max(1, Double(poster.size.height))
                let g: (Double, Double) = EmbedPrefs.shared.compact ? (240, 180) : (400, 300)
                let b: [Double] = gifHint ? [pw * min(g.0 / pw, g.1 / ph), ph * min(g.0 / pw, g.1 / ph)] : embedMediaBox(aspect: pw / ph, caps: EmbedPrefs.shared.compact ? "compactPicture" : "expanded", minWidth: 0)
                Button { failed = false; load = true } label: {
                    ZStack(alignment: .bottomLeading) {
                        Color.clear.overlay { Image(uiImage: poster).resizable().scaledToFill() }.clipped()
                        if !wantsLoad || failed {
                            ClText(failed ? "Couldn't load. Tap to retry" : gifHint ? "GIF" : "Load", Cl.Roles.badge, tone: .body)
                                .padding(.horizontal, 7).padding(.vertical, 3).background(Color.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 6)).padding(8)
                        }
                    }
                    .frame(width: CGFloat(b[0]), height: CGFloat(b[1])).clipShape(RoundedRectangle(cornerRadius: 12))
                }
                .buttonStyle(.plain)
                .onAppear { EmbedRendered.shared.mark("\(embedRow)|\(url)") }
            } else if !wantsLoad && !failed {
                // Desktop's click-to-load placeholder (200 × 120): no request until the person opts in.
                Button { load = true } label: {
                    VStack(spacing: 6) {
                        ClIconView(icon: .image, size: 20, color: Cl.Colors.muted)
                        ClText((mediaUrl ?? url).lowercased().contains(".gif") ? "Load GIF" : "Load image", Cl.Roles.caption, tone: .secondary)
                        if let host { ClText(host, Cl.Roles.badge, tone: .tertiary).lineLimit(1) }
                    }
                    .frame(width: 200, height: 120)
                    .background(Cl.Colors.bright.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.bright.opacity(0.08), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Load image" + (host.map { " from \($0)" } ?? ""))
            } else if !wantsLoad || failed {
                Button { failed = false; load = true } label: {
                    HStack(spacing: 8) {
                        ClIconView(icon: .image, size: 16, color: Cl.Colors.muted)
                        ClText(failed ? "Couldn't load this image. Tap to retry." : "Load image" + (host.map { " from \($0)" } ?? ""), Cl.Roles.caption, tone: .secondary)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 12)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
            } else {
                // Desktop §11: a GIF sits in the GIF box (240 × 180 compact / 400 × 300 expanded); any other picture at its own shape
                // inside the media box (expanded 400 wide .. 448 tall; compact 320 × 240), never upscaled.
                let size = still.map { img -> CGSize in
                    let compact = EmbedPrefs.shared.compact
                    let cap: (Double, Double) = isGif ? (compact ? (240, 180) : (400, 300))
                        : { let b = embedMediaBox(aspect: Double(img.size.width / max(1, img.size.height)), caps: compact ? "compactPicture" : "expanded", minWidth: 0); return (b[0], b[1]) }()
                    let s = min(1, CGFloat(cap.0) / img.size.width, CGFloat(cap.1) / img.size.height)
                    return CGSize(width: img.size.width * s, height: img.size.height * s)
                } ?? CGSize(width: 300, height: 200)
                ZStack(alignment: .topTrailing) {
                    Cl.Colors.bright.opacity(0.04)
                    if let animated, playing, slot { AnimatedImage(image: animated) } else if let still { Image(uiImage: still).resizable().scaledToFill() }
                    if frozen || (isGif && playing && !slot) { GifTag().frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading) }
                    if isGif, !playing { ClIconView(icon: .play, size: 16, color: .white).frame(width: 36, height: 36).background(Color.black.opacity(0.45), in: Circle()).frame(maxWidth: .infinity, maxHeight: .infinity) }
                    if isGif {
                        Button(action: toggleFav) { ClIconView(icon: .star, size: 15, color: savedId != nil ? Cl.Colors.glow : .white).frame(width: 30, height: 30).background(Color.black.opacity(0.45), in: Circle()) }
                            .buttonStyle(.plain).padding(4).accessibilityLabel(savedId != nil ? "Remove from favorites" : "Add to favorites")
                    }
                }
                .frame(width: size.width, height: size.height)
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .contentShape(Rectangle())
                .gifSlot(want: isGif && !frozen && playing, force: started, granted: $slot)
                .onTapGesture { if isGif, !playing { started = true } else { viewer = true } }
                // CHAT-054 (blind): long-press a linked image to copy it (or its link).
                .contextMenu {
                    if let data, let img = ImageGuard.image(data, maxSide: 8192) { Button { UIPasteboard.general.image = img } label: { Label("Copy image", systemImage: "photo") } }
                    Button { UIPasteboard.general.string = url } label: { Label("Copy link", systemImage: "link") }
                }
                .accessibilityLabel("Linked image")
                .fullScreenCover(isPresented: $viewer) {
                    MediaLightbox(favourite: isGif ? savedId != nil : nil, onFavourite: toggleFav, onClose: { viewer = false }) {
                        if let animated, playing, slot { AnimatedImage(image: animated).aspectRatio(size.width / size.height, contentMode: .fit) }
                        else if let still { Image(uiImage: still).resizable().scaledToFit() }
                    }
                }
                .task(id: url) {
                    do {
                        let d: Data
                        if let copyFile { d = try await Core.shared.engine.embedMediaCopy(fileJson: copyFile, mime: copyMime ?? "image/gif") }
                        else { d = try await Core.shared.engine.remoteImage(url: mediaUrl ?? url) }
                        // The first frame only: off the main thread, bounded (the animation is decoded below, only when it is to move).
                        let px = BoundedGif.maxPx(points: 400)
                        let (r, kind) = await Task.detached(priority: .userInitiated) { (BoundedGif.decode(d, animate: false, maxPx: px), GifGuard.isAnimation(d)) }.value
                        still = r.still; data = d; gifKind = kind; frozen = r.frozen && kind && GifGuard.plan(d).plan != .animate
                        if r.still == nil && !(kind && frozen) { failed = true } else { EmbedRendered.shared.mark("\(embedRow)|\(url)") }
                    } catch { failed = true }
                }
                // Moving: decoded once it is to play AND a slot is free (`GifGuard.maxPlaying` at a time across the chat).
                .task(id: "\(url)#\(playing && slot && data != nil)") {
                    guard playing, slot, let d = data, isGif, !frozen, animated == nil else { return }
                    let px = BoundedGif.maxPx(points: 400)
                    let r = await Task.detached(priority: .userInitiated) { BoundedGif.decode(d, animate: true, maxPx: px) }.value
                    if !Task.isCancelled { animated = r.animated }
                }
            }
        }
    }
}

/// Desktop ServerInviteEmbed: who it is, members, expiry and uses, Join Server.
struct InviteCard: View {
    let code: String
    @State private var preview: InvitePreviewFfi?
    @State private var error: String?
    @State private var joining = false
    @State private var joinError: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let error {
                HStack(spacing: 10) {
                    ClIconView(icon: .servers, size: 18, color: Cl.Colors.faint)
                    VStack(alignment: .leading, spacing: 0) {
                        ClText(error, Cl.Roles.bodyStrong, tone: .secondary)
                        if error == "Invite expired" { ClText("This invite link is no longer valid.", Cl.Roles.caption, tone: .tertiary) }
                    }
                }
            } else if let p = preview {
                ClText(p.joined ? "You’re already in this server" : "You’ve been invited to join", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                HStack(spacing: 12) {
                    ServerIconView(serverId: p.serverId, name: p.name, attachment: p.iconAttachment, size: 44, radius: 12, inline: (p.iconAttachment != nil && p.iconKeyB64 != nil && p.iconNonceB64 != nil) ? (p.iconAttachment!, p.iconKeyB64!, p.iconNonceB64!) : nil)
                    VStack(alignment: .leading, spacing: 1) {
                        ClText(p.name, Cl.Roles.rowTitle, lines: 1)
                        if let d = p.description { ClText(d, Cl.Roles.caption, tone: .secondary, lines: 2) }
                        ClText(["\(Int(p.memberCount).formatted()) member\(p.memberCount == 1 ? "" : "s")", p.expiryLabel, p.usesLabel].compactMap { $0 }.joined(separator: " · "), Cl.Roles.caption, tone: .tertiary)
                    }
                }
                if let joinError { ClText(joinError, Cl.Roles.caption, tone: .careful) }
                if p.joined {
                    ClButton("Go to Server", size: .sm, fullWidth: true, icon: .check) { ChatNav.shared.openServer = p.serverId }
                } else {
                    ClButton("Join Server", size: .sm, loading: joining, fullWidth: true) {
                        Task {
                            joining = true
                            do { _ = try await Core.shared.engine.joinServer(input: code); preview = InvitePreviewFfi(serverId: p.serverId, name: p.name, description: p.description, memberCount: p.memberCount, expiryLabel: p.expiryLabel, usesLabel: p.usesLabel, joined: true, iconAttachment: p.iconAttachment, iconKeyB64: p.iconKeyB64, iconNonceB64: p.iconNonceB64); ChatNav.shared.openServer = p.serverId /* UT-N: land in the server, like desktop onJoin */ }
                            catch { joinError = errorText(error) }
                            joining = false
                        }
                    }
                }
            } else {
                ClText("Loading invite…", Cl.Roles.caption, tone: .tertiary)
            }
        }
        .padding(14).frame(maxWidth: 360, alignment: .leading)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
        .task(id: code) {
            // SRV-004 (blind): transient failures retry 2 s / 5 s / 12 s; only a dead invite is final.
            var attempt = 0
            while !Task.isCancelled {
                do { preview = try await Core.shared.engine.invitePreview(code: code); error = nil; return }
                catch {
                    let m = errorText(error); self.error = m
                    if m.range(of: "expired|invalid|not found|no longer|revoked|404|400", options: [.regularExpression, .caseInsensitive]) != nil || attempt >= 3 { return }
                    try? await Task.sleep(nanoseconds: [2_000_000_000, 5_000_000_000, 12_000_000_000][attempt]); attempt += 1
                }
            }
        }
    }
}
