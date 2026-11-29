import SwiftUI

// Gift Pro, receive side (desktop GiftCardEmbed). iOS twin of Android ui/GiftCard.kt. The `pro_gift` message
// carries the gift id only; the card's whole state is the server's buyer/recipient-only read, mapped to words by
// the core (`giftCardView`), so a forged card shows nothing the viewer may not see and an unknown state is the
// neutral "isn't available" card. Accept = POST /billing/gifts/:id/redeem; the server decides the result.
// No buying on the phone. Per-store behaviour lives in StorePolicy (`giftRedeem`).
// WRITTEN BLIND until compiled on the Mac; see docs/handoff/store-gifts.md for the status.

extension ClIcon {
    static let gift = ClIcon(paths: [
        .init(d: "M4 11.5L20 11.5L20 20L4 20Z", fill: false, stroke: true), .init(d: "M3 7.5L21 7.5L21 11.5L3 11.5Z", fill: false, stroke: true), .init(d: "M12 7.5L12 20", fill: false, stroke: true),
        .init(d: "M12 7.5C12 7.5 10.8 4 8.8 4.4C7 4.8 8 7.5 12 7.5Z", fill: false, stroke: true), .init(d: "M12 7.5C12 7.5 13.2 4 15.2 4.4C17 4.8 16 7.5 12 7.5Z", fill: false, stroke: true),
    ])
}

