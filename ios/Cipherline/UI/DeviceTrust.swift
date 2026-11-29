import SwiftUI

// Device approval (A12-A14), own-device alarm (E3 / BN-8), stale devices (E4) and the pages opened from
// Settings → Devices. WRITTEN BLIND (no Mac build from the dev box). Mirrors android/.../ui/DeviceTrust.kt.

private func dtLabel(_ name: String?, _ platform: String?, _ id: String) -> String {
    if let n = name, !n.isEmpty { return (platform?.isEmpty == false) ? "\(n) (\(platform!))" : n }
    return "Device •••" + String(id.replacingOccurrences(of: "-", with: "").suffix(4))
}

private func dtAgo(_ ms: Int64) -> String {
    let s = max(0, Int64(Date().timeIntervalSince1970 * 1000) - ms) / 1000
    if s < 90 { return "just now" }
    let m = s / 60
    if m < 90 { return "\(m) minutes ago" }
    let h = m / 60
    return h < 36 ? "\(h) hours ago" : "\(h / 24) days ago"
}

struct DeviceTrustHost<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @ObservedObject private var nav = LinkNav.shared
    @ObservedObject private var near = Near.shared   // proximity sign-in pages (flag on; inert otherwise)
    @ObservedObject private var keyboard = KeyboardState.shared
    @ObservedObject private var firstRun = FirstRunGate.shared
    @State private var report: OwnDeviceReportFfi?
    @State private var pending: [PendingDeviceFfi] = []
    @State private var stale: [StaleDeviceFfi] = []
    @State private var hidden = false
    @State private var review: PendingDeviceFfi?
    @State private var version = 0
    /// `device:linked` (desktop's "New device linked" warning toast): who vouched for it and what the new device CALLED itself
    /// ("reported as": self-asserted). Shown until dismissed.
    @State private var linked: [[String]] = []
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        content()
            .clPush(isPresented: $nav.scan) { LinkScanView { nav.scan = false } }
            .clPush(isPresented: $nav.invite) { InviteShowView { nav.invite = false } }
            .clPush(isPresented: $near.addOpen) { NearAddDevicePage(initial: near.addInitial) { near.addOpen = false; near.addInitial = nil } }
            // Swipe-back withdraws a request that is still waiting (xfer-bg: the page disappearing alone no longer does).
            .clPush(isPresented: Binding(get: { near.pickOpen }, set: { open in if !open && near.pickOpen { near.withdrawWaitingAsk() }; near.pickOpen = open })) { NearPickPage { near.pickOpen = false } }
            .modifier(NearSheetsModifier())
            // usability2 #1: the banners PUSH the app down (never over a title or search), and are
            // capped at 40 % of the screen, scrolling past that — at a large text size the review
            // banner alone used to fill the screen and hide its own buttons.
            .safeAreaInset(edge: .top, spacing: 0) {
                if !keyboard.visible {   // usertest3: not while typing
                    VStack(spacing: 0) {
                        // Flow H (flag on): "Someone is recovering your account" / "A new device signed in with your passkey" lead the alerts.
                        if Near.enabled { CappedScroll(cap: UIScreen.main.bounds.height * 0.4) { RecoveryAlertBanners() } }
                        CappedScroll(cap: UIScreen.main.bounds.height * 0.4) { banners }
                        // Below the security alerts, above everything else (spec E).
                        NearBanners()
                    }
                }
            }
            .sheet(item: $review) { d in ClPopupHost { ApproveSheet(device: d) { review = nil; version += 1 }.presentationDetents([.medium, .large]) } }
            .sheet(isPresented: Binding(get: { !stale.isEmpty }, set: { if !$0 { stale = [] } })) { ClPopupHost { StaleSheet(initial: stale) { stale = [] }.presentationDetents([.large]) } }
            .task(id: version) {
                if let r = try? await engine.ownDeviceCheck() { report = r }
                if let p = try? await engine.pendingDevices() { pending = p }
            }
            .task { while !Task.isCancelled { try? await Task.sleep(nanoseconds: 60_000_000_000); version += 1 } }
            .task { try? await Task.sleep(nanoseconds: 20_000_000_000); if let s = try? await engine.staleDevicesDue() { stale = s } }
            // `device:approval_pending` / `reset_requested` / `approval_resolved` / `linked` arrive as a re-read trigger on this slot, so a
            // request shows (and a resolved one goes) at once instead of on the next 60 s tick.
            .onReceive(Core.shared.events) { e in
                if case let .ownDataChanged(slot) = e, slot == "device_trust" { version += 1 }
                if case let .live(name, json) = e, name == "device:linked",
                   let d = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
                   let by = d["approved_by_device_name"] as? String, let label = d["device_label"] as? String {
                    linked = Array((linked + [[by, label]]).suffix(3))
                }
            }
    }

    @ViewBuilder private var banners: some View {
        let alerts = report?.alerts ?? []
        // Flag on: a recovery row has its own alert (RecoveryAlertBanners: Deny / It's me), not the legacy reset / approval banners.
        let listed = Near.enabled ? pending.filter { !$0.recovery } : pending
        let resets = listed.filter { $0.resetDueAt != nil }
        let waiting = listed.filter { $0.resetDueAt == nil }
        let showAlarm = !hidden && report != nil && (!alerts.isEmpty || report!.selfKeyMismatch)
        if !linked.isEmpty || showAlarm || !resets.isEmpty || !waiting.isEmpty {
            VStack(spacing: 8) {
                ForEach(linked, id: \.self) { pair in
                    DtBanner(danger: true, title: "New device linked",
                             body_: "Approved by \(pair[0]) — reported as \"\(pair[1])\". If you didn't do this, remove it in Settings → Security & devices and change your password.", onHide: nil) {
                        ClButton("Dismiss", variant: .ghost, size: .sm) { linked.removeAll { $0 == pair } }
                    }
                }
                ForEach(resets, id: \.deviceId) { d in
                    DtBanner(danger: true, title: "A device reset was requested",
                             body_: "Someone asked to reset your account's devices from \(dtLabel(d.deviceName, d.platform, d.deviceId)). It takes effect in 24 hours unless you cancel it.", onHide: nil) {
                        ClButton("Cancel reset", variant: .danger, size: .sm) { Task { _ = try? await engine.cancelDeviceReset(deviceId: d.deviceId); version += 1 } }
                    }
                }
                if let d = waiting.first {
                    DtBanner(danger: false, title: "\(d.deviceName.isEmpty ? "A new device" : d.deviceName) is waiting for approval", body_: "Approve it only if it's yours and you're holding it.", onHide: nil) {
                        ClButton("Review", size: .sm) { review = d }
                    }
                }
                if showAlarm, let r = report {
                    DtBanner(danger: true,
                             title: r.selfKeyMismatch ? "The server is publishing a key for this device that this device does not hold." : alerts.count == 1 ? "A device on your account needs your attention." : "\(alerts.count) devices on your account need your attention.",
                             body_: r.selfKeyMismatch ? "Messages sent to that key are not reaching this device, and could be read by whoever holds it. Don't share your verification code until this is resolved."
                                                       : "A device receives every message you send and receive. If one isn't yours, remove it and change your password.",
                             onHide: { hidden = true }) {
                        VStack(alignment: .leading, spacing: 8) {
                            ForEach(alerts, id: \.deviceId) { a in
                                VStack(alignment: .leading, spacing: 6) {
                                    ClText(dtLabel(a.deviceName, a.platform, a.deviceId) + " · " + (a.kind == "key_changed" ? "now presents a different key" : a.kind == "rejected_still_listed" ? "you said this is not yours, and it is still on your account" : "added \(dtAgo(a.firstSeenMs))") + (a.gone ? " (no longer listed)" : ""), Cl.Roles.bodySm)
                                    HStack(spacing: 8) {
                                        ClButton("Not me — remove it", variant: .danger, size: .sm) { Task { try? await engine.ownDeviceReject(deviceId: a.deviceId); version += 1 } }
                                        if a.kind != "rejected_still_listed" { ClButton("This was me", variant: .ghost, size: .sm) { try? engine.ownDeviceConfirm(deviceId: a.deviceId); version += 1 } }
                                    }
                                }
                            }
                        }
                    }
                }
            }.padding(.horizontal, 10).padding(.vertical, 8)
        }
    }
}

