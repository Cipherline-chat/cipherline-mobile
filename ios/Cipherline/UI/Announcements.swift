import SwiftUI

// Admin-authored announcement banners + the billing banners, merged into ONE host under the status
// bar (desktop AnnouncementBanners / TrialBanner / bannerStack). iOS twin of Android
// ui/Announcements.kt — WRITTEN BLIND. The core resolves presets and dismissals; the server resolves
// all targeting.

struct GateBanner: Identifiable {
    let id: String; let priority: Int; let tone: String; let title: String?; let body: String
    let icon: ClIcon; var endsIn: String? = nil
    /// Admin announcements start collapsed (one line, tap to expand); billing banners are NOT collapsible. (Declared here: memberwise-init order.)
    var collapsible = false
    var action: (String, () -> Void)? = nil
    var dismissLabel = "Dismiss"; var onDismiss: (() -> Void)? = nil
}

private func announcementIcon(_ name: String?, _ tone: String) -> ClIcon {
    switch name {
    case "megaphone", "bell": return .bell
    case "info", "coffee": return .info
    case "alert-triangle": return .warning
    case "alert-octagon", "alert-circle": return .error
    case "calendar-clock", "calendar": return .calendar
    case "shield": return .shield
    case "shield-alert": return .shieldAlert
    case "sparkles", "party-popper", "gift", "star", "heart": return .star
    case "rocket": return .upload
    case "wrench": return .wrench
    case "zap": return .signal
    case "clock": return .clock
    case "tag": return .hash
    case "check-circle-2": return .success
    case "flag": return .pin
    default: switch tone { case "danger": return .error; case "warning": return .warning; case "info": return .info; default: return .bell }
    }
}

@MainActor
final class BannerModel: ObservableObject {
    static let shared = BannerModel()
    @Published var items: [GateBanner] = []
    @Published private var response: String?
    @Published private var dismissed: String?
    private var uid: String?
    private var loop: Task<Void, Never>?
    private var kicked = false

    private var foregroundObserver: NSObjectProtocol?
    private var lastForegroundKick = Date.distantPast

