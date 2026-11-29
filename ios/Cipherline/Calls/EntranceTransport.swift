import Foundation
import LiveKit

// Twin of Android calls/EntranceTransport.kt + ReceivedSounds.kt + the custom branch of EntranceSounds.onJoin (desktop
// EntranceSoundTransport / entranceJoin). Core does sealing, the planner, the receiver and verification. iOS: written blind.
// The built-in entrance cues (synthesised on Android) are NOT ported to iOS; a join with a built-in choice plays nothing here.

@MainActor
final class ReceivedSounds {
    static let shared = ReceivedSounds()
    struct Sound { let id: String; let pcm: [Int16]; let rate: Int; let gain: Double }
    private var entries: [String: Sound] = [:]
    private var order: [String] = []
    private var waiters: [String: [CheckedContinuation<Sound?, Never>]] = [:]
    func get(_ id: String) -> Sound? { entries[id] }
    func put(_ s: Sound) {
        guard entries[s.id] == nil else { return }
        entries[s.id] = s; order.append(s.id)
        while order.count > 32 { entries[order.removeFirst()] = nil }
        waiters.removeValue(forKey: s.id)?.forEach { $0.resume(returning: s) }
    }
    func waitFor(_ id: String, ms: Int) async -> Sound? {
        if let s = entries[id] { return s }
        if ms <= 0 { return nil }
        return await withTaskGroup(of: Sound?.self) { g in
            g.addTask { @MainActor in await withCheckedContinuation { c in self.waiters[id, default: []].append(c) } }
            g.addTask { try? await Task.sleep(nanoseconds: UInt64(ms) * 1_000_000); return nil }
            let r = await g.next() ?? nil; g.cancelAll(); return r
        }
    }
}

@MainActor
final class EntranceTransport {
    private let room: CallRoom
    private let receiver = EntranceReceiverFfi()
    private let planner = EntrancePlannerFfi()
    private var known = Set<String>()
    private var sending = false
    private var kick: Task<Void, Never>?
    private init(_ r: CallRoom) { room = r }

    static func start(_ room: CallRoom) -> EntranceTransport { let t = EntranceTransport(room); t.run(); return t }

    private func key() -> Data? {
        guard let ck = room.callKeyData else { return nil }
        return entranceDeriveKey(callKeyB64: ck.base64EncodedString())
    }
    private func run() {
        Task { for await tiles in room.$tiles.values {
            let ids = Set(tiles.filter { !$0.isLocal }.map(\.id))
            for gone in known.subtracting(ids) { receiver.forget(sender: gone); planner.left(peer: gone) }
            let joined = !ids.subtracting(known).isEmpty; known = ids
            if joined { schedule(150) }
        } }
        Task { try? await Task.sleep(nanoseconds: 1_500_000_000); schedule(0) }
    }
    func schedule(_ ms: Int) { kick?.cancel(); kick = Task { try? await Task.sleep(nanoseconds: UInt64(ms) * 1_000_000); if !Task.isCancelled { await send() } } }

    private func send() async {
        guard !sending, let me = room.localIdentity else { return }
        guard let mine = try? await CallPersonalization.shared.readStrict(me, maxAge: 5), let id = entranceCustomId(value: mine.sound ?? ""),
              let own = Core.shared.engine.ownEntranceSound(), own.id == id else { return }
        let peers = room.tiles.filter { !$0.isLocal }.map(\.id); guard !peers.isEmpty else { return }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let plan = planner.plan(peers: peers, id: id, nowMs: now)
        if plan.action == "retry" { schedule(Int(plan.retryInMs)); return }
        guard plan.action == "send", let k = key(), let bytes = Core.shared.engine.ownEntranceSoundBytes() else { return }
        sending = true; defer { sending = false }
        guard let packets = try? entranceSeal(key: k, id: id, bytes: bytes, sender: me) else { return }
        for p in packets { guard await room.publishData(p, topic: entranceTopic(), to: plan.to) else { return } }
        planner.markSent(peers: plan.to, id: id, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
    }

    /// Feed every data packet the room delivers.
    func onData(sender: String, topic: String?, payload: Data) async {
        guard topic == entranceTopic() else { return }
        let r = receiver.onPacket(sender: sender, payload: payload, key: key(), nowMs: Int64(Date().timeIntervalSince1970 * 1000))
        guard r.status == "complete", let id = r.id, let bytes = r.bytes else { return }
        guard let exp = try? await CallPersonalization.shared.readStrict(sender), entranceCustomId(value: exp.sound ?? "") == id else { return }
        guard let pcm = EntranceAudio.decodeWebm(bytes) else { return }
        let gain = entranceListenerGain(pcmS16le: EntranceAudio.toData(pcm.samples), channels: 1, sampleRate: UInt32(pcm.rate))
        guard gain > 0 else { return }
        ReceivedSounds.shared.put(.init(id: id, pcm: pcm.samples, rate: pcm.rate, gain: gain))
        receiver.markHave(id: id)
    }
}

enum EntranceJoin {
    /// Desktop entranceJoin for the custom branch: switch / mute, current choice (read failure -> default), 1.5 s for a transfer to land.
    @MainActor static func onJoin(_ userId: String) async {
        let s = Core.shared.engine
        guard (s.setting(key: "call.play_entrance_sounds") ?? "true") == "true", s.setting(key: "call.entrance_muted.\(userId)") != "true" else { return }
        let joinedAt = Date()
        guard let e = try? await CallPersonalization.shared.readStrict(userId), let sound = e.sound, let cid = entranceCustomId(value: sound) else { return }
        let left = max(0, 1500 - Int(Date().timeIntervalSince(joinedAt) * 1000))
        guard let got = await ReceivedSounds.shared.waitFor(cid, ms: left), got.gain > 0 else { return }
        if CallSounds.dnd { return } // no call sound under Do Not Disturb
        guard let vol = CallSounds.resolveVolume(Float(0.6 * min(1, got.gain))) else { return }
        EntranceAudio.play(got.pcm, rate: got.rate, volume: vol)
    }
}