extension PendingDeviceFfi: Identifiable { public var id: String { deviceId } }

private struct DtBanner<Actions: View>: View {
    let danger: Bool; let title: String; let body_: String; let onHide: (() -> Void)?
    @ViewBuilder let actions: () -> Actions
    var body: some View {
        let tint = danger ? Cl.Colors.flash : Cl.Colors.lume
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: danger ? .warning : .shieldCheck, size: 20, color: tint)
                VStack(alignment: .leading, spacing: 3) { ClText(title, Cl.Roles.rowTitle, tone: danger ? .careful : .body); ClText(body_, Cl.Roles.caption, tone: .secondary) }
            }
            actions()
            if let onHide { ClButton("Hide until next launch", variant: .link, size: .sm, action: onHide) }
        }
        .padding(12).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(tint.opacity(0.6), lineWidth: 1))
    }
}

/// Approver: type the six digits the NEW device shows (never shown here — that is the check).
struct ApproveSheet: View {
    let device: PendingDeviceFfi
    let onDone: () -> Void
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("Approve \(device.deviceName.isEmpty ? "this device" : device.deviceName)?", Cl.Roles.modalTitle)
            ClText("\(device.platform) signed in to your account. Type the 6-digit code it's showing — if it shows none, it isn't yours.", Cl.Roles.body, tone: .secondary)
            ClInput(text: Binding(get: { code }, set: { code = String($0.filter(\.isNumber).prefix(6)); error = nil }), label: "Code on the new device", error: error, keyboard: .numberPad)
            ClButton("Approve", enabled: code.count == 6, loading: busy, fullWidth: true) {
                busy = true
                Task {
                    do { let r = try await Core.shared.engine.approvePendingDevice(deviceId: device.deviceId, typedCode: code); if r.ok { onDone() } else { error = r.message } }
                    catch { self.error = errorText(error) }
                    busy = false
                }
            }
            HStack(spacing: 10) {
                ClButton("Not now", variant: .ghost, fullWidth: true, action: onDone)
                ClButton("Not me", variant: .danger, fullWidth: true) { Task { _ = try? await Core.shared.engine.denyPendingDevice(deviceId: device.deviceId); onDone() } }
            }
        }.padding(20).background(Cl.Colors.deep.ignoresSafeArea())
    }
}

