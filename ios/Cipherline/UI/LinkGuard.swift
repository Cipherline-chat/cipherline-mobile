import SwiftUI
import UIKit
import WebKit

/// URL rules for anything a server or a stranger controls (security review L-8, L-9); the twin of Android `ui/LinkGuard.kt` (same rules, and
/// the same cases are unit-tested there). iOS: written blind, not compiled.
enum LinkGuard {
    /// Exact host, or any subdomain of `domain` (dot boundary: `evilyoutube.com` is NOT `youtube.com`).
    static func hostMatches(_ host: String, _ domain: String) -> Bool {
        let h = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: ".")), d = domain.lowercased()
        return h == d || h.hasSuffix("." + d)
    }
    static func hostIn(_ host: String, _ domains: [String]) -> Bool { domains.contains { hostMatches(host, $0) } }

    static let youtubeHosts = ["youtube-nocookie.com", "youtube.com", "ytimg.com", "google.com", "gstatic.com"]
    /// The YouTube embed may only navigate inside these (https, no user-info).
    static func youtubeNavigationAllowed(_ url: URL?) -> Bool {
        guard let u = url, u.scheme?.lowercased() == "https", u.user == nil, let h = u.host else { return false }
        return hostIn(h, youtubeHosts)
    }

    /// `update_url` from `/client-status`: https on cipherline.chat or a store host, else nil (the caller falls back to the website).
    static func updateURL(_ s: String?) -> String? {
        guard let s, let u = URL(string: s), u.scheme?.lowercased() == "https", u.user == nil, u.port == nil || u.port == 443, let h = u.host else { return nil }
        return hostIn(h, ["cipherline.chat", "play.google.com", "apps.apple.com", "itunes.apple.com"]) ? s : nil
    }

    /// The LiveKit address the API hands out: `wss` only, on this deployment's own domain, no user-info, default port.
    static func liveKitURLAllowed(_ s: String) -> Bool {
        guard let u = URL(string: s), u.scheme?.lowercased() == "wss", u.user == nil, u.port == nil || u.port == 443, let h = u.host, !s.contains(where: { $0.isWhitespace }) else { return false }
        let labels = (URL(string: ApiEnv.base)?.host ?? "").split(separator: ".")
        let base = (labels.count < 2 || labels.allSatisfy { Int($0) != nil }) ? "cipherline.chat" : labels.suffix(2).joined(separator: ".")
        return hostMatches(h, base)
    }

    // L-9: bidirectional overrides and zero-width / invisible characters can make a link read as another address.
    // The SAME set as the core's `invisible::is_invisible` (core/cl-sync/src/invisible.rs, audit I-14: five drifted copies became one). Written blind.
    // (Built from typed pieces: one long `+` chain of mapped ranges is too much for the Release type-checker, "unable to type-check in reasonable time".)
    private static let hiddenScalars: Set<UInt32> = {
        let ranges: [ClosedRange<UInt32>] = [
            0x0000...0x001F, 0x007F...0x009F, 0x17B4...0x17B5, 0x180B...0x180E,
            0x200B...0x200F, 0x2028...0x202E, 0x2060...0x206F, 0xFFF9...0xFFFB,
            0xE0000...0xE007F,
        ]
        let singles: [UInt32] = [0x00AD, 0x034F, 0x061C, 0x115F, 0x1160, 0x3164, 0xFEFF, 0xFFA0]
        var set = Set<UInt32>(singles)
        for r in ranges { for v in r { set.insert(v) } }
        return set
    }()
    static func hasHidden(_ s: String) -> Bool { s.unicodeScalars.contains { hiddenScalars.contains($0.value) } }
    static func stripHidden(_ s: String) -> String { String(String.UnicodeScalarView(s.unicodeScalars.filter { !hiddenScalars.contains($0.value) })) }

    /// `URL(string:)` refuses (older iOS) or rewrites a non-ASCII host: parse leniently so the host can still be shown.
    private static func parse(_ s: String) -> URL? {
        URL(string: s) ?? URL(string: s.addingPercentEncoding(withAllowedCharacters: CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-._~:/?#[]@!$&'()*+,;=%"))) ?? s)
    }
    /// A host written in non-ASCII, already in punycode, with a `user@` part, or hiding invisible characters asks before it opens.
    static func needsConfirm(_ url: String) -> Bool {
        guard let u = parse(stripHidden(url)), let host = u.host else { return hasHidden(url) }
        return hasHidden(url) || u.user != nil || host.contains("%") || host.unicodeScalars.contains { $0.value > 127 } || host.split(separator: ".").contains { $0.hasPrefix("xn--") }
    }
    /// The host exactly as the browser will connect to it.
    static func asciiHost(_ url: String) -> String {
        let h = parse(stripHidden(url))?.host ?? ""
        return h.isEmpty ? "an unknown address" : (URL(string: "https://" + h)?.host ?? h)
    }

    /// "This link goes to <real host>": shown before a look-alike link opens.
    static func confirm(_ url: String, open: @escaping () -> Void) {
        DispatchQueue.main.async {
            guard let root = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap({ $0.windows }).first(where: { $0.isKeyWindow })?.rootViewController else { return }
            var top = root; while let p = top.presentedViewController { top = p }
            // A bottom sheet on the app's popup surface (Android LinkConfirmSheet), not a system alert.
            var host: UIHostingController<LinkConfirmSheet>!
            host = UIHostingController(rootView: LinkConfirmSheet(host: asciiHost(url), onOpen: { host.dismiss(animated: true) { open() } }, onCancel: { host.dismiss(animated: true) }))
            host.view.backgroundColor = UIColor(Cl.Colors.deep)
            if let sh = host.sheetPresentationController { sh.detents = [.medium()]; sh.prefersGrabberVisible = true; sh.preferredCornerRadius = 24 }
            top.present(host, animated: true)
        }
    }
}

/// The YouTube embed's navigation policy (L-9): inside the allow-listed hosts only, over https; anything else is dropped.
final class YouTubeNavigationPolicy: NSObject, WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        decisionHandler(LinkGuard.youtubeNavigationAllowed(navigationAction.request.url) ? .allow : .cancel)
    }
}


/// "Check this link": the real host in large mono type, why it asks, Cancel (primary, safe) and Open.
struct LinkConfirmSheet: View {
    let host: String
    let onOpen: () -> Void
    let onCancel: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) { ClIconView(icon: .warning, size: 20, color: Cl.Colors.glow); ClText("Check this link", Cl.Roles.modalTitle) }
            ClText("It goes to", Cl.Roles.caption, tone: .tertiary)
            ClText(host, Cl.Roles.monoStrong).padding(12).frame(maxWidth: .infinity, alignment: .leading)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                .accessibilityLabel("Real address: \(host)")
            ClText("The address uses look-alike or hidden characters, or a part before an @, so check it is the site you expect.", Cl.Roles.bodySm, tone: .secondary)
            HStack(spacing: 8) {
                ClButton("Cancel", fullWidth: true, action: onCancel)
                ClButton("Open anyway", variant: .ghost, fullWidth: true, action: onOpen)
            }.padding(.top, 4)
            Spacer(minLength: 0)
        }
        .padding(20).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .environment(\.colorScheme, .dark)
    }
}