private func jobj(_ s: String?) -> [String: Any]? { s.flatMap { (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any] } }
private func jstr(_ o: [String: Any]?, _ k: String) -> String? { (o?[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
private func jbody(_ o: [String: Any]?) -> String? {
    guard let b = o?["body"], !(b is NSNull), let d = try? JSONSerialization.data(withJSONObject: b, options: [.fragmentsAllowed]) else { return nil }
    return String(data: d, encoding: .utf8)
}

/// What a gift route answered (`ClEngine.giftCall`): never an error — a failure is `http` 0 (offline) or the server's status.
struct GiftHttp { var http: Int64; var body: String?; var message: String? }
func giftCall(_ op: String, _ id: String?) async -> GiftHttp {
    #if DEBUG
    if let id, GiftFx.handles(id), DevHooks.env["CL_DEV_GIFT_FIXTURE"] == "1" { return await GiftFx.call(op, id) }
    #endif
    let o = jobj(await Core.shared.engine.giftCall(op: op, giftId: id))
    return GiftHttp(http: (o?["http"] as? NSNumber)?.int64Value ?? 0, body: jbody(o), message: jstr(o, "message"))
}

/// The unwrap's own clock: advanced by the TimelineView ticks, each step capped at 50 ms, so a stalled frame (the list
/// re-laying out under the card) can never swallow the first beats; the sequence just stretches. Haptics ride the same clock.
final class UnwrapClock {
    var t = 0.0; private var last: Date?
    func tick(_ d: Date) -> Double { if let l = last { t += min(d.timeIntervalSince(l) * 1000, 50) }; last = d; return t }
}

/// Cards that already played their one-shot wiggle this process (a re-scroll must not replay it).
@MainActor private var giftWiggled = Set<String>()

struct GiftCard: View {
    let giftId: String; let isMine: Bool; let senderName: String
    @State private var http: Int64 = -1
    @State private var body_: String?
    @State private var reload = 0
    var body: some View {
        GiftCardBody(giftId: giftId, http: http, giftBody: body_, isMine: isMine, senderName: senderName, onViewChanged: { h, b in http = h; body_ = b }, onRetry: { reload += 1 })
            .task(id: reload) {
                let r = await giftCall("get", giftId)
                // A refetch that fails keeps showing the last good state (desktop).
                if r.http == 200 || r.http == 404 || body_ == nil { http = r.http; body_ = r.body }
            }
            // Paid / accepted / refunded on any device: re-read.
            .onReceive(Core.shared.events) { e in
                if case let .live(name, data) = e, name == "gift:updated", jstr(jobj(data), "gift_id") == giftId { reload += 1 }
            }
    }
}

/// The card (desktop GiftCardEmbed + .gft-card): a night-sky stage with the box, then eyebrow / title / detail / Accept.
/// Accepting plays HERE, in the chat, in desktop's order: Accept -> POST /redeem -> only when the SERVER confirms, the ~1.3 s
/// unwrap (squash, bow + ribbon fall, lid pops off, crown rises on the glow, sparks) with a haptic at the lid pop and the crown
/// beat -> the words land (rise 60 ms apart, border warms to Lume) -> the plan is refreshed so the app-wide Pro welcome follows the
/// box. The animation is cosmetic and a pure function of time: the real state is set before it starts, so interrupting it lands
/// on the correct "Accepted" card and a failed redeem never plays it. `already` (accepted on another device), Reduce Motion and
/// low-end devices skip straight to the opened card.
struct GiftCardBody: View {
    let giftId: String; let http: Int64; let giftBody: String?; let isMine: Bool; let senderName: String
    let onViewChanged: (Int64, String?) -> Void; let onRetry: () -> Void
    @ClCelebrationReduced private var reduceMotion
    @State private var redeeming = false
    @State private var error: String?
    @State private var held: String?
    @State private var unwrapClock: UnwrapClock?
    @State private var wiggleStart: Date?
    @State private var reveal = 1.0
    private var still: Bool { reduceMotion || DeviceClass.lowEnd }
    var body: some View {
        let shown = held ?? giftBody
        let otherId = jstr(jobj(shown), "other_user_id")
        let otherName = otherId.flatMap { Core.shared.engine.userName(userId: $0) }
        let c = jobj(giftCardView(http: held != nil ? 200 : http, bodyJson: shown, isMine: isMine, senderName: senderName, otherName: otherName, policyJson: StorePolicy.json)) ?? [:]
        let kind = jstr(c, "kind") ?? "unavailable"; let muted = c["muted"] as? Bool ?? false
        let border: Color = kind == "unopened" ? giftHex(0xFFC94D, 0.38) : (kind == "opened" || kind == "sent_accepted") ? giftHex(0x25E0C8, 0.38) : Cl.Colors.border
        VStack(alignment: .leading, spacing: 0) {
            if kind == "loading" { ClText("Opening the gift card…", Cl.Roles.caption, tone: .tertiary).padding(14) } else {
                ZStack(alignment: .bottom) {
                    LinearGradient(colors: [kind == "unopened" ? giftHex(0x1B2350) : muted ? giftHex(0x161D36) : giftHex(0x18224A), giftHex(0x131A30)], startPoint: .top, endPoint: .bottom)
                    RadialGradient(colors: [kind == "unopened" ? giftHex(0xFFC94D, 0.14) : muted ? .clear : giftHex(0x25E0C8, 0.14), .clear], center: .bottom, startRadius: 0, endRadius: 200)
                    art(kind).padding(.bottom, 6)
                }.frame(height: 128).clipped()
                VStack(alignment: .leading, spacing: 0) {
                    ClText(jstr(c, "eyebrow") ?? "", Cl.Roles.sectionLabel, tone: kind == "unopened" ? .warm : (kind == "opened" || kind == "sent_accepted") ? .accent : .tertiary, uppercase: true)
                    ClText(jstr(c, "title") ?? "", muted ? Cl.Roles.rowTitle : Cl.Roles.rowTitleDisplay, tone: muted ? .secondary : .body).padding(.top, 3)
                    if let d = jstr(c, "detail") { ClText(d, Cl.Roles.caption, tone: .secondary).padding(.top, 2) }
                    if c["can_accept"] as? Bool == true {
                        ClButton(error != nil ? "Try again" : redeeming ? "Opening…" : "Accept gift", size: .sm, loading: redeeming, fullWidth: true, icon: .gift) { accept() }.padding(.top, 12)
                    }
                    if c["show_retry"] as? Bool == true { ClButton("Try again", variant: .ghost, size: .sm, icon: .refresh, action: onRetry).padding(.top, 10) }
                    if let error { ClText(error, Cl.Roles.caption, tone: .careful).padding(.top, 8) }
                }
                .padding(.horizontal, 15).padding(.top, 11).padding(.bottom, 14)
                .opacity(reveal).offset(y: (1 - reveal) * 6)
            }
        }
        .frame(maxWidth: 340, alignment: .leading)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16))
        .clipShape(RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(border))
        .animation(still ? nil : .easeInOut(duration: 0.5), value: kind)
        .accessibilityElement(children: .combine)
        .accessibilityLabel((isMine ? "Cipherline Pro gift you sent. " : "Cipherline Pro gift. ") + (jstr(c, "title") ?? "") + ". " + (jstr(c, "detail") ?? ""))
        .task(id: kind) {
            // One small wiggle when an unopened card first shows (desktop wiggles every 6 s; nothing here is left running).
            guard kind == "unopened", !still, unwrapClock == nil, giftWiggled.insert(giftId).inserted else { return }
            try? await Task.sleep(nanoseconds: 250_000_000)
            wiggleStart = Date()
            try? await Task.sleep(nanoseconds: UInt64(giftWiggleMs * 1_000_000))
            wiggleStart = nil
        }
    }
    @ViewBuilder private func art(_ kind: String) -> some View {
        if let ck = unwrapClock { TimelineView(.animation) { tl in GiftArt(mode: .unwrap(ms: ck.tick(tl.date))) } }
        else if let s = wiggleStart, kind == "unopened" { TimelineView(.animation) { tl in GiftArt(mode: .wiggle(ms: tl.date.timeIntervalSince(s) * 1000)) } }
        else {
            GiftArt(mode: kind == "opened" || kind == "sent_accepted" ? .open : (kind == "unopened" || kind == "sent_waiting") ? .wrapped : .muted)
        }
    }
    private func accept() {
        if redeeming { return }
        redeeming = true; error = nil
        let before = giftBody; let still = self.still
        Task { @MainActor in
            defer { held = nil; unwrapClock = nil; redeeming = false }
            let r = await giftCall("redeem", giftId)
            if r.http == 200, let b = r.body, let parsed = jobj(giftRedeemResult(bodyJson: b)), let gift = parsed["gift"],
               let d = try? JSONSerialization.data(withJSONObject: gift), let gs = String(data: d, encoding: .utf8) {
                let already = parsed["already"] as? Bool ?? false
                if already || still {
                    onViewChanged(200, gs)
                    if !already { UINotificationFeedbackGenerator().notificationOccurred(.success) }
                } else {
                    // The server has confirmed: the real state goes in FIRST; the unwrap only dresses the change.
                    held = before; onViewChanged(200, gs); redeeming = false
                    let ck = UnwrapClock(); unwrapClock = ck
                    let light = UIImpactFeedbackGenerator(style: .light), done = UINotificationFeedbackGenerator()
                    var lid = false, crown = false
                    while ck.t < giftUnwrapMs {
                        try? await Task.sleep(nanoseconds: 16_000_000)
                        if !lid && ck.t >= 150 { lid = true; light.impactOccurred() }
                        if !crown && ck.t >= 460 { crown = true; done.notificationOccurred(.success) }
                    }
                    unwrapClock = nil; held = nil
                    reveal = 0; withAnimation(.timingCurve(0.3, 1.3, 0.5, 1, duration: 0.48)) { reveal = 1 }
                }
            } else if r.http == 404 { onViewChanged(404, nil) }
            else { error = r.message ?? "Couldn’t accept the gift. Please try again."; onRetry() }
            // Leaving mid-animation still lands on the accepted card and still unlocks Pro.
            await Billing.shared.refresh()
        }
    }
}

#if DEBUG
/// DEBUG only (`dev.gift_fixture=1`): canned server answers. Ids `00000000-0000-4000-8000-00000000000N`: 1 accept works, 2 first accept fails,
/// 3 already accepted elsewhere, 4 sender waiting, 5 accepted.
enum GiftFx {
    private static var states: [String: String] = [:]
    private static var tries: [String: Int] = [:]
    static func handles(_ id: String) -> Bool { id.hasPrefix("00000000-0000-4000-8000-00000000000") }
    private static func gift(_ id: String, _ status: String, _ role: String) -> String { "{\"gift_id\":\"\(id)\",\"months\":12,\"status\":\"\(status)\",\"role\":\"\(role)\",\"other_user_id\":null,\"grant_end\":\"2027-12-17T00:00:00Z\",\"redemption_kind\":\"time\"}" }
    @MainActor static func call(_ op: String, _ id: String) async -> GiftHttp {
        let last = id.last
        switch op {
        case "get": return GiftHttp(http: 200, body: last == "4" ? gift(id, "paid", "sender") : last == "5" ? gift(id, "redeemed", "recipient") : gift(id, states[id] ?? "paid", "recipient"), message: nil)
        case "redeem":
            try? await Task.sleep(nanoseconds: 700_000_000)
            tries[id, default: 0] += 1
            if last == "2" && tries[id] == 1 { return GiftHttp(http: 503, body: nil, message: "Couldn’t reach the server. Please try again.") }
            states[id] = "redeemed"
            return GiftHttp(http: 200, body: "{\"gift\":\(gift(id, "redeemed", "recipient")),\"outcome\":\"time\",\"already\":\(last == "3")}", message: nil)
        default: return GiftHttp(http: 404, body: nil, message: nil)
        }
    }
}
#endif

/// Settings > Subscription: gifts received and sent (desktop GiftsSection, minus buying). READ-ONLY status: accepting happens on the
/// card in the chat, so tapping an unopened gift goes to that message. Hidden when there are none.
struct GiftsCard: View {
    @State private var view: [String: Any]?
    @State private var reload = 0
    var body: some View {
        let received = view?["received"] as? [[String: Any]] ?? []; let sent = view?["sent"] as? [[String: Any]] ?? []
        let until = jstr(view, "pro_until_line")
        Group {
            if !(received.isEmpty && sent.isEmpty && until == nil) {
                SdCard(title: "Gifts", footer: until) {
                    ForEach(Array((received + sent).enumerated()), id: \.offset) { i, g in
                        let name = jstr(g, "other_user_id").flatMap { Core.shared.engine.userName(userId: $0) }
                        let tone: SdTone = { switch jstr(g, "tone") { case "lume": .lume; case "warm": .warm; default: .dim } }()
                        let unopenedForMe = jstr(g, "role") == "recipient" && jstr(g, "chip") == "Not opened yet"
                        SdRow(title: giftRowTitle(role: jstr(g, "role") ?? "", name: name), note: unopenedForMe ? "Open it in the chat" : jstr(g, "detail"), noteTone: .dim, icon: .gift, first: i == 0,
                              badge: AnyView(SdChip(text: jstr(g, "chip") ?? "", tone: tone))) { EmptyView() }
                            .contentShape(Rectangle())
                            .onTapGesture {
                                guard unopenedForMe, let gid = jstr(g, "gift_id"), let loc = jobj(Core.shared.engine.giftMessageLocator(giftId: gid)), let conv = jstr(loc, "conversation_id") else { return }
                                if let m = jstr(loc, "message_id") { Push.shared.jumpRequest = (conv, m) }; Push.shared.openRequest = conv
                            }
                    }
                }
            }
        }
        .task(id: reload) {
            let r = await giftCall("list", nil)
            if r.http == 200, let b = r.body { view = jobj(giftListView(bodyJson: b, policyJson: StorePolicy.json)) }
        }
        .onReceive(Core.shared.events) { e in if case let .live(name, _) = e, name == "gift:updated" { reload += 1 } }
    }
}
