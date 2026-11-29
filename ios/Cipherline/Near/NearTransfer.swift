import SwiftUI

// Flow E (transfer banners, details, stop), flow F (Settings › Storage › Move your history, the device picker, the own-device sender sheet).
// iOS adds the keep-open line (`e.ios.keep`): iOS suspends a backgrounded app, so a transfer pauses and resumes by itself (`e.bg.s`).
// Twin of android/.../near/NearTransfer.kt.

private func pct(_ done: UInt64, _ total: UInt64) -> Double { total == 0 ? 0 : min(1, max(0, Double(done) / Double(total))) }

/// The one place a transfer, a review request or a result shows (UX spec component 3 + E): under the status bar, below security alerts, above everything else.
struct NearBanners: View {
    @ObservedObject private var near = Near.shared
    @ObservedObject private var st = NearBannerState.shared
    @Environment(\.scenePhase) private var scene
    @State private var resumedFromBackground = false

    var body: some View {
        inner
    }

    private func kind(_ s: NearStateFfi) -> NearBannerKind? {
        bannerFor(role: s.role, phase: s.phase, reconnecting: s.transfer?.reconnecting == true, pageOpen: near.pageOpen, doneNoHistory: s.doneNoHistory, hasPartial: s.partial != nil, doneDismissed: st.doneDismissed, onlyDismissed: st.onlyGone, paused: s.paused, hadTransfer: s.transfer != nil, failure: s.failure)
    }