/// E4: "Still using these devices?" — Keep / Remove per row; Done keeps what is left.
private struct StaleSheet: View {
    let initial: [StaleDeviceFfi]
    let onClose: () -> Void
    @State private var left: [StaleDeviceFfi] = []
    @State private var confirm: StaleDeviceFfi?
    @State private var errors: [String: String] = [:]
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let one = left.count == 1
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ClText(one ? "Still using this device?" : "Still using these devices?", Cl.Roles.modalTitle)
                ClText(left.contains { $0.tier == "180d" } ? "\(one ? "It hasn’t" : "Some haven’t") been used in over 6 months." : "\(one ? "It hasn’t" : "They haven’t") been used in over a month.", Cl.Roles.body, tone: .secondary)
                ClText("Each of your devices keeps its own keys and still gets a copy of every message. Remove the ones you no longer have — they are signed out right away.", Cl.Roles.caption, tone: .tertiary)
                ForEach(left, id: \.deviceId) { d in
                    VStack(alignment: .leading, spacing: 6) {
                        ClText(d.deviceName.isEmpty ? "Unnamed device" : d.deviceName, Cl.Roles.rowTitle)
                        ClText([d.platform, d.lastActiveOn.map { "last active \($0)" }].compactMap { $0 }.joined(separator: " · "), Cl.Roles.caption, tone: d.tier == "180d" ? .careful : .secondary)
                        if let e = errors[d.deviceId] { ClText(e, Cl.Roles.caption, tone: .careful) }
                        HStack(spacing: 8) {
                            ClButton("Keep", variant: .ghost, size: .sm) {
                                Task { do { try await engine.staleKeep(deviceIds: [d.deviceId], tiers: [d.tier]); left.removeAll { $0.deviceId == d.deviceId } } catch { errors[d.deviceId] = "Couldn’t save that. Try again." } }
                            }
                            ClButton("Remove", variant: .danger, size: .sm) { confirm = d }
                        }
                    }.padding(12).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                }
                ClButton("Done", fullWidth: true) { finish() }
            }.padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onAppear { left = initial }
        .confirmationDialog("Remove \(confirm?.deviceName ?? "this device")?", isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } }), titleVisibility: .visible, presenting: confirm) { d in
            Button("Remove device", role: .destructive) {
                Task {
                    do { try await engine.revokeDevice(deviceId: d.deviceId); left.removeAll { $0.deviceId == d.deviceId }; if left.isEmpty { onClose() } }
                    catch { errors[d.deviceId] = "Couldn’t remove it. Try again." }
                }
            }
        } message: { _ in Text("It will be signed out right away, and any messages still waiting for it will be deleted. You can sign in on it again later as a new device.") }
    }

    private func finish() {
        let rest = left
        Task { try? await engine.staleKeep(deviceIds: rest.map(\.deviceId), tiers: rest.map(\.tier)); onClose() }
    }
}