    func start() {
        guard loop == nil, let uid = Core.shared.me else { return }
        self.uid = uid
        // ACC-090 (desktop SubscriptionContext:245): back from the web checkout refreshes billing at once (10 s throttle). Written blind, no Mac.
        foregroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            guard let self, Date().timeIntervalSince(self.lastForegroundKick) > 10 else { return }
            self.lastForegroundKick = Date(); self.kick()
        }
        dismissed = Core.shared.engine.setting(key: "announcement_dismissed_\(uid)")
        loop = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if let r = try? await Core.shared.engine.fetchAnnouncements() { self.response = r }
                await Billing.shared.refresh()
                self.rebuild()
                let end = Date().addingTimeInterval(300); self.kicked = false
                while Date() < end && !self.kicked && !Task.isCancelled { try? await Task.sleep(nanoseconds: 500_000_000) }
            }
        }
    }
    func stop() { loop?.cancel(); loop = nil; items = []; response = nil; foregroundObserver.map(NotificationCenter.default.removeObserver); foregroundObserver = nil }
    func kick() { kicked = true }
    private var lastResume = Date.distantPast
    /// Desktop SubscriptionContext: a checkout finishes in the browser, so coming back to the app is how "they just paid" is noticed.
    /// Re-read billing + banners on foreground, at most once per 10 s, instead of waiting out the 5 minute loop.
    func kickOnResume() { if Date().timeIntervalSince(lastResume) >= 10 { lastResume = Date(); kicked = true } }

    func rebuild() {
        guard let uid else { items = []; return }
        let eng = Core.shared.engine
        let today = ISO8601DateFormatter().string(from: Date()).prefix(10).description
        var out: [GateBanner] = []
        if let st = Billing.shared.statusJson {
            let shows = Int64(eng.setting(key: "pastdue_banner_shows_\(uid)") ?? "") ?? 0
            if let raw = billingBanner(statusJson: st, today: today, trialDismissedDay: eng.setting(key: "trial_banner_dismissed_\(uid)"), pastDueShows: shows, policyJson: StorePolicy.json),
               let b = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] {
                let pastDue = b["kind"] as? String == "past_due"; let tone = b["tone"] as? String ?? "info"
                out.append(GateBanner(id: "billing-\(b["kind"] as? String ?? "")", priority: pastDue ? 90 : (tone == "warning" ? 64 : 50), tone: tone, title: b["title"] as? String,
                    body: (b["body"] as? String ?? "") + ((b["price"] as? String).flatMap { $0.isEmpty ? nil : "  " + $0 } ?? ""), icon: pastDue ? .warning : .clock,
                    action: (b["action"] as? String).flatMap { $0.isEmpty ? nil : ($0, { openURL("https://cipherline.chat/account") }) },
                    dismissLabel: pastDue ? "Dismiss" : "Dismiss until tomorrow",
                    onDismiss: { [weak self] in
                        if pastDue { try? eng.setSetting(key: "pastdue_banner_shows_\(uid)", value: String(shows + 1)) } else { try? eng.setSetting(key: "trial_banner_dismissed_\(uid)", value: today) }
                        self?.rebuild()
                    }))
            }
        }
        if let resp = response {
            var ends: [String: Int64] = [:]
            if let o = (try? JSONSerialization.jsonObject(with: Data(resp.utf8))) as? [String: Any], let arr = o["banners"] as? [[String: Any]] {
                let f = ISO8601DateFormatter()
                for b in arr { if let id = b["id"] as? String, let e = b["ends_at"] as? String, let d = f.date(from: e) { ends[id] = Int64(d.timeIntervalSince1970 * 1000) } }
            }
            let endsJson = String(decoding: (try? JSONSerialization.data(withJSONObject: ends)) ?? Data("{}".utf8), as: UTF8.self)
            let vis = announcementsVisible(responseJson: resp, dismissedJson: dismissed, nowMs: Int64(Date().timeIntervalSince1970 * 1000), endsAtMsByIdJson: endsJson)
            if let o = (try? JSONSerialization.jsonObject(with: Data(vis.utf8))) as? [String: Any] {
                for key in ["visible", "overflow"] {
                    for a in (o[key] as? [[String: Any]]) ?? [] {
                        guard let id = a["id"] as? String else { continue }
                        let tone = a["tone"] as? String ?? "neutral"
                        out.append(GateBanner(id: "announcement-\(id)", priority: ["danger": 85, "warning": 68, "info": 58][tone] ?? 55, tone: tone, title: a["title"] as? String, body: a["body"] as? String ?? "",
                            icon: announcementIcon(a["icon"] as? String, tone), endsIn: a["ends_in"] as? String,
                            collapsible: true,
                            onDismiss: (a["dismissible"] as? Bool == true) ? { [weak self] in
                                let next = announcementsDismiss(dismissedJson: self?.dismissed, bannerId: id)
                                try? eng.setSetting(key: "announcement_dismissed_\(uid)", value: next); self?.dismissed = next; self?.rebuild()
                            } : nil))
                    }
                }
            }
        }
        items = out.sorted { $0.priority > $1.priority }
    }
}

struct BannerHost: View {
    @ObservedObject var model: BannerModel
    @State private var expanded = false
    var body: some View {
        if !model.items.isEmpty {
            VStack(spacing: 6) {
                ForEach(expanded ? model.items : Array(model.items.prefix(2))) { BannerCard(b: $0) }
                if model.items.count > 2 {
                    Button { expanded.toggle() } label: { ClText(expanded ? "Show fewer" : "+\(model.items.count - 2) more", Cl.Roles.chip, tone: .accent).padding(8) }.frame(maxWidth: .infinity, alignment: .trailing)
                }
            }
            .padding(.horizontal, 10).padding(.top, 6).padding(.bottom, 4)
            .background(Cl.Colors.abyss)
        }
    }
}

