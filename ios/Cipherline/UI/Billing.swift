import SwiftUI

// Subscription DISPLAY — every billing action opens the web (owner decision). iOS twin of Android
// ui/Billing.kt; the words and rules come from the core (billing_display.rs). WRITTEN BLIND.

@MainActor
final class Billing: ObservableObject {
    static let shared = Billing()
    @Published var statusJson: String?
    @Published var loadFailed = false
    /// Which paid-only action was attempted (video | screenshare | video_call | upload).
    @Published var upgradeReason: String?
    func refresh() async {
        #if DEBUG
        // DEBUG builds only (env `CL_DEV_BILLING_STATUS=<json>`, i.e. `SIMCTL_CHILD_CL_DEV_BILLING_STATUS`): render the real plan screens from a canned status (the dev API cannot hold a gift).
        if let fake = DevHooks.env["CL_DEV_BILLING_STATUS"], fake.hasPrefix("{") { statusJson = fake; loadFailed = false; return }
        #endif
        do { statusJson = try await Core.shared.engine.apiJson(method: "GET", path: "/billing/status", bodyJson: nil); loadFailed = false }
        catch { loadFailed = statusJson == nil }
    }
    func promptUpgrade(_ reason: String) { upgradeReason = reason }
    func openWeb() { openURL("https://cipherline.chat/account") }
}

private func obj(_ s: String?) -> [String: Any]? { s.flatMap { (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any] } }
private func str(_ o: [String: Any]?, _ k: String) -> String? { (o?[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }

/// Hosted once at the app root: trial-ending prompt, upgrade sheet, level-up celebration.
struct GateOverlays: ViewModifier {
    @ObservedObject var billing = Billing.shared
    @ObservedObject var calls = CallManager.shared
    @ObservedObject var firstRun = FirstRunGate.shared
    @State private var prompt: [String: Any]?
    func body(content: Content) -> some View {
        content
            // ios-verify-fixes #6: not over the first-run surfaces (storage card, offers, notification question); re-checked when they end.
            .task(id: "\(billing.statusJson ?? "")|\(firstRun.mayShowDeviceReview)") {
                guard prompt == nil, firstRun.mayShowDeviceReview, let st = billing.statusJson, let uid = Core.shared.me else { return }
                let today = String(ISO8601DateFormatter().string(from: Date()).prefix(10))
                let tomorrow = String(ISO8601DateFormatter().string(from: Date().addingTimeInterval(86400)).prefix(10))
                let record = Core.shared.engine.setting(key: "trial_prompt_shown_\(uid)")
                guard let stage = billingTrialPromptStage(statusJson: st, recordJson: record, today: today, blocked: { if case .idle = calls.state { return false }; return true }(), policyJson: StorePolicy.json) else { return }
                prompt = obj(billingTrialPromptCopy(statusJson: st, today: today, tomorrow: tomorrow))
                try? Core.shared.engine.setSetting(key: "trial_prompt_shown_\(uid)", value: billingTrialPromptRecord(recordJson: record, stage: stage, today: today))
            }
            .sheet(isPresented: Binding(get: { prompt != nil }, set: { if !$0 { prompt = nil } })) { ClPopupHost {
                if let p = prompt { TrialPromptSheet(c: p) { prompt = nil }.presentationDetents([.large]) }
            } }
            .sheet(isPresented: Binding(get: { billing.upgradeReason != nil }, set: { if !$0 { billing.upgradeReason = nil } })) { ClPopupHost {
                if let r = billing.upgradeReason, let c = obj(billingUpgradePrompt(reason: r, statusJson: billing.statusJson, policyJson: StorePolicy.json)) { UpgradeSheet(c: c) { billing.upgradeReason = nil }.presentationDetents([.medium, .large]) }
            } }
    }
}

private struct TrialPromptSheet: View {
    let c: [String: Any]; let onDone: () -> Void
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ClText(str(c, "eyebrow") ?? "", Cl.Roles.sectionHeader, tone: .accent, uppercase: true)
                ClText(str(c, "title") ?? "", Cl.Roles.modalTitle)
                if let h = str(c, "headline") { ClText(h, Cl.Roles.display, tone: .warm) }
                if let q = str(c, "qualifier") { ClText(q, Cl.Roles.bodySm, tone: .secondary) }
                HStack(alignment: .lastTextBaseline, spacing: 6) {
                    ClText(str(c, "price_amount") ?? "", Cl.Roles.display)
                    ClText(str(c, "price_suffix") ?? "", Cl.Roles.bodySm, tone: .secondary)
                    if let w = str(c, "was_price") { Text(w).strikethrough().font(.custom("Nunito-Regular", size: 14)).foregroundColor(Cl.Colors.faint) }
                }
                ClText(str(c, "price_note") ?? "", Cl.Roles.caption, tone: .tertiary)
                if let r = str(c, "rise_note") { ClText(r, Cl.Roles.caption, tone: .secondary) }
                if let y = str(c, "yearly_note") { ClText(y, Cl.Roles.caption, tone: .secondary) }
                ForEach(c["perks"] as? [String] ?? [], id: \.self) { p in
                    HStack(spacing: 8) { ClIconView(icon: .check, size: 15, color: Cl.Colors.lume); ClText(p, Cl.Roles.bodySm) }
                }
                ClButton("\(str(c, "primary_label") ?? "Upgrade") on cipherline.chat", size: .lg, fullWidth: true, icon: .external) { Billing.shared.openWeb(); onDone() }
                ClButton(str(c, "secondary_label") ?? "Maybe later", variant: .ghost, fullWidth: true, action: onDone)
                ClText(str(c, "footnote") ?? "", Cl.Roles.timestamp, tone: .tertiary)
            }.padding(20)
        }.background(Cl.Colors.deep.ignoresSafeArea())
    }
}

