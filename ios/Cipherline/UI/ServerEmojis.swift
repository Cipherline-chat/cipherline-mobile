import SwiftUI

private struct EmojiServerIdKey: EnvironmentKey { static let defaultValue: String? = nil }

extension EnvironmentValues {
    /// The server whose emoji list a `<:name:id>` token resolves against: the open channel's server (nil in a DM).
    var emojiServerId: String? {
        get { self[EmojiServerIdKey.self] }
        set { self[EmojiServerIdKey.self] = newValue }
    }
}

/// Custom SERVER emojis (desktop `EmojiImage.tsx`, `useServerEmojiUrl`, `emojiGlyphState`). The core
/// owns the list, the encrypted download and the cache; this draws the image, the loading pulse and
/// the "unavailable" glyph.
final class ServerEmojis: ObservableObject {
    static let shared = ServerEmojis()
    /// Bumped when a requested image arrives, so a text run holding a placeholder re-draws.
    @Published var version = 0
    private let cache = NSCache<NSString, NSData>()
    private var inflight = Set<String>()
    private var failures: [String: Int] = [:]

    init() { cache.totalCostLimit = DeviceClass.cacheBytes(6 * 1024 * 1024) }

    private func key(_ serverId: String?, _ id: String) -> NSString { "\(serverId ?? "-")/\(id)" as NSString }

    /// `serverId` nil (a DM, a quote) resolves from the core's archive of every emoji this phone has seen.
    func bytes(_ serverId: String?, _ id: String) -> Data? { cache.object(forKey: key(serverId, id)) as Data? }

    /// Start loading an image once; `version` changes when it lands. An image that cannot load YET (offline, a blip, resume from sleep) is
    /// unknown, never deleted: it retries on the core's back-off (2s, 8s, 20s, 60s, then every 120s), 8 tries per visit; while it is not
    /// loaded the view shows the loading pulse, never "unavailable".
    func request(_ serverId: String?, _ id: String) {
        let k = key(serverId, id)
        guard cache.object(forKey: k) == nil, !inflight.contains(k as String) else { return }
        inflight.insert(k as String)
        Task.detached { [self] in
            let img = await Core.shared.engine.serverEmojiImage(serverId: serverId, emojiId: id)
            await MainActor.run {
                inflight.remove(k as String)
                if let img { cache.setObject(img.bytes as NSData, forKey: k, cost: img.bytes.count); failures[k as String] = nil; version += 1 }
                else if (failures[k as String] ?? 0) < 8 {   // ~5.5 minutes of retries; a still-visible emoji's task asks again after that
                    let n = failures[k as String] ?? 0; failures[k as String] = n + 1
                    let delayMs = Core.shared.engine.emojiRetryDelayMs(attempt: UInt32(n))
                    Task { try? await Task.sleep(nanoseconds: delayMs * 1_000_000); self.request(serverId, id) }
                }
            }
        }
    }

    /// `loading` | `resolved` | `unavailable` (see core `server_emoji_state`).
    func state(_ serverId: String?, _ id: String) -> String { Core.shared.engine.serverEmojiState(serverId: serverId, emojiId: id) }

    /// A still (first frame) scaled to `side`, for inline text; nil until the image has loaded.
    func still(_ serverId: String?, _ id: String, side: CGFloat) -> UIImage? {
        guard let d = bytes(serverId, id), let img = ImageGuard.image(d) else { return nil }
        return UIGraphicsImageRenderer(size: CGSize(width: side, height: side)).image { _ in
            let s = min(side / img.size.width, side / img.size.height)
            let w = img.size.width * s, h = img.size.height * s
            img.draw(in: CGRect(x: (side - w) / 2, y: (side - h) / 2, width: w, height: h))
        }
    }
}

/// Desktop `EmojiPlaceholder`: a gentle pulse while loading.
struct EmojiPulse: View {
    let size: CGFloat
    @ClReduceMotion private var reduce
    @State private var on = false
    var body: some View {
        RoundedRectangle(cornerRadius: size / 5).fill(Cl.Colors.surface)
            .overlay(ClIconView(icon: .smile, size: size * 0.6, color: Cl.Colors.faint))
            .opacity(reduce ? 0.6 : (on ? 0.9 : 0.4))
            .clAmbientLoop($on, .easeInOut(duration: 0.9).repeatCount(9, autoreverses: true))   // bounded, only while visible (Ambient.swift)
            .frame(width: size, height: size)
    }
}