/// A12: this install registered but no approved device has vouched for it yet.
struct DeviceApprovalPendingView: View {
    let onApproved: () -> Void
    let onSignOut: () -> Void
    @State private var status = "pending"
    @State private var code: String?
    @State private var resetDue: String?
    @State private var error: String?
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                ClText("cipherline", Cl.Roles.display)
                if status == "pending" {
                    ClText("Approve this device", Cl.Roles.title)
                    ClText("Open Cipherline on a device you're already signed in to — it will ask you to approve this phone. Type this code there:", Cl.Roles.body, tone: .secondary)
                    Text(code.map { String($0.prefix(3)) + " " + String($0.dropFirst(3)) } ?? "······")
                        .font(.system(size: 40, design: .monospaced)).foregroundColor(Cl.Colors.lume)
                        .frame(maxWidth: .infinity).padding(.vertical, 18).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
                    if resetDue != nil {
                        ClText("A reset is scheduled. If you don't cancel it from another device, this device is approved automatically when the 24-hour wait ends.", Cl.Roles.caption, tone: .careful)
                    } else {
                        ClButton("I lost all my other devices", variant: .ghost, fullWidth: true) {
                            Task { do { resetDue = try await engine.requestDeviceReset() ?? "soon" } catch { self.error = errorText(error) } }
                        }
                    }
                    if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
                } else {
                    ClText(status == "expired" ? "This request expired." : "This device wasn't approved.", Cl.Roles.title, tone: .careful)
                    ClText("Sign in again to start over.", Cl.Roles.body, tone: .secondary)
                }
                ClButton("Sign out", variant: .ghost, fullWidth: true, action: onSignOut)
            }.padding(24)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task {
            while !Task.isCancelled {
                if let a = try? await engine.ownApprovalPoll() {
                    status = a.status; code = a.code; resetDue = a.resetDueAt
                    if a.status == "approved" { onApproved(); return }
                }
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }
}


/// Content at its natural height, scrolling only past `cap` (ViewThatFits + a ScrollView alternative made the whole inset
/// as tall as the cap, centring a short banner in empty space).
struct CappedScroll<Content: View>: View {
    let cap: CGFloat
    @ViewBuilder let content: () -> Content
    @State private var height: CGFloat = 0
    var body: some View {
        ScrollView {
            content().background(GeometryReader { g in Color.clear.preference(key: CappedScrollHeight.self, value: g.size.height) })
        }
        .frame(height: min(height, cap))
        .onPreferenceChange(CappedScrollHeight.self) { height = $0 }
    }
}
private struct CappedScrollHeight: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}