    @ViewBuilder private var inner: some View {
        let s = near.state
        let k = kind(s)
        let sender = s.role == "approver" || s.role == "own_sender"
        let device = (s.role == "own_receiver" ? near.ownTarget : nil) ?? (cleanLabel(s.peerLabel).isEmpty ? "your other device" : cleanLabel(s.peerLabel))
        VStack(spacing: 6) {
            if let note = st.note { BannerCard(icon: .check, title: note, sub: nil, tone: .ok) {} }
            switch k {
            case .incoming:
                BannerCard(icon: .shieldCheck, title: NS.f(NS.inTitle, ("device", device)), sub: NS.inSub) {
                    ClButton(NS.inBtn, size: .sm) { near.addOpen = true }
                }
            case .transferring, .reconnecting:
                let t = s.transfer
                let reco = k == .reconnecting
                let eta = near.eta(for: t)
                let counts: String = t.map { x in
                    let base = NS.f(eta == nil ? NS.bnSNoEta : NS.bnS, ("done", fmtBytes(Int64(x.bytesDone))), ("total", fmtBytes(Int64(x.bytesTotal))))
                    return eta.map { base.replacingOccurrences(of: "{eta}", with: "\($0)") } ?? base
                } ?? NS.applying
                // The core seals the container when Approve is confirmed: a few seconds at 0 bytes is "getting ready", not a stalled bar.
                let sealing = !reco && (t?.bytesDone ?? 0) == 0
                // Every byte is here but the history is still being added to the chats (B8): say so, no frozen counter, nothing to pause.
                let applying = isApplying(role: s.role, phase: s.phase, paused: s.paused, reconnecting: reco, bytesDone: t?.bytesDone ?? 0, bytesTotal: t?.bytesTotal ?? 0)
                let sub = reco ? (resumedFromBackground ? NS.bgS : NS.intS) : (applying ? NS.applying : (sealing ? NS.sealing : counts))
                BannerCard(icon: reco ? .clock : .download, title: reco ? NS.f(NS.intT, ("device", device)) : NS.f(sender ? NS.sndT : NS.bnT, ("device", device)), sub: sub, progress: reco || sealing || applying ? nil : t.map { pct($0.bytesDone, $0.bytesTotal) }) {
                    VStack(alignment: .leading, spacing: 6) {
                        ClText(NS.iosKeep, Cl.Roles.caption, tone: .tertiary)
                        if !sender && !reco { ClText(NS.bnLater, Cl.Roles.caption, tone: .tertiary) }
                        HStack(spacing: 8) {
                            if !reco && !applying { ClButton(NS.pause, variant: .ghost, size: .sm) { _ = Core.shared.engine.nearPause() } }
                            ClButton(NS.details, variant: .ghost, size: .sm) { st.detailsOpen = true }
                        }
                    }
                }
            case .paused:
                let t = s.transfer
                let mine = s.paused == "me"
                let sub = mine
                    ? (t.map { NS.f(NS.pausedS, ("done", fmtBytes(Int64($0.bytesDone))), ("total", fmtBytes(Int64($0.bytesTotal)))) } ?? NS.pausedT)
                    : NS.f(NS.pausedPeerS, ("device", device))
                BannerCard(icon: .pause, title: mine ? NS.pausedT : NS.f(NS.pausedPeerT, ("device", device)), sub: sub, progress: t.map { pct($0.bytesDone, $0.bytesTotal) }) {
                    HStack(spacing: 8) {
                        if mine { ClButton(NS.resume, size: .sm) { _ = Core.shared.engine.nearResume() } }
                        ClButton(NS.details, variant: .ghost, size: .sm) { st.detailsOpen = true }
                    }
                }
            case .done:
                BannerCard(icon: .check, title: sender ? NS.f(NS.sndDone, ("device", device)) : NS.eDoneT, sub: sender ? nil : doneLine(messages: s.doneMessages, chats: s.doneConversations, device: device), tone: .ok, onDismiss: { st.doneDismissed = true }) {}
            case .only:
                BannerCard(icon: .info, title: NS.onlyT, sub: NS.onlyS, onDismiss: { st.dismissOnly() }) {
                    HStack(spacing: 8) {
                        ClButton(NS.onlyTransfer, size: .sm) { near.pickOpen = true }
                        ClButton(NS.onlyRestore, variant: .ghost, size: .sm) { near.openStorage = true }
                    }
                }
            case .partial:
                BannerCard(icon: .info, title: NS.partialT, sub: NS.f(NS.partialS, ("done", s.partial.map { fmtBytes(Int64($0.bytesDone)) } ?? "Some")), onDismiss: { near.cancel() }) { KeepButtons() }
            case .receiveFailed:
                if receiveEnd(failure: s.failure) == .noSpace {
                    let total = Int64(s.transfer?.bytesTotal ?? 0)
                    BannerCard(icon: .storage, title: NS.spaceT, sub: total > 0 ? NS.f(NS.spaceS, ("size", fmtBytes(total))) : NS.spaceSNoSize, tone: .careful, onDismiss: { near.cancel() }) {}
                } else if receiveEnd(failure: s.failure) == .interrupted {
                    BannerCard(icon: .warning, title: NS.lostT, sub: NS.f(NS.interruptedS, ("device", device)), tone: .careful, onDismiss: { near.cancel() }) {
                        ClButton(NS.transferAgain, size: .sm) { near.cancel(); near.pickOpen = true }
                    }
                } else {
                    BannerCard(icon: .warning, title: NS.lostT, sub: NS.f(NS.lostS, ("device", device)), tone: .careful, onDismiss: { near.cancel() }) {
                        ClButton(NS.transferAgain, size: .sm) { near.cancel(); near.pickOpen = true }
                    }
                }
            case nil:
                EmptyView()
            }
        }
        .padding(.horizontal, 12).padding(.vertical, near.state.phase == "idle" && st.note == nil ? 0 : 6)
        .onChange(of: s.phase) { p in
            if p != "done" { st.doneDismissed = false }
            if p != "transfer_paused" && p != "transferring" { resumedFromBackground = false }
        }
        .onChange(of: scene) { sc in if sc == .active && near.state.phase == "transfer_paused" { resumedFromBackground = true } }   // came back with the transfer waiting: `e.bg.s`
        .task(id: k) { if k == .done { try? await Task.sleep(nanoseconds: 8_000_000_000); if !Task.isCancelled { st.doneDismissed = true } } }
        .sheet(isPresented: $st.detailsOpen) { ClPopupHost { DetailsSheet(device: device).clFitSheet() } }
        .sheet(isPresented: $st.stopAsk) { ClPopupHost { StopSheet(sender: sender).clFitSheet() } }
    }
}

