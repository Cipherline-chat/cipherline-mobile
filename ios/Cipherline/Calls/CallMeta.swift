import Foundation

/// LiveKit participant-metadata contract, ported 1:1 from desktop (utils/participantMetadata.ts +
/// utils/screenShareViewers.ts). Mirrors Android `calls/CallMeta.kt`. ONE JSON blob per participant, shared
/// by several writers (this client, the API moderation endpoint); every write is a read-modify-write
/// over the whole blob and leaves keys it does not own (`server_*`) alone.
struct CallMeta: Equatable {
    var deafened = false
    var serverMutedAudio = false
    var serverMutedVideo = false
    var serverMutedScreenShare = false
    var serverDeafened = false
    /// false = this participant cannot see strokes drawn on THEIR OWN share (desktop stamps it for phones).
    var canRenderAnnotations = true
    /// Identities whose screen share this participant clicked Watch on (`watching_shares`).
    var watching: [String] = []
    var avatarUrl: String?
    /// true while THIS phone's live share carries its sound MIXED into the microphone track (the helper-less fallback); viewers on phones
    /// then start watching that share on their own. Phones write it; desktop ignores the key.
    var shareAudioMixed = false

    var moderated: Bool { serverMutedAudio || serverMutedVideo || serverMutedScreenShare || serverDeafened }
    static let watchingKey = "watching_shares"
    static let shareAudioMixedKey = "share_audio_mixed"

    static func parse(_ raw: String?) -> CallMeta {
        guard let raw, let data = raw.data(using: .utf8),
              let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return CallMeta() }
        var m = CallMeta()
        m.deafened = (o["deafened"] as? Bool) == true
        m.serverMutedAudio = (o["server_muted_audio"] as? Bool) == true
        m.serverMutedVideo = (o["server_muted_video"] as? Bool) == true
        m.serverMutedScreenShare = (o["server_muted_screenshare"] as? Bool) == true
        m.serverDeafened = (o["server_deafened"] as? Bool) == true
        m.canRenderAnnotations = (o["can_render_annotations"] as? Bool) != false
        var seen = Set<String>()
        for v in (o[watchingKey] as? [Any]) ?? [] { if let s = v as? String, !s.isEmpty, seen.insert(s).inserted { m.watching.append(s) } }
        if let a = o["avatar_url"] as? String, !a.isEmpty { m.avatarUrl = a }
        m.shareAudioMixed = (o[shareAudioMixedKey] as? Bool) == true
        return m
    }

    /// The blob to publish for our own state, merged over `current`. nil = already right (stops the
    /// publish -> echo -> publish loop). `can_render_annotations:false` is the mobile stamp.
    static func merged(current: String?, deafened: Bool, watching: Set<String>, avatarUrl: String? = nil, shareAudioMixed: Bool = false) -> String? {
        var obj: [String: Any] = [:]
        if let current, let d = current.data(using: .utf8), let o = (try? JSONSerialization.jsonObject(with: d)) as? [String: Any] { obj = o }
        let before = canonical(obj)
        obj["deafened"] = deafened
        obj["can_render_annotations"] = true // lane annotation: phones render strokes on their own camera now
        let next = watching.filter { !$0.isEmpty }.sorted()
        if next.isEmpty { obj.removeValue(forKey: watchingKey) } else { obj[watchingKey] = next }
        if let avatarUrl, !avatarUrl.isEmpty { obj["avatar_url"] = avatarUrl }
        if shareAudioMixed { obj[shareAudioMixedKey] = true } else { obj.removeValue(forKey: shareAudioMixedKey) }
        let out = canonical(obj)
        return out == before ? nil : out
    }

    private static func canonical(_ o: [String: Any]) -> String {
        guard let d = try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys]) else { return "{}" }
        return String(data: d, encoding: .utf8) ?? "{}"
    }
}

/// Viewer join/leave cues for the SHARER — port of desktop `reduceViewerCues` (grace 2.5 s, one cue per kind per 700 ms).
struct ViewerCues {
    enum Cue { case start, stop }
    private var epoch = ""
    private var viewers: [String] = []
    private var stoppedAt: Double = 0, armedAt: Double = 0, lastStartAt: Double = 0, lastStopAt: Double = 0
    static let grace = 2500.0, restart = 10_000.0, coalesce = 700.0

    private static func isSidArrival(_ p: String, _ n: String) -> Bool {
        guard let pi = p.firstIndex(of: ":"), let ni = n.firstIndex(of: ":") else { return false }
        return p[..<pi] == "pending" && n[..<ni] != "pending" && p[pi...] == n[ni...]
    }

    mutating func reduce(epoch e: String, viewers vin: [String], nowMs now: Double) -> [Cue] {
        if e.isEmpty {
            if !(epoch.isEmpty && viewers.isEmpty) { epoch = ""; viewers = []; stoppedAt = now; armedAt = 0; lastStartAt = 0; lastStopAt = 0 }
            return []
        }
        let v = Array(Set(vin)).sorted()
        if epoch != e && Self.isSidArrival(epoch, e) { epoch = e }
        if epoch != e {
            let newShare = epoch.isEmpty && (stoppedAt == 0 || now - stoppedAt >= Self.restart)
            epoch = e; viewers = v; stoppedAt = 0; lastStartAt = 0; lastStopAt = 0
            armedAt = newShare ? now - Self.grace : now
            return []
        }
        let added = v.filter { !viewers.contains($0) }, removed = viewers.filter { !v.contains($0) }
        if added.isEmpty && removed.isEmpty { return [] }
        if now - armedAt < Self.grace { viewers = v; return [] }
        var cues: [Cue] = []
        if !added.isEmpty && now - lastStartAt >= Self.coalesce { cues.append(.start); lastStartAt = now }
        if !removed.isEmpty && now - lastStopAt >= Self.coalesce { cues.append(.stop); lastStopAt = now }
        viewers = v
        return cues
    }
}
