import Foundation

/// Desktop's copy pools for the small personality touches (`utils/eggPools.ts`, `utils/composerFun.ts`), ported
/// verbatim. Structural triggers only. CHAT-077 / 106 / 124 / 151. Written blind (no Mac): the pools and pure
/// helpers mirror `android/.../ui/DelightPools.kt`; wiring into the views is listed in docs/handoff/small-gaps-2.md.
enum DelightPools {
    static func pickRotating<T>(_ pool: [T], _ seq: Int) -> T { pool[((seq % pool.count) + pool.count) % pool.count] }
    static func pickEscalating<T>(_ pool: [T], _ step: Int) -> T { step < 0 ? pool[0] : pool[min(step, pool.count - 1)] }

    static let encryptingPool = ["Encrypting…", "Scrambling bits…", "Doing the math…", "Locking it up…"]
    static let uploadStreakPool = ["Encrypting. Again.", "Encrypting. Still.", "Yes, this one too.", "Same math, new file."]
    static let uploadStreakAt = 3
    private static var streak = 0

    static func uploadLabel(_ filename: String, streak: Int) -> String {
        if streak >= uploadStreakAt { return pickEscalating(uploadStreakPool, streak - uploadStreakAt) }
        let hash = filename.count * 31 + Int(filename.unicodeScalars.first?.value ?? 0)
        return encryptingPool[hash % encryptingPool.count]
    }
    static func nextUploadLabel(_ filename: String) -> String { defer { streak += 1 }; return uploadLabel(filename, streak: streak) }
    static func resetUploadStreak() { streak = 0 }

    static let lockPool = ["still encrypted.", "yes, still.", "it’s not going to stop being encrypted.", "…"]

    static let channelNameEggs: [String: [String]] = [
        "general": ["the default. bold.", "every server has one. this one’s encrypted, at least.", "naming is hard. we get it."],
        "memes": ["encrypted memes. same as unencrypted memes, but private.", "the server can’t see them either. tragic.", "hope they’re good ones."],
        "random": ["a channel for everything, which means a channel for nothing.", "where topics go to stop being topics.", "no theme, no rules, still encrypted."],
        "announcements": ["it’ll get two posts, then silence. every time.", "the one channel nobody mutes. allegedly.", "big words go here, apparently."],
    ]
    static func channelNameEgg(_ raw: String, _ seq: Int) -> String? {
        var key = raw.trimmingCharacters(in: .whitespaces).lowercased()
        while key.hasPrefix("#") { key.removeFirst() }
        key = key.split(whereSeparator: { $0.isWhitespace }).joined(separator: "-")
        return channelNameEggs[key].map { pickRotating($0, seq) }
    }

    static let onTheHourLines = ["Right on the hour.", "Sent at exactly :00.", "Top of the hour. Nice timing."]
    static let firstTodayMorningLines = ["Good morning.", "Morning. First one’s out.", "And the day begins."]
    static let firstTodayLines = ["First message today.", "That’s today’s first.", "Day’s first message, out."]
    static let rareSendLines = ["Off it goes.", "And just like that.", "Another one.", "Sent. Carry on.", "One more for the pile.", "Gone. Edit still works."]
    static let firstTodayChance = 1.0 / 8
    static let rareSendLineChance = 1.0 / 400
    static func firstTodayPool(hour: Int) -> [String] { (5...11).contains(hour) ? firstTodayMorningLines : firstTodayLines }
}