/// Is any Near banner about to show? (Same rule `NearBanners` draws by; the banner slot uses it for its own spacing.)
func nearBannerVisible() -> Bool {
    let s = Near.shared.state, st = NearBannerState.shared
    return st.note != nil || bannerFor(role: s.role, phase: s.phase, reconnecting: s.transfer?.reconnecting == true, pageOpen: Near.shared.pageOpen, doneNoHistory: s.doneNoHistory, hasPartial: s.partial != nil, doneDismissed: st.doneDismissed, onlyDismissed: st.onlyGone, paused: s.paused, hadTransfer: s.transfer != nil, failure: s.failure) != nil
}

private struct KeepButtons: View {
    var body: some View {
        HStack(spacing: 8) {
            ClButton(NS.stopKeep, size: .sm) { keepArrived() }
            ClButton(NS.stopDiscard, variant: .danger, size: .sm) { Core.shared.engine.nearIncomingDiscard(); Near.shared.cancel() }
        }
    }
}

func keepArrived() {
    Task { @MainActor in
        let st = NearBannerState.shared
        do {
            let d = try await Core.shared.engine.nearKeepPartial()
            st.note = "Kept what arrived: \(d.messages) messages."
        } catch { st.note = "Couldn’t keep what arrived." }
        Near.shared.cancel()
        try? await Task.sleep(nanoseconds: 8_000_000_000)
        st.note = nil
    }
}

private struct BannerCard<Actions: View>: View {
    let icon: ClIcon
    let title: String
    let sub: String?
    var tone: ClTone = .accent
    var progress: Double? = nil
    var onDismiss: (() -> Void)? = nil
    @ViewBuilder var actions: () -> Actions
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: icon, size: 20, color: tone.color)
                VStack(alignment: .leading, spacing: 3) {
                    ClText(title, Cl.Roles.rowTitle)
                    if let sub { ClText(sub, Cl.Roles.caption, tone: .secondary) }
                }.frame(maxWidth: .infinity, alignment: .leading)
                if let onDismiss {
                    Button(action: onDismiss) { ClIconView(icon: .close, size: 16, color: Cl.Colors.faint).padding(4) }.buttonStyle(.plain).accessibilityLabel("Dismiss")
                }
            }
            if let progress {
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Cl.Colors.sink)
                        Capsule().fill(LinearGradient(colors: [Cl.Colors.lumeDeep, Cl.Colors.lume], startPoint: .leading, endPoint: .trailing)).frame(width: max(g.size.width * 0.02, g.size.width * progress))
                    }
                }
                .frame(height: 5)
                .accessibilityElement().accessibilityLabel(NS.f(NS.progressA11y, ("pct", "\(Int(progress * 100))")))
            }
            actions()
        }
        .padding(12)
        .background(Cl.Colors.deep, in: shape)
        .overlay(shape.strokeBorder(Cl.Colors.lume.opacity(0.35), lineWidth: 1))
    }
}

