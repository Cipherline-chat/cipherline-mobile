import Foundation
import LiveKit

/// What the phone publishes for its own screen (ios-share-q). See `CallRoom.room` for why.
enum ShareSend {
    /// Ceiling for the share's top layer: 4 Mbit/s, 30 fps. Desktop spends ~3.5 Mbit/s (VP9) on a 1080p30 share and VP8 needs
    /// ~1.4x that; the phone's frames are up to 2.7 MP. It is a CEILING: a mostly still screen costs a fraction of it.
    static let encoding = VideoEncoding(maxBitrate: 4_000_000, maxFps: 30)
}

/// The call's WebRTC numbers for the problem report (ios-share-q). Until now iOS had no sampler at all: `webrtc.samples` was
/// empty on every iOS report. Every 5 s it feeds the core one `BetaCallSample` (round trip, loss, jitter, codecs, quality-limit
/// reason, ICE route) and every 15 s per video track the rows below into the call event log (`payload.call_events`, the shape
/// the API already accepts; Android's `RxVideoDiag` uses the same names for the receive side):
///   tx_video      k=cam|share rid codec impl hw w h fps kbps lim tgt     (one per published layer: simulcast layer rid q/h/f)
///   tx_video_ctr  k rid enc sent key pli nack qres cpu_s bw_s            (cumulative counters)
///   tx_src        k w h fps avail                                        (what the capturer hands the encoder: for a share that
///                                                                         is what the broadcast extension delivers)
///   rx_video      k p codec prof impl hw w h fps kbps jb_ms
///   rx_video_ctr  k p rcv dec drp key pli nack frz lost
///   rx_layer      k=share p req_w req_h req_q fit                        (what this phone asked the SFU for)
///   rx_stall / rx_recovered   k p state dec rcv                          (a received track whose decoded frame count stopped)
/// Numbers and fixed words only: people are `p1`, `p2`, ... for this call, never an identity, name or id.
@MainActor
final class CallStatsSampler {
    static let shared = CallStatsSampler()
    static let sampleEverySeconds: UInt64 = 5
    static let rowEveryMs: Int64 = 15_000

    private var task: Task<Void, Never>?
    private weak var callRoom: CallRoom?
    private var people: [String: String] = [:]
    private var statsOn = Set<String>()
    private var prevBytes: [String: UInt64] = [:]
    private var prevLost: [String: Int64] = [:]
    private var prevRecv: [String: UInt64] = [:]
    private var judges: [String: RxStallJudge] = [:]
    private var stalled = Set<String>()
    private var lastRowAt: [String: Int64] = [:]
    private var lastTickAt: Date?