private struct UpgradeSheet: View {
    let c: [String: Any]; let onDone: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClIconView(icon: str(c, "reason") == "upload" ? .upload : str(c, "reason") == "screenshare" ? .screenShare : .video, size: 30, color: Cl.Colors.lume)
            ClText(str(c, "title") ?? "", Cl.Roles.modalTitle)
            ClText(str(c, "subtitle") ?? "", Cl.Roles.body, tone: .secondary)
            ForEach(c["perks"] as? [String] ?? [], id: \.self) { p in HStack(alignment: .top, spacing: 8) { ClIconView(icon: .check, size: 15, color: Cl.Colors.lume); ClText(p, Cl.Roles.bodySm) } }
            // Status-only (StorePolicy): no price, no purchase button -- a plain acknowledgement.
            if let price = str(c, "price") { ClText(price, Cl.Roles.rowTitle, tone: .accent) }
            if let note = str(c, "plan_note") { ClText(note, Cl.Roles.caption, tone: .tertiary) }
            if let cta = str(c, "cta") {
                ClButton(cta, size: .lg, fullWidth: true, icon: .external) { Billing.shared.openWeb(); onDone() }
                ClButton("Not now", variant: .ghost, fullWidth: true, action: onDone)
            } else {
                ClButton("OK", size: .lg, fullWidth: true, action: onDone)
            }
            ClText(str(c, "always_free") ?? "", Cl.Roles.timestamp, tone: .tertiary)
        }.padding(20).frame(maxHeight: .infinity, alignment: .top).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

// ── Settings → Subscription ──────────────────────────────────────────────────────────────────────