private struct DetailsSheet: View {
    let device: String
    @ObservedObject private var near = Near.shared
    @Environment(\.dynamicTypeSize) private var dts
    var body: some View {
        let t = near.state.transfer
        let eta = near.eta(for: t)
        VStack(alignment: .leading, spacing: 12) {
            ClText(NS.detTitle, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
            row(NS.detFrom, device)
            if let t { row(NS.detRecv, "\(fmtBytes(Int64(t.bytesDone))) of \(fmtBytes(Int64(t.bytesTotal)))");  }
            row(NS.detLeft, eta.map { "about \($0) min" } ?? NS.detLeftUnknown)
            ClText(NS.iosKeep, Cl.Roles.caption, tone: .tertiary)
            if near.state.paused == "me" { ClButton(NS.resume, fullWidth: true) { _ = Core.shared.engine.nearResume() } }
            else if near.state.paused == nil && near.state.phase == "transferring" { ClButton(NS.pause, variant: .ghost, fullWidth: true) { _ = Core.shared.engine.nearPause() } }
            ClButton(NS.cancel, variant: .ghost, fullWidth: true) { NearBannerState.shared.detailsOpen = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { NearBannerState.shared.stopAsk = true } }
            ClButton(NS.close, fullWidth: true) { NearBannerState.shared.detailsOpen = false }
        }
        .padding(.horizontal, 20).padding(.vertical, 18)
    }
    @ViewBuilder private func row(_ k: String, _ v: String) -> some View {
        if dts >= .accessibility1 { VStack(alignment: .leading, spacing: 0) { ClText(k, Cl.Roles.bodySm, tone: .secondary); ClText(v, Cl.Roles.bodyStrong) } }
        else { HStack { ClText(k, Cl.Roles.bodySm, tone: .secondary); Spacer(); ClText(v, Cl.Roles.bodyStrong) } }
    }
}

private struct StopSheet: View {
    let sender: Bool
    @ObservedObject private var near = Near.shared
    var body: some View {
        let got = near.state.transfer.map { fmtBytes(Int64($0.bytesDone)) } ?? "Some"
        VStack(alignment: .leading, spacing: 12) {
            if sender {
                ClText("Stop sending?", Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                ClText("Nothing more will be sent. The other device keeps what it already has, or can ask again from Settings › Storage.", Cl.Roles.body, tone: .secondary)
                ClButton("Stop sending", variant: .danger, fullWidth: true) { NearBannerState.shared.stopAsk = false; near.cancel() }
            } else {
                ClText(NS.stopT, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                ClText(NS.f(NS.stopS, ("done", got)), Cl.Roles.body, tone: .secondary)
                ClButton(NS.stopKeep, fullWidth: true) { NearBannerState.shared.stopAsk = false; near.cancel(); keepArrived() }
                ClButton(NS.stopDiscard, variant: .danger, fullWidth: true) { NearBannerState.shared.stopAsk = false; Core.shared.engine.nearIncomingDiscard(); near.cancel() }
            }
            ClButton(NS.stopGoOn, variant: .ghost, fullWidth: true) { NearBannerState.shared.stopAsk = false }
        }
        .padding(.horizontal, 20).padding(.vertical, 18)
    }
}

// MARK: - Settings › Storage › Move your history (F)

/// The first card of the Storage pane: the own-device LAN transfer, the only way history moves between devices. The existing restore-from-file flow stays where it is (Backups card); the row below says so.
struct MoveHistoryCard: View {
    var body: some View {
        SdCard(title: NS.fCard) {
            SdRow(title: NS.fTransferT, value: NS.fTransferV, icon: NearIcons.smartphone, first: true) {
                ClButton(NS.fTransferBtn, variant: .ghost, size: .sm) { Near.shared.pickOpen = true }
            }
        }
    }
}

/// DEV gallery only: canned devices for the picker (nil in every real run; the page then loads the account's devices).
struct PickFixture { var devices: [DeviceFfi]?; var online: Set<String>; var picked: String?; var loadFailed = false; var slow = false }
enum NearPickGallery { static var fixture: PickFixture? }

/// F-pick / F-wait / every end of the request as one page (opened from Settings › Storage, the sign-in history step and the "Only" banner).
/// Loading, error (Try again), empty (restore) and list states; list rows are whole-row targets (>= 64 pt). Twin of the Android page.
struct NearPickPage: View {
    let onClose: () -> Void
    @ObservedObject private var near = Near.shared
    @State private var devices: [DeviceFfi]?
    @State private var loadFailed = false
    @State private var online: Set<String> = []
    @State private var picked: String?
    @State private var err: String?
    @State private var reload = 0
    @State private var restore = false
    @State private var slow = false

    var body: some View {
        let s = near.state
        let screen = screenFor(phase: s.phase)
        let own = s.role == "own_receiver"
        let dev = devices?.first { $0.deviceId == picked }
        let name = cleanLabel(dev?.deviceName).isEmpty ? "your other device" : cleanLabel(dev?.deviceName)
        VStack(spacing: 0) {
            ClTopBar(title: NS.fPickTitle, onBack: { if own && ownAskPending(phase: s.phase) { near.cancel() }; onClose() }) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if own && (screen == .refused || screen == .failed || screen == .expired) {
                        let end = ownAskEnd(screen: screen, refusal: s.refusal, failure: s.failure)
                        CalmHeader(title: endTitle(end, name), message: endBody(end, name), broken: true, left: NearIcons.smartphone, right: platformIcon(dev?.platform)).padding(.top, 8)
                        ClButton(NS.tryAgain, enabled: picked != nil, fullWidth: true) { if let id = picked { near.cancel(); ask(id) } }
                        ClButton(NS.fOtherDevice, variant: .ghost, fullWidth: true) { near.cancel(); picked = nil }
                    } else if own && isLive(phase: s.phase) {
                        waitPanel(name: name, platform: dev?.platform)
                    } else if loadFailed {
                        HintRow(text: NS.fPickError, icon: .warning)
                        ClButton(NS.tryAgain, fullWidth: true, icon: .refresh) { reload += 1 }
                    } else if devices == nil {
                        ProgressView().tint(Cl.Colors.lume).frame(maxWidth: .infinity).padding(.top, 48).accessibilityLabel("Loading your devices")
                    } else if devices!.isEmpty {
                        CalmHeader(title: NS.fCard, message: NS.fPickNone, broken: true).padding(.top, 8)
                        ClButton(NS.fPickRestore, fullWidth: true, icon: .backup) { restore = true }
                    } else {
                        HintRow(text: NS.fPickNet, icon: NearIcons.wifi)
                        ClText(NS.fPickSub, Cl.Roles.bodySm, tone: .secondary)
                        SdCard {
                            ForEach(Array(devices!.enumerated()), id: \.element.deviceId) { i, d in
                                let live = online.contains(d.deviceId)
                                DeviceRow(device: d, live: live, on: pickerSelectable(platform: d.platform, connected: live), first: i == 0) { ask(d.deviceId) }
                            }
                        }
                        if let err { HintRow(text: err, icon: .warning) }
                        ClButton(NS.fPickRestore, variant: .ghost, fullWidth: true, icon: .backup) { restore = true }
                    }
                }
                .padding(.horizontal, 20).padding(.vertical, 16)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: reload) { await load() }
        // xfer-bg: the page DISAPPEARING no longer withdraws the request (the app lock, a rebuilt hierarchy on return from the authenticator app are
        // not the person's choice). Back (the top bar here, swipe-back through DeviceTrustHost's binding) and Cancel withdraw a waiting request.
        .onAppear { if picked == nil, near.state.role == "own_receiver", isLive(phase: near.state.phase) { picked = near.ownTargetId } }
        // The other device said yes and the network leg is up: the banner takes over (progress, pause / resume, cancel, keep what arrived).
        .onChange(of: near.state.phase) { ph in if picked != nil && near.state.role == "own_receiver" && ownTransferBegun(phase: ph) { onClose() } }
        .sheet(isPresented: $restore) { ClPopupHost { BackupRestoreSheet { restore = false }.clFitSheet() } }
    }

    private func ask(_ id: String) {
        picked = id; err = nil; slow = false; near.ownTargetId = id
        let n = cleanLabel(devices?.first { $0.deviceId == id }?.deviceName); near.ownTarget = n.isEmpty ? nil : n
        near.start(.ownRequest(id)) { err = $0 }
    }

    private func load() async {
        if let f = NearPickGallery.fixture { devices = f.devices; online = f.online; picked = f.picked; loadFailed = f.loadFailed; slow = f.slow; return }
        loadFailed = false; devices = nil
        do { devices = try await Core.shared.engine.devices().filter { !$0.current } } catch { loadFailed = true; return }
        if let o = try? await apiObj("GET", "/devices/presence"), let arr = o["devices"] as? [[String: Any]] {
            online = Set(arr.compactMap { ($0["connected"] as? Bool == true) ? $0["device_id"] as? String : nil })
        }
    }

    private func endTitle(_ e: OwnAskEnd, _ name: String) -> String {
        switch e {
        case .noNetwork: return NS.f(NS.fNonetTitle, ("device", name))
        case .timedOut: return NS.f(NS.fNoanswerTitle, ("device", name))
        case .declined: return NS.f(NS.fDeclinedTitle, ("device", name))
        case .busy: return NS.f(NS.fBusyTitle, ("device", name))
        case .earlierRequest: return NS.f(NS.fEarlierTitle, ("device", name))
        case .stopped: return NS.f(NS.fStoppedTitle, ("device", name))
        case .failed: return NS.fFailedTitle
        }
    }
    private func endBody(_ e: OwnAskEnd, _ name: String) -> String {
        switch e {
        case .noNetwork: return NS.fNonetBody
        case .timedOut: return NS.f(NS.fNoanswerBody, ("device", name))
        case .declined: return NS.f(NS.fDeclined, ("device", name))
        case .busy: return NS.f(NS.fBusy, ("device", name))
        case .earlierRequest: return NS.f(NS.fEarlier, ("device", name))
        case .stopped: return NS.f(NS.fStoppedBody, ("device", name))
        case .failed: return NS.fFailedBody
        }
    }

    /// F-wait: what to do on the other device, a live indicator, and after 20 s the "nothing yet?" hint (also the too-old case).
    @ViewBuilder private func waitPanel(name: String, platform: String?) -> some View {
        VStack(spacing: 12) {
            DevicePair(left: NearIcons.smartphone, right: platformIcon(platform), broken: false, live: true)
            ClText(NS.f(NS.fWaitTitle, ("device", name)), Cl.Roles.display, align: .center).accessibilityAddTraits(.isHeader).padding(.top, 4)
            ClRich(text: NS.f(NS.fWaitBody, ("device", name)), role: Cl.Roles.body, tone: .secondary, align: .center)
            HStack(spacing: 10) {
                ProgressView().tint(Cl.Colors.lume).controlSize(.small)
                ClText(NS.f(NS.fWaitSending, ("device", name)), Cl.Roles.bodySm, tone: .secondary)
            }.padding(.top, 4)
        }
        .frame(maxWidth: .infinity).padding(.top, 8)
        .task { try? await Task.sleep(nanoseconds: 20_000_000_000); if !Task.isCancelled { slow = true } }
        if slow { HintRow(text: NS.f(NS.fWaitSlow, ("device", name)), icon: .info) }
        ClButton(NS.cancel, variant: .ghost, fullWidth: true) { near.cancel() }
    }
}

/// One of the account's other devices: the whole row is the target (>= 64 pt), a chevron says it opens the next step.
private struct DeviceRow: View {
    let device: DeviceFfi
    let live: Bool
    let on: Bool
    let first: Bool
    let action: () -> Void
    var body: some View {
        let d = device
        let title = cleanLabel(d.deviceName).isEmpty ? "Unknown device" : cleanLabel(d.deviceName)
        let sub = live ? NS.f(NS.fPickOnline, ("platform", platformName(d.platform))) : NS.f(NS.fPickOffline, ("platform", platformName(d.platform)), ("date", lastActiveText(d.lastActiveOn ?? d.lastSeenAt, today: Date())))
        let note: String? = live ? nil : (on ? NS.fPickPhoneNote : NS.fPickOfflineNote)
        VStack(spacing: 0) {
            if !first { Rectangle().fill(Cl.Colors.border.opacity(0.5)).frame(height: 1) }
            Button(action: action) {
                HStack(spacing: 12) {
                    ZStack(alignment: .bottomTrailing) {
                        RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Cl.Colors.surface).frame(width: 40, height: 40)
                            .overlay(ClIconView(icon: platformIcon(d.platform), size: 20, color: Cl.Colors.lume))
                        if live { Circle().fill(Cl.Colors.ok).frame(width: 9, height: 9).overlay(Circle().stroke(Cl.Colors.deep, lineWidth: 1.5)).padding(3) }
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        ClText(title, Cl.Roles.rowTitle, lines: 1)
                        ClText(sub, Cl.Roles.caption, tone: .secondary, lines: 2)
                        if let note { ClText(note, Cl.Roles.caption, tone: .tertiary) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if on { ClIconView(icon: .chevronRight, size: 18, color: Cl.Colors.faint) }
                }
                .padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 64).contentShape(Rectangle())
            }
            .buttonStyle(.plain).disabled(!on).opacity(on ? 1 : 0.5)
            .accessibilityHint(on ? NS.fTransferBtn : (note ?? ""))
        }
    }
}

/// F-sender: another of this account's devices asked for this phone's history. Who asks, what goes, how it goes, then Face ID / passcode.
struct NearOwnSenderSheet: View {
    @ObservedObject private var near = Near.shared
    @State private var attach = true
    @State private var gate = NearGate.mode()
    var body: some View {
        let s = near.state
        let device = s.peerLabel ?? "Another device"
        let offer = s.offer
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                DevicePair(left: NearIcons.smartphone, right: platformIcon(s.peerPlatform), live: true).frame(maxWidth: .infinity).padding(.top, 4)
                ClText(NS.f(NS.fSndTitle, ("device", device)), Cl.Roles.modalTitle, align: .center).frame(maxWidth: .infinity).accessibilityAddTraits(.isHeader)
                ClText(s.peerPlatform == nil ? NS.f(NS.fSndBodyPlain, ("device", device)) : NS.f(NS.fSndBody, ("device", device), ("platform", platformName(s.peerPlatform))), Cl.Roles.body, tone: .secondary, align: .center).frame(maxWidth: .infinity)
                if let offer, offer.available {
                    let attBytes = max(0, Int64(offer.totalBytes) - Int64(offer.textBytes))
                    SdCard(title: NS.fSndWhat) {
                        SdRow(NS.fSndMsgs, value: Int(offer.messages).formatted(), icon: .chat, first: true)
                        SdRow(title: NS.fSndAtt, value: offer.attachments == 0 ? "None" : (attach ? "\(Int(offer.attachments).formatted()) · \(fmtBytes(attBytes))" : "Not included"), icon: .attach) {
                            ClToggle(isOn: $attach).environment(\.clRowLabel, "Include attachments")
                        }
                        SdRow(NS.fSndExtras, value: NS.fSndIncluded, icon: .emoji)
                    }
                    HStack {
                        ClText("Total", Cl.Roles.bodySm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
                        ClText(fmtBytes(Int64(attach ? offer.totalBytes : offer.textBytes)), Cl.Roles.bodyStrong)
                    }
                } else {
                    HStack(spacing: 10) { ProgressView().tint(Cl.Colors.lume).controlSize(.small); ClText(NS.fSndSizing, Cl.Roles.bodySm, tone: .secondary) }
                }
                HintRow(text: NS.f(NS.fSndHow, ("device", device)), icon: NearIcons.wifi)
                if s.message == "biometric_failed" { HintRow(text: NS.apBioFail, icon: .warning) }
                if gate == .none { HintRow(text: NS.apNoGate, icon: .lock) } else { ClText(NS.fSndGate, Cl.Roles.caption, tone: .tertiary, align: .center).frame(maxWidth: .infinity) }
                ClButton(NS.fSndBtn, enabled: gate != .none && offer?.available == true && !s.biometricPending, loading: s.biometricPending, fullWidth: true, icon: .lock) { near.approve(transfer: true, attachments: attach) }
                ClButton(NS.notNow, variant: .ghost, enabled: !s.biometricPending, fullWidth: true) { near.deny() }
            }
            .padding(.horizontal, 20).padding(.vertical, 18)
        }
        .onAppear { gate = NearGate.mode() }
    }
}

/// Everything Near puts over the signed-in app that is not a pushed page: the own-device send sheet and the app-PIN gate. (Pushed pages are in `DeviceTrustHost`.)
struct NearSheetsModifier: ViewModifier {
    @ObservedObject private var near = Near.shared
    private struct PinBox: Identifiable { let id: String }
    func body(content: Content) -> some View {
        content
                .sheet(isPresented: Binding(get: { near.state.role == "own_sender" && near.state.phase == "awaiting_approval" }, set: { if !$0 && near.state.phase == "awaiting_approval" { near.deny() } })) {
                    ClPopupHost { NearOwnSenderSheet().clFitSheet() }.interactiveDismissDisabled(near.state.biometricPending)
                }
                // The app-PIN gate for an own-device send (the Add a device page hosts its own, for approvals).
                .sheet(item: Binding(get: { near.pinRequest.flatMap { _ in near.pageOpen ? nil : PinBox(id: near.pinRequest!) } }, set: { if $0 == nil, !near.pageOpen, let id = near.pinRequest { Task { @MainActor in await NearGate.pinAnswered(id: id, pin: nil) } } })) { b in
                    ClPopupHost { NearPinSheet(requestId: b.id).clFitSheet() }
                }
    }
}
extension View { func nearSheets() -> some View { modifier(NearSheetsModifier()) } }