/// One server emoji by id: pulse while the list or image loads, the image when resolved, a muted
/// glyph when the list loaded and the id is not in it. Long-press offers "Save to My Emojis".
struct ServerEmojiImage: View {
    let serverId: String?
    let id: String
    let name: String
    let size: CGFloat
    var saveable = false
    @ObservedObject private var store = ServerEmojis.shared
    @ObservedObject private var core = Core.shared
    @ClReduceMotion private var reduce
    @State private var listVersion = 0
    var body: some View {
        let _ = listVersion
        let state = store.state(serverId, id)
        Group {
            if state == "unavailable" {
                // Never seen on this phone and not in the loaded list: show the message's own `:name:` as muted text (never a broken image).
                Text(":\(name):").font(.system(size: max(8, min(14, size * 0.36)))).foregroundColor(Cl.Colors.faint).lineLimit(1).minimumScaleFactor(0.6)
                    .accessibilityLabel(serverId == nil ? ":\(name): — emoji unavailable here" : ":\(name): — emoji no longer available")
            } else if state == "resolved", let d = store.bytes(serverId, id), let image = PersonalEmojis.animated(d) ?? ImageGuard.image(d) {
                if reduce || image.images == nil { Image(uiImage: image.images?.first ?? image).resizable().scaledToFit() }
                else { AnimatedImage(image: image) }
            } else {
                EmojiPulse(size: size)
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel(":\(name):")
        .contextMenu { if saveable { SaveEmojiButton(id: id, serverId: serverId, name: name) } }
        .task(id: "\(serverId ?? "")/\(id)#\(state)") {
            if state == "loading", let sid = serverId { core.engine.ensureServerEmojis(serverId: sid) }   // single-flight per server, retried on the core's back-off
            else if state == "resolved" { store.request(serverId, id) }
        }
        .onReceive(core.events) { e in if case .ownDataChanged = e { listVersion += 1 } }
    }
}

/// Desktop `saveToMyEmojisItem`: "Save to My Emojis", or a disabled "In My Emojis"; the outcome is the desktop toast text.
struct SaveEmojiButton: View {
    let id: String
    let serverId: String?
    let name: String
    @State private var result: String?
    var body: some View {
        let inLibrary = Core.shared.engine.myEmojis().contains { $0.id == id }
        if inLibrary { Button("In My Emojis") {}.disabled(true) }
        else {
            Button { Task {
                let r = await Core.shared.engine.saveToMyEmojis(emojiId: id, serverId: serverId, name: name)
                Toasts.show(r.message)
            } } label: { Label("Save to My Emojis", systemImage: "bookmark") }
        }
    }
}

/// Where a tapped `#channel` link goes: the same open request a channel notification uses.
enum ChannelNav {
    /// ui-3 #17: the channel id of the last tapped `#channel` link (a link jump replaces the open channel).
    @MainActor static var lastTapped: String?
    @MainActor static func open(_ channelId: String) { lastTapped = channelId; DispatchQueue.main.async { Push.shared.openRequest = channelId } }   // never inside a view update (openURL runs in one)
}

/// `#na…` at the end of the draft in a server channel: matching channels to pick (desktop's `#` list,
/// at most 10). `onPick(name, channelId, startUtf16)`.
struct ChannelRefPicker: View {
    let draft: String
    let serverId: String
    let onPick: (String, String, Int) -> Void
    var body: some View {
        let engine = Core.shared.engine
        if let q = engine.channelTrigger(draft: draft), !SuggestionGate.closed(draft, at: Int(q.start)) {
            let hits = engine.channelCandidates(serverId: serverId, query: q.query, limit: 10)
            if !hits.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ClText("CHANNELS", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 14).padding(.vertical, 4)
                        ForEach(hits, id: \.channelId) { c in
                            Button {
                                let s = Int(q.start)
                                let head = Array(draft.utf16.prefix(s))
                                let after = String(utf16CodeUnits: head, count: head.count) + "#" + c.name + " "
                                SuggestionGate.picked(after, at: s, end: (after as NSString).length)
                                onPick(c.name, c.channelId, s)
                            } label: {
                                HStack(spacing: 10) {
                                    if let e = c.iconEmoji { Text(e) } else { ClIconView(icon: c.kind == "text" ? .hash : .speaker, size: 18, color: Cl.Colors.muted) }
                                    ClText(c.name, Cl.Roles.body, lines: 1)
                                    if let cat = c.category { ClText(cat, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                                    Spacer(minLength: 0)
                                }
                                .padding(.horizontal, 14).padding(.vertical, 8).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 6)
                }
                // As tall as its rows (a ScrollView alone filled the whole cap), on the popup surface (deep + hairline).
                .frame(height: min(220, CGFloat(hits.count) * 40 + 40))
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
                .padding(.horizontal, 12).padding(.vertical, 4)
            }
        }
    }
}

/// A brief message over the window (the phone's toast), for outcomes that have no screen of their own.
enum Toasts {
    @MainActor static func show(_ text: String) {
        guard let window = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.keyWindow }).first else { return }
        let label = UILabel()
        label.text = "  \(text)  "; label.numberOfLines = 0; label.textAlignment = .center
        label.font = UIFont(name: "Nunito-Regular", size: 14) ?? .systemFont(ofSize: 14)
        label.textColor = .white; label.backgroundColor = UIColor(white: 0.12, alpha: 0.96)
        label.layer.cornerRadius = 12; label.layer.masksToBounds = true
        let w = min(window.bounds.width - 48, 320)
        let h = label.sizeThatFits(CGSize(width: w, height: .greatestFiniteMagnitude)).height + 20
        label.frame = CGRect(x: (window.bounds.width - w) / 2, y: window.bounds.height - window.safeAreaInsets.bottom - 110 - h, width: w, height: h)
        label.accessibilityTraits = .staticText
        window.addSubview(label)
        UIAccessibility.post(notification: .announcement, argument: text)
        UIView.animate(withDuration: 0.2, delay: 2.6, options: [], animations: { label.alpha = 0 }) { _ in label.removeFromSuperview() }
    }
}