private struct BannerCard: View {
    let b: GateBanner
    /// Per-view only (the host ForEach keys by id), never persisted.
    @State private var open = false
    var body: some View {
        let accent: Color = { switch b.tone { case "danger": Cl.Colors.flash; case "warning": Cl.Colors.glow; case "info": Cl.Colors.lume; default: Cl.Colors.muted } }()
        HStack(alignment: .top, spacing: 10) {
            ClIconView(icon: b.icon, size: 17, color: accent).padding(.top, 2)
            if b.collapsible && !open {
                // One compact line: title (or the body when untitled), truncated, with the expand chevron.
                Button { open = true } label: {
                    HStack(spacing: 6) {
                        if let t = b.title { ClText(t, Cl.Roles.rowTitle, color: accent).lineLimit(1) }
                        else { ClText(b.body, Cl.Roles.bodySm).lineLimit(1) }
                        Spacer(minLength: 0)
                        ClIconView(icon: .chevronDown, size: 16, color: Cl.Colors.muted)
                    }
                    .frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(b.title ?? b.body)
                .accessibilityValue("Collapsed")
                .accessibilityHint("Expands the announcement")
                .accessibilityAddTraits(.isButton)
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
            VStack(alignment: .leading, spacing: 2) {
                if b.collapsible {
                    // The header doubles as the collapse control; the body below keeps its tappable links.
                    Button { open = false } label: {
                        HStack(spacing: 6) {
                            if let t = b.title { ClText(t, Cl.Roles.rowTitle, color: accent) }
                            Spacer(minLength: 0)
                            ClIconView(icon: .chevronUp, size: 16, color: Cl.Colors.muted)
                        }
                        .frame(minHeight: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(b.title ?? "Announcement")
                    .accessibilityValue("Expanded")
                    .accessibilityHint("Collapses the announcement")
                    .accessibilityAddTraits(.isButton)
                } else if let t = b.title { ClText(t, Cl.Roles.rowTitle, color: accent) }
                // L-13: the body is server text. Plain (NOT Markdown-parsed: `[x](any-scheme:...)` must not become a link); only https URLs
                // without credentials are tappable, and they open through the same opener as chat links (look-alike confirm, http/https only).
                Text(linked(b.body + (b.endsIn.map { " · \($0)" } ?? ""))).font(.custom("Nunito-Regular", size: 14)).foregroundColor(Cl.Colors.text).tint(Cl.Colors.lume)
                    .environment(\.openURL, OpenURLAction { url in openLink(url.absoluteString); return .handled })
                if let a = b.action { ClButton(a.0, variant: b.tone == "danger" ? .danger : .ghost, size: .sm, action: a.1).padding(.top, 6) }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 2)
            }
            if let d = b.onDismiss { ClIconButton(icon: .close, label: b.dismissLabel, action: d).frame(width: 44, height: 44) }
        }
        .padding(.leading, 12).padding(.vertical, 8).padding(.trailing, 4)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(accent.opacity(0.28)))
    }
    /// Written blind (Mac unreachable).
    private func linked(_ s: String) -> AttributedString {
        var out = AttributedString(s)
        guard let re = try? NSRegularExpression(pattern: "https://[^\\s<>\"]+") else { return out }
        let ns = s as NSString
        for m in re.matches(in: s, range: NSRange(location: 0, length: ns.length)) {
            let url = ns.substring(with: m.range).trimmingCharacters(in: CharacterSet(charactersIn: ".,);!?"))
            guard let u = URL(string: url), u.scheme?.lowercased() == "https", u.user == nil, u.password == nil, u.host?.isEmpty == false,
                  let sr = Range(NSRange(location: m.range.location, length: url.utf16.count), in: s),
                  let ar = Range(sr, in: out) else { continue }
            out[ar].link = u
            out[ar].underlineStyle = .single
        }
        return out
    }
}
