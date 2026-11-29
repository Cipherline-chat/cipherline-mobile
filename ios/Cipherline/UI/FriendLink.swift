import Foundation

// A friend's profile-share link (https://cipherline.chat/ref/<CODE>, cipherline://ref/<CODE>) opened while SIGNED IN names a
// person: look them up (GET /v1/friends/by-link/<CODE>) and open their ordinary profile, whose friend button does the rest.
// Signed out, the same link still pre-fills sign-up (Attribution.fromLink) — untouched. Android: ui/FriendLink.kt.
// iOS: written blind — it has not been run against a live API.

enum FriendLink {
    /// The referral code inside a link, or nil when `text` isn't a referral link (the core's strict parser).
    static func codeOf(_ text: String) -> String? {
        guard let a = parseAttribution(text: text), a.kind == "ref" else { return nil }
        return a.code
    }

    /// Look the code up and open the profile (your own included: the profile page shows Edit profile for you). False = nothing matched.
    @MainActor static func openProfile(code: String) async -> Bool {
        let path = "/friends/by-link/" + (code.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? code)
        let reply = try? await Core.shared.engine.apiJson(method: "GET", path: path, bodyJson: nil)
        switch FriendLinkOutcome.from(reply: reply) {
        case .open(let id, _): ProfileNav.shared.open(id); return true
        case .noMatch: return false
        }
    }

    /// A tapped / opened link while signed in: open the profile, or say gently that it matches nobody.
    nonisolated static func handle(code: String) {
        Task { @MainActor in if !(await openProfile(code: code)) { ChatNav.shared.notice = FriendLinkOutcome.noMatchLine } }
    }
}