    func start(_ room: CallRoom) {
        stop()
        callRoom = room
        task = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: Self.sampleEverySeconds * 1_000_000_000)
                guard let self, !Task.isCancelled, let r = self.callRoom else { return }
                if r.phase == .connected { await self.tick(r) }
            }
        }
    }

    func stop() {
        task?.cancel(); task = nil
        let tracks = tracksOn
        callRoom = nil
        for t in tracks { Task { await t.set(reportStatistics: false) } }
        tracksOn = []
        people = [:]; statsOn = []; prevBytes = [:]; prevLost = [:]; prevRecv = [:]; judges = [:]; stalled = []; lastRowAt = [:]; lastTickAt = nil
    }

    private var tracksOn: [Track] = []

    private func person(_ identity: String) -> String {
        if let p = people[identity] { return p }
        let p = "p\(people.count + 1)"; people[identity] = p; return p
    }

    private struct Item { let track: Track; let sid: String; let k: String; let p: String?; let video: Bool }

    private func collect(_ r: CallRoom) -> [Item] {
        var out: [Item] = []
        let room = r.room
        for pub in room.localParticipant.trackPublications.values {
            guard let t = pub.track else { continue }
            let sid = pub.sid.stringValue
            switch pub.source {
            case .camera: out.append(Item(track: t, sid: sid, k: "cam", p: nil, video: true))
            case .screenShareVideo: out.append(Item(track: t, sid: sid, k: "share", p: nil, video: true))
            default: break
            }
        }
        var audio = 0
        for rp in room.remoteParticipants.values {
            guard let id = rp.identity?.stringValue, !ShareAudioHelper.isHelper(id) else { continue } // share-audio: not a person
            let p = person(id)
            for pub in rp.trackPublications.values {
                guard let t = pub.track else { continue }
                let sid = pub.sid.stringValue
                switch pub.source {
                case .camera: out.append(Item(track: t, sid: sid, k: "cam", p: p, video: true))
                case .screenShareVideo: out.append(Item(track: t, sid: sid, k: "share", p: p, video: true))
                case .microphone: if audio < 2 { audio += 1; out.append(Item(track: t, sid: sid, k: "mic", p: p, video: false)) }
                default: break
                }
            }
        }
        return out
    }

    private func tick(_ r: CallRoom) async {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let now = Date()
        let dt = lastTickAt.map { now.timeIntervalSince($0) } ?? Double(Self.sampleEverySeconds)
        lastTickAt = now
        let items = collect(r)
        for it in items where !statsOn.contains(it.sid) {
            statsOn.insert(it.sid); tracksOn.append(it.track)
            await it.track.set(reportStatistics: true)
        }

        var rtt: Double?; var jitter: Double?; var recvFps: Double?
        var audioCodec: String?; var sentCodec: String?; var recvCodec: String?
        var limitation: String?; var route: (String, Bool)?
        var camSent: (fps: Double?, enc: UInt?, w: UInt?, h: UInt?, bytes: UInt64?)?
        var lostD: Int64 = 0, recvD: UInt64 = 0
        var sharing = false

        for it in items {
            guard let st = it.track.statistics else { continue }
            func codec(_ id: String?) -> String? { CallStatsMath.codecName(st.codec.first { $0.id == id }?.mimeType) }
            if rtt == nil, let pair = st.iceCandidatePair.first(where: { $0.nominated == true && $0.currentRoundTripTime != nil }) ?? st.iceCandidatePair.first(where: { $0.currentRoundTripTime != nil }) {
                rtt = (pair.currentRoundTripTime ?? 0) * 1000
            }
            if route == nil, let l = st.localIceCandidate, let proto = CallStatsMath.token(l.protocol, max: 8) {
                route = (proto, l.candidateType?.rawValue == "relay")
            }
            if it.p == nil {
                // ---- outbound (this phone) ----
                if it.k == "share" { sharing = true }
                let layers = st.outboundRtpStream.filter { ($0.frameWidth ?? 0) > 0 || ($0.framesEncoded ?? 0) > 0 }
                for o in layers {
                    let key = "\(it.sid)|\(o.ssrc ?? 0)"
                    let kbps = CallStatsMath.kbps(prevBytes: prevBytes[key], bytes: o.bytesSent, dtSeconds: dt)
                    if let b = o.bytesSent { prevBytes[key] = b }
                    let c = codec(o.codecId)
                    if it.k == "share" || sentCodec == nil { sentCodec = c ?? sentCodec }
                    if let l = o.qualityLimitationReason?.rawValue, it.k == "share" || limitation == nil { limitation = l }
                    if it.k == "cam", camSent == nil || (o.frameWidth ?? 0) > (camSent?.w ?? 0) { camSent = (o.framesPerSecond, o.framesEncoded, o.frameWidth, o.frameHeight, nil) }
                    if due("tx|\(key)", nowMs) {
                        let rid = o.rid ?? "0"
                        betaCallEvent(kind: "tx_video", detailJson: CallStatsMath.detailJson([
                            ("k", it.k), ("rid", rid), ("codec", c ?? "unknown"), ("impl", o.encoderImplementation ?? ""), ("hw", o.powerEfficientEncoder ?? false),
                            ("w", o.frameWidth ?? 0), ("h", o.frameHeight ?? 0), ("fps", o.framesPerSecond ?? 0), ("kbps", kbps ?? 0),
                            ("lim", o.qualityLimitationReason?.rawValue ?? "none"), ("tgt", Int((o.targetBitrate ?? 0) / 1000))]), nowMs: nowMs)
                        betaCallEvent(kind: "tx_video_ctr", detailJson: CallStatsMath.detailJson([
                            ("k", it.k), ("rid", rid), ("enc", o.framesEncoded ?? 0), ("sent", o.framesSent ?? 0), ("key", o.keyFramesEncoded ?? 0),
                            ("pli", o.pliCount ?? 0), ("nack", o.nackCount ?? 0), ("qres", o.qualityLimitationResolutionChanges ?? 0),
                            ("cpu_s", o.qualityLimitationDurations?.cpu ?? 0), ("bw_s", o.qualityLimitationDurations?.bandwidth ?? 0)]), nowMs: nowMs)
                    }
                }
                // ios-call-2 #9: the broadcast extension's own counters (frames in / forwarded / dropped by pacing / failed, the size it
                // forwards, its peak memory in MB against the 50 MB limit), handed over through the app group. Numbers only.
                if it.k == "share", due("ext|\(it.sid)", nowMs), let d = UserDefaults(suiteName: SharePreset.appGroup)?.data(forKey: SharePreset.statsKey),
                   let x = try? JSONDecoder().decode(ShareExtStats.self, from: d), nowMs - x.atMs < 30_000 {
                    betaCallEvent(kind: "tx_ext", detailJson: CallStatsMath.detailJson([
                        ("preset", x.preset), ("in", x.framesIn), ("sent", x.framesSent), ("drop_pace", x.droppedPace), ("drop_err", x.droppedError),
                        ("w", x.w), ("h", x.h), ("peak_mb", x.peakMB)]), nowMs: nowMs)
                }
                if due("src|\(it.sid)", nowMs), let src = st.videoSource.first {
                    let avail = st.iceCandidatePair.compactMap(\.availableOutgoingBitrate).first.map { Int($0 / 1000) } ?? 0
                    betaCallEvent(kind: "tx_src", detailJson: CallStatsMath.detailJson([("k", it.k), ("w", src.width ?? 0), ("h", src.height ?? 0), ("fps", src.framesPerSecond ?? 0), ("avail", avail)]), nowMs: nowMs)
                }
            } else if let p = it.p {
                // ---- inbound (someone else's track) ----
                for i in st.inboundRtpStream {
                    let key = "\(it.sid)|\(i.ssrc ?? 0)"
                    if let l = i.packetsLost, let rc = i.packetsReceived {
                        if let pl = prevLost[key], let pr = prevRecv[key], l >= pl, rc >= pr { lostD += l - pl; recvD += rc - pr }
                        prevLost[key] = l; prevRecv[key] = rc
                    }
                    if !it.video {
                        if let j = i.jitter { jitter = max(jitter ?? 0, j * 1000) }
                        audioCodec = audioCodec ?? codec(i.codecId)
                        continue
                    }
                    let c = codec(i.codecId)
                    if it.k == "share" || recvFps == nil { recvFps = i.framesPerSecond ?? recvFps; recvCodec = c ?? recvCodec }
                    let kbps = CallStatsMath.kbps(prevBytes: prevBytes[key], bytes: i.bytesReceived, dtSeconds: dt)
                    if let b = i.bytesReceived { prevBytes[key] = b }
                    var j = judges[key] ?? RxStallJudge()
                    let before = j.state
                    let state = j.update(decoded: i.framesDecoded, bytes: i.bytesReceived, freezes: i.freezeCount, isShare: it.k == "share")
                    judges[key] = j
                    if state != .ok, !stalled.contains(key) {
                        stalled.insert(key)
                        betaCallEvent(kind: "rx_stall", detailJson: CallStatsMath.detailJson([("k", it.k), ("p", p), ("state", state.rawValue), ("dec", i.framesDecoded ?? 0), ("rcv", i.framesReceived ?? 0), ("kbps", kbps ?? 0), ("drp", i.framesDropped ?? 0)]), nowMs: nowMs)
                    } else if state == .ok, before != .ok || stalled.contains(key), stalled.remove(key) != nil {
                        betaCallEvent(kind: "rx_recovered", detailJson: CallStatsMath.detailJson([("k", it.k), ("p", p), ("dec", i.framesDecoded ?? 0)]), nowMs: nowMs)
                    }
                    if due("rx|\(key)", nowMs) {
                        let fmtp = st.codec.first { $0.id == i.codecId }?.sdpFmtpLine
                        betaCallEvent(kind: "rx_video", detailJson: CallStatsMath.detailJson([
                            ("k", it.k), ("p", p), ("codec", c ?? "unknown"), ("prof", CallStatsMath.profileLevel(fmtp: fmtp) ?? ""), ("impl", i.decoderImplementation ?? ""),
                            ("hw", i.powerEfficientDecoder ?? false), ("w", i.frameWidth ?? 0), ("h", i.frameHeight ?? 0), ("fps", i.framesPerSecond ?? 0), ("kbps", kbps ?? 0),
                            ("jb_ms", Int(((i.jitterBufferDelay ?? 0) / Double(max(1, i.jitterBufferEmittedCount ?? 1))) * 1000))]), nowMs: nowMs)
                        betaCallEvent(kind: "rx_video_ctr", detailJson: CallStatsMath.detailJson([
                            ("k", it.k), ("p", p), ("rcv", i.framesReceived ?? 0), ("dec", i.framesDecoded ?? 0), ("drp", i.framesDropped ?? 0), ("key", i.keyFramesDecoded ?? 0),
                            ("pli", i.pliCount ?? 0), ("nack", i.nackCount ?? 0), ("frz", i.freezeCount ?? 0), ("lost", i.packetsLost ?? 0)]), nowMs: nowMs)
                        if it.k == "share", let sig = r.shareLayerSigs[it.sid] {
                            let parts = sig.split(separator: "|").map(String.init)
                            let dims = (parts.first ?? "0x0").split(separator: "x").compactMap { Int($0) }
                            betaCallEvent(kind: "rx_layer", detailJson: CallStatsMath.detailJson([("k", "share"), ("p", p), ("req_w", dims.first ?? 0), ("req_h", dims.last ?? 0), ("req_q", parts.last ?? ""), ("fit", (dims.first ?? 0) > 0)]), nowMs: nowMs)
                        }
                    }
                }
            }
        }

        let loss = (lostD + Int64(recvD)) > 0 ? CallStatsMath.lossPct(prevLost: 0, lost: lostD, prevRecv: 0, recv: recvD) : nil
        betaCallSample(s: BetaCallSampleFfi(
            rttMs: rtt, lossPct: loss, jitterMs: jitter, fps: recvFps, audioCodec: audioCodec, videoCodecSent: sentCodec, videoCodecRecv: recvCodec,
            sentVideo: camSent != nil, screenShare: sharing, limitation: limitation, routeProtocol: route?.0, routeRelay: route?.1 ?? false,
            sentFps: camSent?.fps, sentFramesEncoded: camSent?.enc.map { UInt64($0) }, sentWidth: camSent?.w.map { UInt32($0) }, sentHeight: camSent?.h.map { UInt32($0) },
            sentBytesDelta: nil, capturer: nil), nowMs: nowMs)
    }

    private func due(_ key: String, _ nowMs: Int64) -> Bool {
        if let last = lastRowAt[key], nowMs - last < Self.rowEveryMs { return false }
        lastRowAt[key] = nowMs
        return true
    }
}
