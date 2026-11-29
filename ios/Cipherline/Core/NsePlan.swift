import Foundation

/// ios-nse: the pure decisions of the Notification Service Extension (Foundation only, so the logic tests compile it alone).
///
/// The server's message wake for an NSE device is a VISIBLE alert ("Cipherline" / "New message", `mutable-content`). iOS shows whatever
/// the extension hands back, and WITHOUT Apple's `com.apple.developer.usernotifications.filtering` entitlement it cannot hand back
/// "nothing". So every push ends in exactly one of these:
/// * `.fallback`: the core could not be opened (phone not unlocked since restart, no shared database yet, signed out, time ran out):
///   the server's generic text stands. Never wrong, never content.
/// * `.announce`: one notification per conversation, built by the same rules the app uses; the first one replaces the push itself.
/// * `.quiet`: the pass ran and there is nothing to announce (a muted chat, read on another device, another device in use, a call key,
///   a reaction the level does not ring for). Without the entitlement: a PASSIVE, silent, content-free line in Notification Center that
///   the next pass / the app removes. With it (`CL_NSE_FILTERING=1`): dropped.
enum NsePlan {
    enum Outcome: Equatable { case fallback, quiet, announce }

    static let fallbackTitle = "Cipherline"
    static let fallbackBody = "New message"
    static let quietTitle = "Cipherline"
    /// Shown only when there is nothing to announce AND nothing already in Notification Center to stand in for (see `mirrorSource`).
    static let quietBody = "You're all caught up"
    /// `userInfo` marks: the extension built it / it is a quiet placeholder (removed later) / the core could not open.
    static let markKey = "nse"
    static let quietKey = "nse_quiet"
    static let quietThread = "cl.quiet"

    /// The pass budget (core work) and the hard stop for building the notifications, counted from `didReceive`. iOS gives ~30 s and
    /// calls `serviceExtensionTimeWillExpire` at the end; everything is handed back well before.
    static let passBudgetMs: UInt64 = 16_000
    static let buildDeadline: TimeInterval = 24

    static func outcome(opened: Bool, signedIn: Bool, notices: Int) -> Outcome {
        guard opened, signedIn else { return .fallback }
        return notices > 0 ? .announce : .quiet
    }

    /// Only a wake is rewritten; anything else that reaches the extension (a future visible push type) is left exactly as sent.
    static func handles(pushType t: String?) -> Bool { t == "wake" }

    /// B4: "On the lock screen" with no stored choice follows Screen Lock: `hide` (generic "New message", no sender, no picture, no image preview) while it is on,
    /// `show` while it is off (today's behaviour). An explicit choice (show / hide / none) always wins. The same rule runs in the app, the NSE and on Android.
    static func lockMode(stored: String?, screenLockOn: Bool) -> String { stored ?? (screenLockOn ? "hide" : "show") }

    /// Whether the stored Screen Lock record (`screenlock.settings`, JSON with `enabled`) turns it on. nil = never set = off; a record that does not parse
    /// counts as ON (fail closed, like the lock itself).
    static func screenLockOn(raw: String?) -> Bool {
        guard let raw else { return false }
        guard let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] else { return true }
        return (j["enabled"] as? Bool) ?? true
    }

    /// The message preview a banner uses: the user's setting, or "hidden" while the phone is locked and "On the lock screen" is not
    /// "show" (the app's M-3 rule; the app posts the full text after unlock when it is running, the extension cannot wait for that).
    static func effectivePreview(preview: String?, lockMode: String, locked: Bool) -> String {
        if locked && lockMode != "show" { return "hidden" }
        return preview ?? "full"
    }

    /// A15 (IOS-05): the body of the "Reply not sent yet" banner. The typed text appears only when the phone is UNLOCKED and the preview rules allow it: a failed
    /// quick reply used to print "“my code is 482913” goes when…" on the lock screen. The reply itself is already queued, so nothing is lost by saying less.
    static func replyFailureBody(text: String, preview: String?, lockMode: String, locked: Bool) -> String {
        let generic = "Your reply goes when Cipherline is back online."
        if locked || effectivePreview(preview: preview, lockMode: lockMode, locked: locked) != "full" { return generic }
        return "“\(text)” goes when Cipherline is back online."
    }

    /// Quiet (no sound, no screen wake, straight to Notification Center): the rules held it (Do Not Disturb, master switch), or the
    /// phone is locked with "Don't show" (the app holds those until unlock; the extension cannot, so it delivers them without a sound).
    static func passive(show: Bool, lockMode: String, locked: Bool) -> Bool {
        !show || (locked && lockMode == "none")
    }

    static func sound(show: Bool, ruleSound: Bool, lockMode: String, locked: Bool) -> Bool {
        show && ruleSound && !(locked && lockMode == "none")
    }

    /// The order notifications are handed back in: the newest message first (it replaces the push itself, so the banner the person
    /// sees is the latest), then friend notices, then missed calls. `newestAtMs` = the newest line's time per message notification.
    static func leadOrder(messageNewestAtMs: [Int64], friends: Int, missed: Int) -> [Lead] {
        let msgs = messageNewestAtMs.enumerated().sorted { $0.element > $1.element }.map { Lead.message($0.offset) }
        return msgs + (0..<friends).map { Lead.friend($0) } + (0..<missed).map { Lead.missed($0) }
    }

    enum Lead: Equatable { case message(Int), friend(Int), missed(Int) }

    /// Build-setting switch, Info.plist `CLNseFiltering` = "1" (needs the Apple entitlement in the same build).
    static func filteringOn(_ plistValue: String?) -> Bool { plistValue == "1" }

    /// Owner 2026-11-25: never show a "nothing new" line. Without the filtering entitlement iOS must display something, so when there is
    /// nothing to announce the push stands in for the newest message notification already in Notification Center (a copy, delivered
    /// passively, with the original removed): the list looks exactly as it did. `nil` = nothing to stand in for (quiet placeholder).
    static func mirrorSource(delivered: [(id: String, conversationId: String?, quiet: Bool, at: Date)]) -> String? {
        delivered.filter { !$0.quiet && $0.conversationId != nil }.max { $0.at < $1.at }?.id
    }

    /// Delivered quiet placeholders from earlier pushes (identifiers to remove now that a newer pass ran).
    static func staleQuiet(delivered: [(id: String, quiet: Bool)]) -> [String] { delivered.filter { $0.quiet }.map { $0.id } }

    /// Delivered banners that the new notification for `conversationId` replaces (the app posts with identifier = conversation id; the
    /// extension's own lead banner has the push's identifier, so both are matched by the `conversation_id` they carry).
    static func replaced(delivered: [(id: String, conversationId: String?)], conversationId: String) -> [String] {
        delivered.filter { $0.id == conversationId || $0.conversationId == conversationId }.map { $0.id }
    }

    /// The app's side: whether to register for NSE alerts. Only a build that carries the extension AND keeps its database in the
    /// shared container (where the extension can open it); everything else keeps today's silent wakes.
    static func registerAsNse(extensionBundled: Bool, sharedStore: Bool) -> Bool { extensionBundled && sharedStore }
}