struct BillingPaneBlock: View {
    @ObservedObject private var billing = Billing.shared
    @State private var busy = false
    @State private var referral: [String: Any]?
    @State private var referralFailed = false
    @State private var copied: String?
    private func tone(_ t: String?) -> SdTone { switch t { case "flash": .flash; case "warm": .warm; case "dim": .dim; default: .lume } }
    var body: some View {
        Group {
            if let raw = billing.statusJson, let p = obj(billingPlanView(statusJson: raw, policyJson: StorePolicy.json)) {
                if let c = p["past_due_card"] as? [String: Any] {
                    SdCard(danger: true) {
                        SdRow(title: str(c, "title") ?? "", note: str(c, "subtitle"), noteTone: .flash, icon: .warning, tone: .flash, first: true) { EmptyView() }
                        ClText(str(c, "body") ?? "", Cl.Roles.caption, tone: .secondary).padding(.bottom, 12)
                        if p["actions"] as? Bool ?? true { ClButton("Update payment on cipherline.chat", size: .sm, icon: .external) { Billing.shared.openWeb() } }
                    }
                }
                SdCard(title: "Your plan") {
                    let isPro = p["is_pro"] as? Bool == true
                    SdRow(title: str(p, "name") ?? "", note: str(p, "detail"), noteTone: .dim, icon: p["past_due"] as? Bool == true || p["expired"] as? Bool == true ? .warning : p["gift"] as? Bool == true ? .gift : p["trial_live"] as? Bool == true ? .clock : isPro ? .success : .pro,
                          tone: tone(str(p, "tone")), first: true, stacked: true,
                          badge: str(p, "chip").map { AnyView(SdChip(text: $0, tone: .flash)) } ?? (isPro && p["comp"] as? Bool != true && p["gift"] as? Bool != true ? AnyView(SdChip(text: "Pro", tone: .lume)) : nil)) { EmptyView() }
                    if let f = p["founder"] as? [String: Any] { founder(f) }
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array((p["perks"] as? [[String: Any]] ?? []).enumerated()), id: \.offset) { _, pk in
                            HStack(alignment: .top, spacing: 8) { ClIconView(icon: .check, size: 14, color: Cl.Colors.lume); ClText("\(str(pk, "perk") ?? "") (\(str(pk, "free") ?? ""))", Cl.Roles.caption, tone: .secondary) }
                        }
                        HStack(alignment: .top, spacing: 8) { ClIconView(icon: .check, size: 14, color: Cl.Colors.lume); ClText(str(p, "always") ?? "", Cl.Roles.caption, tone: .secondary) }
                    }.padding(.top, 12)
                    HStack(spacing: 10) {
                        if let cta = str(p, "cta") { ClButton(cta, size: .sm, icon: .external) { Billing.shared.openWeb() } }
                        ClButton(busy ? "Refreshing…" : "Refresh", variant: .ghost, size: .sm, enabled: !busy, icon: .refresh) { busy = true; Task { await Billing.shared.refresh(); busy = false } }
                    }.padding(.top, 14)
                }
            } else {
                SdCard(title: "Your plan") { ClText(billing.loadFailed ? "Couldn't load your plan." : "Loading…", Cl.Roles.caption, tone: billing.loadFailed ? .careful : .tertiary) }
            }
            GiftsCard()
            referralCard
            // Status-only (StorePolicy): no "managed on <website>" line next to payments.
            if StorePolicy.purchaseLinks { SdCard(title: "Payment method", footer: "Managed on cipherline.chat.") { EmptyView() } }
        }
        .task { await Billing.shared.refresh() }
        .task { do { referral = obj(billingReferralView(referralJson: try await Core.shared.engine.apiJson(method: "GET", path: "/billing/referral", bodyJson: nil))) } catch { referralFailed = true } }
    }
    private func founder(_ f: [String: Any]) -> some View {
        let kind = str(f, "kind"); let accent = kind == "member" || kind == "offer"
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: kind == "member" ? .lock : kind == "offer" ? .star : .hash, size: 18, color: accent ? Cl.Colors.lume : Cl.Colors.faint)
                VStack(alignment: .leading) { ClText(str(f, "title") ?? "", Cl.Roles.rowTitleDisplay); if let s = str(f, "subtitle") { ClText(s, Cl.Roles.fieldLabel, tone: accent ? .accent : .tertiary) } }
            }
            ForEach(f["details"] as? [String] ?? [], id: \.self) { ClText("• \($0)", Cl.Roles.caption, tone: .secondary) }
            if let b = str(f, "badge") { ClText(b, Cl.Roles.fieldLabel).padding(.top, 4) }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(accent ? Cl.Colors.lume.opacity(0.3) : Cl.Colors.border)).padding(.top, 12)
    }
    private var referralCard: some View {
        SdCard(title: "Refer a friend", info: str(referral, "subtitle") ?? "You both get +7 trial days when they sign up with your code. Up to 5 friends.") {
            if let r = referral {
                let code = str(r, "code")
                SdRow(title: code ?? "—", value: str(r, "link"), icon: .link, first: true, stacked: true) {
                    HStack(spacing: 8) {
                        ClButton(copied == "code" ? "Copied!" : "Copy code", variant: .ghost, size: .sm, enabled: code != nil) { UIPasteboard.general.string = code; copied = "code" }
                        ClButton(copied == "link" ? "Copied!" : "Copy link", variant: .ghost, size: .sm, enabled: code != nil) { UIPasteboard.general.string = str(r, "link"); copied = "link" }
                        if let t = str(r, "share_text") { ShareLink(item: t) { ClText("Share", Cl.Roles.labelSm, tone: .accent) } }
                    }
                }
                ClText(str(r, "privacy") ?? "", Cl.Roles.timestamp, tone: .tertiary).padding(.top, 4)
                HStack { ClText(str(r, "progress") ?? "", Cl.Roles.caption, tone: .secondary); Spacer()
                    if let d = r["days_earned"] as? Int, d > 0 { ClText("+\(d) free trial days earned", Cl.Roles.caption, tone: .ok) } }.padding(.top, 10)
                GeometryReader { g in ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.sink)
                    RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(1, max(0, r["fraction"] as? Double ?? 0))))
                } }.frame(height: 5).padding(.top, 6)
            } else { ClText(referralFailed ? "Could not load your referral status." : "Loading…", Cl.Roles.caption, tone: referralFailed ? .careful : .tertiary) }
        }
    }
}
