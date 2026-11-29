import Foundation

/// Share audio as a separately gated stream (docs/specs/share-audio-connection.md; Android `calls/ShareAudioHelper.kt`).
///
/// A phone that shares its screen WITH audio may publish that audio from a SECOND LiveKit connection whose identity is
/// `<userId>~share-audio` (display name "<Name> (screen audio)"; only a `screenShareAudio` track). The helper is part of the
/// sharer, never a person: every viewer hides it from lists / grids / counts / cues and plays its audio only while it is
/// watching THAT SHARER's share. Pure, so every rule is a unit test (the Room wiring lives in `CallRoom`).
///
/// Identity rules. Real identities are server-issued user UUIDs, which never contain `~`, so a helper is exactly
/// `<owner>~share-audio` where `<owner>` is non-empty and contains no `~`. Stricter than a plain `hasSuffix` (Android): the bare
/// suffix, `~share-audio~share-audio` and a nested `x~y~share-audio` are NOT helpers (they would map to a bogus owner), and
/// matching is case-sensitive, so none of them can hide a real person or hand a stranger's audio to a sharer's Watch.
enum ShareAudioHelper {
    static let suffix = "~share-audio"

    /// The sharer a helper identity belongs to; nil for anything that is not a well-formed helper identity.
    static func owner(_ identity: String?) -> String? {
        guard let identity, identity.hasSuffix(suffix) else { return nil }
        let o = String(identity.dropLast(suffix.count))
        return (o.isEmpty || o.contains("~")) ? nil : o
    }

    static func isHelper(_ identity: String?) -> Bool { owner(identity) != nil }

    /// The identity a participant's share audio is accounted under: the sharer for a helper, else the identity itself.
    static func accountId(_ identity: String) -> String { owner(identity) ?? identity }

    static func helperIdentity(userId: String) -> String { userId + suffix }

    /// Identities that are people (helpers dropped): rosters, counts, key-request audiences, "alone in call".
    static func people(_ identities: [String]) -> [String] { identities.filter { !isHelper($0) } }

    // MARK: Watch gate

    /// Whether a helper's `screenShareAudio` publication should be subscribed: only while this viewer WATCHES the sharer
    /// AND the sharer's share is up (a share that ended takes its audio with it, even if a stale Watch lingers for a moment).
    static func wantsAudioSubscribed(ownerWatched: Bool, ownerSharing: Bool) -> Bool { ownerWatched && ownerSharing }

    /// One decision for any share-audio publication on the wire: `identity` publishes it, `watching` = sharers this viewer
    /// watches, `sharing` = sharers whose share is currently up. A plain participant's own share audio keeps the old rule
    /// (watched => subscribed); a helper's also needs the share to be up. Nobody is ever subscribed to what they did not Watch.
    static func shareAudioWanted(identity: String, watching: Set<String>, sharing: Set<String>, selfId: String?) -> Bool {
        let acct = accountId(identity)
        if acct == selfId { return false } // never hear our own share back
        guard watching.contains(acct) else { return false }
        return isHelper(identity) ? wantsAudioSubscribed(ownerWatched: true, ownerSharing: sharing.contains(acct)) : true
    }

    // MARK: Volume

    /// The volume a remote audio track plays at, 0...2 (Output volume x per-person), or nil = leave the track alone.
    /// A helper only ever has share audio; anything else it publishes is silenced (it must never become audible as a "person").
    /// Deafen mutes both; a moderator deafen mutes microphones only (share audio and video keep going).
    static func playbackVolume(identity: String, isShareAudio: Bool, deaf: Bool, serverDeaf: Bool,
                               master: Double, voiceVolume: (String) -> Double, voiceMuted: (String) -> Bool,
                               shareVolume: (String) -> Double, shareMuted: (String) -> Bool) -> Double {
        let acct = accountId(identity)
        if isShareAudio { return (deaf || shareMuted(acct)) ? 0 : master * shareVolume(acct) / 100 }
        if isHelper(identity) { return 0 }
        return (deaf || serverDeaf || voiceMuted(acct)) ? 0 : master * voiceVolume(acct) / 100
    }
}

/// Fallback when the share-audio helper is not available: the sharer's sound is MIXED into its microphone track, so Watch cannot gate
/// it (heard whether or not the share is watched, silent while the sharer is muted). A Watch button on such a share promises control
/// it does not have, so phones start watching it on their own. Android twin: `ShareAutoWatch` in `ShareAudioHelper.kt`.
enum ShareAutoWatch {
    /// The share is up, its sharer says the sound is mixed, this viewer is not watching it and did not stop watching on purpose.
    static func shouldAutoWatch(sharerMixed: Bool, sharing: Bool, watching: Bool, declined: Bool) -> Bool {
        sharerMixed && sharing && !watching && !declined
    }

    /// A decline lasts for that share only: forget everyone whose share is gone or no longer mixed (`live` = sharing AND mixed now).
    static func keepDeclined(_ declined: Set<String>, live: Set<String>) -> Set<String> { declined.intersection(live) }
}
