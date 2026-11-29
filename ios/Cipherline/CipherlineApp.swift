import SwiftUI
import UIKit

@main
struct CipherlineApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    init() {
        #if DEBUG
        DevFrameMeter.shared.startIfRequested()   // DEV: CL_DEV_FRAMELOG=<file> (Core/DevFrameMeter.swift)
        #endif
        CrashCapture.shared.install()   // ios-crash-capture: MetricKit + exception + Rust panic hooks, before anything else can crash
        Cl.registerFonts(); BackupTask.register()
        #if DEBUG
        ShareMixSelfTest.run() // DEV: SIMCTL_CHILD_CL_DEV_SHAREMIX_SELFTEST=1 (ShareMixing.swift)
        NseSelfTest.run() // DEV: SIMCTL_CHILD_CL_DEV_NSE_SELFTEST=1 runs the Notification Service Extension's code, then exits (NseSelfTest.swift)
        #endif
        // App themes: the stored theme is on screen from the very first frame (no flash of Dark). Not during the RN
        // migration, which opens the core off the main thread; AppRoot attaches once the engine is open.
        if !RnMigration.pending() { MainActor.assumeIsolated { AppThemes.shared.boot() } }
    }

    var body: some Scene {
        WindowGroup { AppThemeHost { RootView() } }   // app themes: light / dark appearance follows the theme
    }
}

/// Gallery first; the crypto self-test behind its button. The `-page buttons` launch argument
/// (`xcrun simctl launch <udid> <bundle-id> -page buttons`) opens a gallery page directly.
struct RootView: View {
    /// Reduce Motion: every transaction in the app drops its animation (state changes cut);
    /// the two time-driven loops (typing dots, presence ping) check the same flag themselves.
    @ClReduceMotion private var reduceMotion
    @State private var selfTest = UserDefaults.standard.string(forKey: "page") == "selftest"
    /// First launch after the React Native → native update: import RN's data behind a progress screen.
    @State private var migrating = RnMigration.pending()
    /// ACC-042: why the database could not be opened (nil = open). Computed here, before any screen touches the engine.
    @State private var storageProblem: StorageProblem? = RnMigration.pending() ? nil : { _ = Core.shared; return StorageGuard.problem }()
    private let reopened = NotificationCenter.default.publisher(for: .clStorageReopened)
    var body: some View {
        // (Pushed pages keep their short Reduce Motion crossfade — ClPageMotion.fade.)
        content.onReceive(reopened) { _ in storageProblem = StorageGuard.problem }.transaction { if reduceMotion, $0.animation != ClPageMotion.fade { $0.animation = nil } }
            .overlay(CaptureShield())
            .onAppear { SnapshotCover.shared.start() }
            .overlay(ScreenLockOverlay())   // last, so nothing draws over the lock screen
            .modifier(PresenceIdleModifier())
            .modifier(DeviceStorageSetupModifier())
            .background(SwipeCenterInstaller())
    }

    @ViewBuilder private var content: some View {
        if migrating {
            UpdatingView().task {
                await Task.detached(priority: .userInitiated) { _ = Core.shared }.value
                storageProblem = StorageGuard.problem
                migrating = false
            }
        } else if let problem = storageProblem {
            StorageProblemScreen(problem: problem, onRetry: { reopenStorage() }, onFresh: { StorageGuard.startFresh(); reopenStorage() })
        } else if selfTest {
            SelfTestView().overlay(alignment: .topLeading) {
                ClIconButton(icon: .back, label: "Back") { selfTest = false }.padding(.leading, 6)
            }
        } else if let g = shareGalleryScreen() {
            g   // DEV: share-redo screenshots (UI/ShareGallery.swift)
        } else if Core.demo, !DevHooks.args.contains("-home"), let c = Core.shared.engine.conversations().first(where: { $0.id == "demo-dm" }) ?? Core.shared.engine.conversations().first {
            ThreadView(conversation: c) {}
        } else if let n = nearGalleryScreen() {
            n
        } else if let g = discordGalleryScreen() {
            g
        } else if let g = roleIconsGalleryScreen() {
            g
        } else if let g = desktopGapsGalleryScreen() {
            g
        } else if let g = stickersGalleryScreen() {
            g
        } else if let page = UserDefaults.standard.string(forKey: "page") {
            GalleryView(initialPage: page) { selfTest = true }
        } else {
            ClientGateRoot { AppRoot().environment(\.avatars, Avatars.shared).modifier(A11yRoot()) }   // Settings → Accessibility, app-wide
        }
    }
}

extension RootView {
    private func reopenStorage() {
        let p = StorageGuard.retry()
        if p == nil { Core.shared.adoptOpenedEngine() }
        storageProblem = p
    }
}

struct SelfTestView: View {
    @State private var report: SelfTestReport?
    @State private var totalMs: Double = 0

    var body: some View {
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            VStack(alignment: .leading, spacing: 12) {
                Text("cipherline").font(.system(size: 32, weight: .heavy)).foregroundStyle(Cl.Colors.text)
                Text("native core \(coreVersion()) · crypto self-test").font(.system(size: 15)).foregroundStyle(Cl.Colors.muted)
                Spacer().frame(height: 8)
                if let r = report {
                    let allPass = r.failed == 0
                    Text(allPass ? "\(r.passed) of \(r.passed + r.failed) pass · byte-compatible with desktop" : "\(r.failed) FAILED")
                        .font(.system(size: 17, weight: .bold))
                        .foregroundStyle(allPass ? Cl.Colors.ok : Cl.Colors.flash)
                        .accessibilityIdentifier("selftest-summary")
                    Text(String(format: "total %.0f ms, including the call through the bindings", totalMs))
                        .font(.system(size: 13)).foregroundStyle(Cl.Colors.faint)
                    ScrollView {
                        VStack(spacing: 10) {
                            ForEach(r.cases, id: \.name) { c in
                                HStack(alignment: .top, spacing: 12) {
                                    Circle().fill(c.passed ? Cl.Colors.ok : Cl.Colors.flash).frame(width: 10, height: 10).padding(.top, 5)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(c.name).font(.system(size: 16, weight: .semibold)).foregroundStyle(Cl.Colors.text)
                                        Text(c.detail).font(.system(size: 14)).foregroundStyle(Cl.Colors.muted)
                                        Text("\(c.micros) µs").font(.system(size: 12)).foregroundStyle(Cl.Colors.faint)
                                    }
                                    Spacer(minLength: 0)
                                }
                                .padding(16)
                                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16))
                            }
                        }
                    }
                } else {
                    Text("Running…").font(.system(size: 15)).foregroundStyle(Cl.Colors.faint)
                }
                Spacer()
            }
            .padding(.horizontal, 20)
            .padding(.top, 24)
        }
        .task {
            // Off the main thread: the core never blocks the UI.
            let t0 = Date()
            let r = await Task.detached(priority: .userInitiated) { runCryptoSelfTest() }.value
            totalMs = Date().timeIntervalSince(t0) * 1000
            report = r
        }
    }
}


/// The app proper: sign-in until there is a session, then chats and threads.
struct AppRoot: View {
    @ObservedObject private var core = Core.shared
    @State private var signedIn = Core.shared.bootSignedIn || (Core.demo && DevHooks.args.contains("-home"))   // `-home` (dev, with -demo): the demo DB behind the real Home
    @State private var awaitsApproval = Core.shared.bootAwaitsApproval   // perf-a F2: read once in Core.init, no core call in an initializer
    @State private var endedNotice: String?
    /// perf-f: the open chat lives in `ThreadNav` (observed only by `ThreadPushHost`), not in this view's @State: setting it re-evaluated this whole
    /// root body, and with it `HomeView(...)` (fresh closures) and the chat list, inside the tap's frame.
    private var open: ConversationFfi? {
        get { ThreadNav.shared.open }
        nonmutating set { ThreadNav.shared.open = newValue }
    }
    /// smooth-ios: the open channel and Settings live in `ChannelOpen` / `SettingsOpen` (RootNav.swift), observed only by their push hosts: as
    /// `@State` here, every open and every swipe-back close re-evaluated this whole root body (and with it `HomeView(...)`) in the tap's frame /
    /// the first frame of the settle. Every existing `openChannel = …` / `settings = …` below is unchanged.
    private var openChannel: (ServerFfi, ChannelFfi)? {
        get { ChannelOpen.shared.open }
        nonmutating set { ChannelOpen.shared.open = newValue }
    }
    /// ux-polish (Android twin): a `#channel` link tapped inside a channel pushes the channel you were
    /// reading here, so Back returns to it instead of dropping to the server list.
    private var channelTrail: [(ServerFfi, ChannelFfi)] {
        get { ChannelOpen.shared.trail }
        nonmutating set { ChannelOpen.shared.trail = newValue }
    }
    private var settings: Bool {
        get { SettingsOpen.shared.shown }
        nonmutating set { SettingsOpen.shared.shown = newValue }
    }
    // Not observed here: the pager's position changes on every touch sample while paging, and observing it re-evaluated this whole
    // root body (every overlay and modifier below) per frame. HomeView's own small views observe it (PagerStrip / PagerTopBar / PagerPill).
    @State private var pager = HomePager()
    @ObservedObject private var push = Push.shared
    // smooth-ios: ProfileNav / SafetyNav / ServerPageNav / RootPageNav / ThemeLinks are observed by their push hosts (RootNav.swift), not here.
    private struct ProfileBox: Identifiable { let id: String }
    @ObservedObject private var chatNav = ChatNav.shared
    @ObservedObject private var inAppShare = InAppShare.shared   // share-redo: "Open in Cipherline" → the share sheet
    @Environment(\.scenePhase) private var scenePhase
    // The history offer after sign-in: starts the own-device LAN transfer (Near/HistoryOffer.swift). The retired server-relayed
    // history request has no prompt any more (the core ignores its events).
    @State private var historyOffer = false
    /// The history / backup offers have been looked up this session (until then the first-run gate counts them as pending).
    @State private var offersKnown = false
    @State private var whatsNewNotes: WhatsNew.Notes?   // ACC-098 (blind): first launch after an update
    @State private var backupOffer = false
    /// The first-run setup has been checked (and finished, if it was needed) this session.
    @State private var setupChecked = false
    @ObservedObject private var callMgr = CallManager.shared
    /// Android DeviceSetupGate: the first-run storage question goes before the history / backup offers.
    @ObservedObject private var deviceSetup = DeviceSetupGate.shared
    @ObservedObject private var firstRun = FirstRunGate.shared
    private struct FirstRunInputs: Equatable { let signedIn, setupChecked, storagePending, historyOffer, backupOffer: Bool }
    private func feedFirstRun() {
        guard signedIn else { return }
        firstRun.update(onboardingDone: setupChecked, storagePending: deviceSetup.pending,
                        historyOffer: historyOffer || !offersKnown, backupOffer: backupOffer && core.engine.backupOfferNeeded())
    }
    /// Flag on: a recovery wait / an unapproved device holds tokens while it is still on the recovery screens: no first-run sheets over them.
    private var nearHold: Bool { Near.enabled && awaitsApproval }
    private var callBarShown: Bool { if case .inCall = callMgr.state { return callMgr.minimized }; return false }


    /// A deep link / universal link. Signed in, a friend's profile-share link (…/ref/<code>) opens that person's profile (FriendLink);
    /// signed out it is carried to sign-up exactly as before; an invite is unchanged.
    private func handleLink(_ url: String) {
        if signedIn, let code = FriendLink.codeOf(url) { FriendLink.handle(code: code); return }
        Attribution.shared.fromLink(url, signedIn: signedIn) { chatNav.invite = $0 }
    }

    var body: some View {
        Group {
            if !signedIn {
                AuthFlowView(notice: endedNotice) { endedNotice = nil; signedIn = true }
            } else if awaitsApproval && Near.enabled {
                // Proximity sign-in (flag on): a stored recovery wait (or an unapproved device) resumes on the recovery screens.
                RecoveryResumeView(onApproved: { awaitsApproval = false }, onSignOut: { awaitsApproval = false; signedIn = false })
            } else if awaitsApproval {
                DeviceApprovalPendingView(onApproved: { awaitsApproval = false }, onSignOut: { Task { await core.signOutClearingVoip() } })
            } else {
              DeviceTrustHost {
                // Every full-screen page slides in over the one below and swipes back (PageStack.swift).
                HomeView(pager: pager, onOpenChannel: { s, c in if c.kind == "text" { openChannel = (s, c) } else { ServerCallNav.shared.open(serverId: s.serverId, channel: c) } }, onOpenSettings: { settings = true }) { /* last resort: touch-down / idle warm already ran in Home; a repeat call coalesces */ ThreadPrefetch.warm(conversationId: $0.id); open = $0 }
                    // smooth-ios: each root page is presented by its own host (RootNav.swift), in the same order (= the same z-order) as before.
                    .modifier(SettingsPushHost())
                    .modifier(ChannelPushHost())
                    .modifier(ServerPagesPushHost())
                    .modifier(ThreadPushHost())
                    .modifier(SafetyPushHost())
                    .modifier(ProfilePushHost())
                    // ui-3 #12: hold a person in a server → member card / role list.
                    .modifier(MemberCardNavHost())
                    .modifier(RootPagesPushHost())
                    .modifier(ThemeLinkPushHost())
                    // The minimised call card sits under the status bar: pages start below it.
                    .safeAreaInset(edge: .top, spacing: 0) { if callBarShown { Color.clear.frame(height: 64) } }
              }
              // Proximity sign-in (flag on; both are inert with it off): recovery alerts from the other devices, and the
              // "Add a way back into your account" prompt once the first-run sheets are done.
              .modifier(RecoveryAlertsHost())
              .modifier(FactorPromptHost(active: setupChecked && !deviceSetup.pending))
            }
        }
        .onAppear { if signedIn { core.start(); push.syncToken(); Near.shared.setUp() } else { devSignIn() } }
        .onChange(of: signedIn) { now in if now { core.start(); push.syncToken(); Near.shared.setUp() }; A11yStore.shared.reload(); if now { EmbedPrefs.shared.reload() } }
        // Proximity sign-in's approve-only banner: "Restore a backup" opens Settings › Storage.
        .onReceive(Near.shared.$openStorage) { if $0 { settings = true } }
        #if DEBUG
        .onReceive(NotificationCenter.default.publisher(for: DevFrameMeter.openSettings)) { _ in settings = true }   // smooth-ios: scripted measurement
        #endif
        .background { if signedIn { BetaDiagnosticsHost() } }   // diagnostics lane: closed-beta reports + post-call rating card
        .overlay { if signedIn { CrashPromptHost() } }   // ios-crash-capture: "Cipherline closed unexpectedly" card / quiet auto-send
        .task(id: signedIn) {
            if signedIn {
                whatsNewNotes = WhatsNew.autoNotes()
                historyOffer = await core.engine.historyPromptNeeded()
                #if DEBUG
                if DevHooks.env["CL_DEV_SKIP_STORAGE"] != nil { historyOffer = false } // DEV only: unattended simulator runs
                #endif
                backupOffer = core.engine.backupOfferNeeded()
                offersKnown = true
            } else { historyOffer = false; backupOffer = false; offersKnown = false }
            await devOpen()
            await devMissedFeed()
        }
        .sheet(item: $whatsNewNotes) { n in ClPopupHost { WhatsNewSheet(notes: n) { whatsNewNotes = nil }.presentationDetents([.medium, .large]) } }
        .onReceive(core.events) { e in
            switch e {
            case let .sessionEnded(reason): if reason == "Your account was deleted." { DispatchQueue.global(qos: .utility).async { AccountSwitchLocal.wipe() } }   /* security-3 P-08: the core erased its store; scrub the platform leftovers too */; if ScreenLock.shared.signingOut { ScreenLock.shared.signedOut() }; if signedIn { endedNotice = sessionEndedNotice(reason); ReviewPrompt.noteError() }; signedIn = false; HomeListModel.shared.reset(); settings = false; open = nil; openChannel = nil; push.signedOut()
            // Arrived over the socket: notify (or, with the app open, just mark them seen).
            case .messagesChanged: if signedIn { push.onForegroundMessages(); push.scheduleBadge() }
            // Unread counts moved (read here or on another device, a server channel read, a chat left or muted): the icon follows.
            case .serversChanged: if signedIn { push.scheduleBadge() }
            // Someone may have a new profile picture.
            case .friendsChanged:
                Avatars.shared.invalidate(); Task { await AvatarDecorStore.shared.refreshFriends() }
                // ACC-060 (blind): friend request / friend accepted (my outgoing request) cues.
                // A new request / an accepted one: banner (Android postFriendRequests twin).
                if signedIn { Task { await push.postFriendNotices() } }
                if signedIn, let f = core.engine.friends() {
                    let cur = (f.incoming.count, f.accepted.count, f.outgoing.count)
                    if let p = SoundCounts.friends {
                        if cur.0 > p.0 { CallSounds.play(.friendRequest) } else if cur.1 > p.1 && cur.2 < p.2 { CallSounds.play(.friendAccepted) }
                    }
                    SoundCounts.friends = cur
                }
            case .conversationsChanged:
                if signedIn { push.scheduleBadge() }
                // conv-state: the chat on screen was left / removed on ANOTHER device of this account: close it.
                if signedIn, let shown = open, shown.kind != "channel", !core.engine.conversationExists(conversationId: shown.id) { open = nil; InAppBanner.shared.clear(shown.id) }
                // "Beacon": a group appeared that I did not just create.
                if signedIn {
                    let ids = Set(core.engine.groupConversationIds())   // perf-1: one statement, not the whole conversation list on the main thread per event
                    if let prev = SoundCounts.groups, !ids.subtracting(prev).isEmpty, Date().timeIntervalSince(SoundCounts.mineAt) > 8 { CallSounds.play(.invite) }
                    SoundCounts.groups = ids
                }
            case let .live(name, dataJson): AvatarDecorStore.shared.onLive(name, dataJson)
            default: break
            }
        }
        // Foreground ⇄ background: the server stops counting a backgrounded phone's socket as
        // "looking at it" (`active:false` on the heartbeat) and wakes it by push instead.
        .onChange(of: scenePhase) { p in
            push.foreground = p == .active
            // 0xdead10cc: the database's access state follows the UIKit lifecycle (DbSuspension.launch), not this callback.
            if p == .background { _ = CallSounds.dnd } // dnd-call-sound: refreshes DndFlag (own status from another device, the manual switch) for the next CallKit ring
            if p == .background { ShareStore.sweepStale(); Near.shared.onBackground() }   // L-10; proximity sign-in's Bluetooth is foreground-only
            guard signedIn else { return }
            if p == .active { ShareStore.sweepOutbox(core.engine) }   // A13
            core.engine.setAttention(active: p == .active)
            if p == .active { core.releaseHeldConnection(); push.scheduleBadge(force: true); core.engine.nudge(); push.syncToken(); BannerModel.shared.kickOnResume(); ReviewPrompt.noteOpen() }   // rate-the-app: today counts as an open day
        }
        .sheet(isPresented: Binding(get: { signedIn && !nearHold && setupChecked && !deviceSetup.pending && historyOffer }, set: { if !$0 { historyOffer = false } })) { ClPopupHost {
            HistoryOfferSheet { historyOffer = false }.clFitSheet()
        } }
        // After the first-run onboarding (Android: the offer comes up over Home, never over a setup step).
        .sheet(isPresented: Binding(get: { signedIn && !nearHold && setupChecked && !deviceSetup.pending && backupOffer && !historyOffer && core.engine.backupOfferNeeded() }, set: { if !$0 { backupOffer = false } })) { ClPopupHost {
            BackupOfferSheet { backupOffer = false }.clFitSheet()
        } }
        // "Go to Server" on an invite card: leave the thread, land on that server in the Servers tab.
        .onReceive(chatNav.$openServer) { id in
            guard let id else { return }
            chatNav.openServer = nil; chatNav.invite = nil
            try? core.engine.setSetting(key: "servers.last_selected", value: id)
            settings = false; open = nil; openChannel = nil
            pager.jump(to: navPages.firstIndex { $0.id == "servers" } ?? 0)
        }
        // A link to a Cipherline invite inside a message opens the invite flow in-app.
        .sheet(item: Binding(get: { signedIn ? chatNav.invite.map(ProfileBox.init) : nil }, set: { chatNav.invite = $0?.id })) { box in ClPopupHost {
            InviteSheet(code: box.id) { if Attribution.shared.pendingInvite == box.id { Attribution.shared.clearInvite() }; chatNav.invite = nil }
        } }
        .alert("Friend link", isPresented: Binding(get: { signedIn && chatNav.notice != nil }, set: { if !$0 { chatNav.notice = nil } })) { Button("OK", role: .cancel) {} } message: { Text(chatNav.notice ?? "") }
        // Another app's "Open in Cipherline": pick the chat the files go into.
        .onOpenURL { url in
            if ThemeLinks.shared.open(url.absoluteString) { return }   // app themes: parked until signed in (memory only)
            // share-redo: a file another app opened in Cipherline goes into the same share sheet as the Share Extension's.
            if url.isFileURL { InAppShare.shared.offer(url) }
            // "Open chat" from the Share Extension: only a token the extension wrote a moment ago opens anything.
            else if url.scheme == ShareStore.scheme { if let id = ShareStore.consumeOpen(url) { push.openRequest = id } }
            // An invite deep link (cipherline://invite/<code>, or https://cipherline.chat/invite/<code> once the
            // website serves the apple-app-site-association file): the invite preview, join on tap.
            // Referral (cipherline://ref/<code>, https://cipherline.chat/ref/<code>) → carried to sign-up;
            // invite → the preview when signed in, else carried until the account is ready.
            else { handleLink(url.absoluteString) }
        }
        // Universal links (https://cipherline.chat/invite|ref/…): SwiftUI normally hands these to onOpenURL too, but a cold launch from
        // Safari/Messages delivers an NSUserActivity — handle it explicitly (same untrusted-input parse, Core's strict host/charset check).
        .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
            guard let url = activity.webpageURL else { return }
            if ThemeLinks.shared.open(url.absoluteString) { return }   // https://cipherline.chat/theme#… (needs AASA /theme)
            handleLink(url.absoluteString)
        }
        // ios-call-pass: the system call screen's "Video" button relaunches the app with one of these (CallKitBridge supportsVideo).
        .onContinueUserActivity("INStartCallIntent") { _ in CallManager.shared.systemVideoButton() }
        .onContinueUserActivity("INStartVideoCallIntent") { _ in CallManager.shared.systemVideoButton() }
        .onChange(of: signedIn) { now in if !now { setupChecked = false; OnboardingGate.shared.resolved = false; OnboardingGate.shared.active = false; firstRun.signedOut(); ShareSuggestions.clear() } }
        // ios-verify-fixes #6: one first-run surface at a time (FirstRunPlan). Feed the gate; each new step re-asks the
        // notification question (it only goes up on its own step, with no sheet over the app).
        .onAppear { feedFirstRun() }
        .onChange(of: FirstRunInputs(signedIn: signedIn, setupChecked: setupChecked, storagePending: deviceSetup.pending, historyOffer: historyOffer || !offersKnown, backupOffer: backupOffer)) { _ in feedFirstRun() }
        .onChange(of: firstRun.step) { _ in if signedIn { push.syncToken() } }
        // The first-run setup over the app; then a carried server invite's join prompt.
        .overlay { if signedIn && !nearHold && !setupChecked { OnboardingHost { setupChecked = true; if let c = Attribution.shared.pendingInvite { chatNav.invite = c } } } }
        .sheet(isPresented: Binding(get: { signedIn && inAppShare.model != nil }, set: { if !$0 { inAppShare.close() } })) {
            if let m = inAppShare.model {
                ShareSheetView(m: m)
                    .onReceive(Core.shared.events) { e in if case let .media(id, _, _, p) = e { m.progress(messageId: id, p) } }
                    .interactiveDismissDisabled(m.busy)
            }
        }
        // Calls: incoming ring, "Securing call…", the call page — over everything.
        .overlay { if signedIn { CallOverlay() } }
        .overlay { if signedIn { DiscordNoticeHost() } }   // discord-claims: "your Discord link was moved" + the claim notices
        .overlay { if signedIn { InAppBannerHost() } }   // conv-state: in-app banner for another chat while the app is open
        // app themes: the safe "Previewing <name>" bar lives in its own window above everything (UI/AppThemes.swift ThemePreviewOverlay).
        .onAppear { AppThemes.shared.attach() }
        .onChange(of: signedIn) { _ in AppThemes.shared.refresh() }
        .overlay { if signedIn { CallRejoinBanner().task { CallRejoin.shared.check() } } } // calls-os hook
        .onAppear { if signedIn { CallManager.shared.start() } }
        .onChange(of: signedIn) { now in if now { CallManager.shared.start() } }
        // A tapped notification opens its conversation.
        .onReceive(push.$openRequest) { id in
            guard let id, signedIn else { return }
            // Reset on the next turn: writing the publisher we are receiving from, inside the update, was a
            // "Publishing changes from within view updates" runtime fault (ios-polish perf pass).
            DispatchQueue.main.async { if push.openRequest == id { push.openRequest = nil } }
            // A friend-request / friend-accepted banner: land on the Friends page.
            if id == Push.openFriends {
                settings = false; open = nil; openChannel = nil
                pager.jump(to: navPages.firstIndex { $0.id == "friends" } ?? 0)
                return
            }
            if let c = core.engine.conversation(conversationId: id) { settings = false; openChannel = nil; open = c; return }
            // A server channel (a `#channel` pill / banner): Calls & voice open the call UI, text the thread.
            // nav-ios: the channel is looked up off the main thread (it read every server's whole layout on the main thread in the tap's
            // frame); a newer request that lands meanwhile wins.
            ChannelLookup.seq &+= 1
            let seq = ChannelLookup.seq, engine = core.engine
            Task { @MainActor in
                let found = await engineIO { () -> ChannelLookup.Hit? in
                    let servers = engine.servers() ?? []
                    // notif-back: the server the Servers tab shows now (saved selection, else the first), read here off the main thread.
                    let selected = engine.setting(key: lastServerKey).flatMap { $0.isEmpty ? nil : $0 } ?? servers.first?.serverId
                    return servers.lazy.compactMap { s in engine.serverLayout(serverId: s.serverId)?.channels.first(where: { $0.channelId == id }).map { ChannelLookup.Hit(server: s, channel: $0, selectedServerId: selected) } }.first
                }
                guard seq == ChannelLookup.seq, let found else { return }
                openFoundChannel(id, (found.server, found.channel), selectedServerId: found.selectedServerId)
            }
        }
    }

    /// The `#channel` / banner open once its server is known (was inline in the open-request handler).
    private func openFoundChannel(_ id: String, _ hit: (ServerFfi, ChannelFfi), selectedServerId: String?) {
            do {
                if hit.1.kind == "text" {
                    // ui-3 #17: a `#channel` LINK replaces the open channel — Back lands on that server's channel list
                    // (selected on the Servers tab); a banner still stacks.
                    let viaLink = ChannelNav.lastTapped == id
                    if viaLink { ChannelNav.lastTapped = nil }
                    // notif-back: Back must land on THIS channel's server list (decision: ChannelOpenPlan; a state write, no extra animation).
                    let plan = ChannelOpenPlan.plan(fromChannelId: openChannel?.1.channelId, targetChannelId: hit.1.channelId, conversationOpen: open != nil, settingsOpen: settings, viaLink: viaLink, selectedServerId: selectedServerId, targetServerId: hit.0.serverId)
                    if plan.stack, let from = openChannel { channelTrail.append(from) }
                    if plan.selectServer {
                        ServerOpenMemo.writeSetting(lastServerKey, hit.0.serverId)
                        ChatNav.shared.selectServer = hit.0.serverId
                    }
                    if plan.jumpToServers { pager.jump(to: navPages.firstIndex { $0.id == "servers" } ?? 0) }
                    settings = false; open = nil; openChannel = hit
                } else { ServerCallNav.shared.open(serverId: hit.0.serverId, channel: hit.1) }
            }
    }

    /// DEV ONLY (compiled out of Release): `SIMCTL_CHILD_CL_DEV_MISSED_JSON='[{"session_id":..,"conversation_id":..,"at":<ms>}]'` hands the phone the JSON
    /// `GET /v1/calls/missed` would answer, then posts what the core says to announce. Needs a core built with `CL_CARGO_FEATURES=dev-missed-feed`.
    private func devMissedFeed() async {
        #if DEBUG
        guard signedIn, let json = DevHooks.env["CL_DEV_MISSED_JSON"] else { return }
        // `CL_DEV_MISSED_DELAY=<seconds>`: wait first, so the app can be sent to the background (a foreground app shows an in-app banner, not a notification).
        if let d = DevHooks.env["CL_DEV_MISSED_DELAY"], let secs = Double(d), secs > 0 { try? await Task.sleep(nanoseconds: UInt64(secs * 1_000_000_000)) }
        // `CL_DEV_MISSED_PREVIEW=hidden|full` / `CL_DEV_MISSED_MUTE=<conversation id>`: put the phone in the state a case needs (hidden previews, a muted chat).
        if let p = DevHooks.env["CL_DEV_MISSED_PREVIEW"] { try? core.engine.setSetting(key: "notif.show_preview", value: p) }
        if let m = DevHooks.env["CL_DEV_MISSED_MUTE"] { try? core.engine.setChatNotifMode(conversationId: m, mode: "none") }
        try? core.engine.setSetting(key: "dev.missed_calls_json", value: json)
        // `CL_DEV_MISSED_NOPOST=1`: only stage the records; a silent `{t:wake}` push (`simctl push`) then runs the real wake path (a backgrounded app is suspended, a delay cannot run).
        if DevHooks.env["CL_DEV_MISSED_NOPOST"] != nil { return }
        await Push.shared.postMissedCalls()
        #endif
    }

    /// DEV ONLY: `SIMCTL_CHILD_CL_DEV_OPEN=<conversation id>` opens that thread once it syncs.
    private func devOpen() async {
        #if DEBUG
        if signedIn, let spec = DevHooks.env["CL_DEV_CHANNEL"], case let parts = spec.split(separator: ":"), parts.count == 2 {
            let (sid, cid) = (String(parts[0]), String(parts[1]))
            for _ in 0..<30 {
                if let sv = (try? await core.engine.refreshServers())?.first(where: { $0.serverId == sid }),
                   let ch = (try? await core.engine.refreshServerLayout(serverId: sid))?.channels.first(where: { $0.channelId == cid }) {
                    openChannel = (sv, ch)
                    // `CL_DEV_OPENREQ=<channel id>:<seconds>`: then, after that wait, open another channel the way a tapped in-app banner /
                    // notification does (`push.openRequest`), so it stacks over this one (the channel trail; ChannelTrailTests).
                    if let req = DevHooks.env["CL_DEV_OPENREQ"]?.split(separator: ":"), let other = req.first {
                        let secs = req.count > 1 ? Double(req[1]) ?? 3 : 3
                        try? await Task.sleep(nanoseconds: UInt64(secs * 1_000_000_000))
                        push.openRequest = String(other)
                    }
                    return
                }
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
        // `CL_DEV_NOTIF=<channel or conversation id>:<seconds>` (notif-back): after the wait, do what a tapped notification does (push.openRequest).
        if signedIn, let spec = DevHooks.env["CL_DEV_NOTIF"]?.split(separator: ":"), let target = spec.first {
            let secs = spec.count > 1 ? Double(spec[1]) ?? 3 : 3
            try? await Task.sleep(nanoseconds: UInt64(secs * 1_000_000_000))
            push.openRequest = String(target)
            return
        }
        guard signedIn, open == nil, let id = DevHooks.env["CL_DEV_OPEN"] else { return }
        for _ in 0..<30 {
            if let c = core.engine.conversations().first(where: { $0.id == id }) { open = c; return }
            try? await Task.sleep(nanoseconds: 1_000_000_000)
        }
            #endif
    }

    /// DEV ONLY (dev endpoints, phase 6 removes it): unattended simulator runs sign in from launch
    /// environment — `SIMCTL_CHILD_CL_DEV_EMAIL` / `_PASSWORD`, and the 2FA code polled from
    /// `_CODE_FILE` — because XCUITest is unavailable on the build Mac.
    private func devSignIn() {
        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        guard let email = env["CL_DEV_EMAIL"], let pw = env["CL_DEV_PASSWORD"] else { return }
        Task {
            guard let outcome = try? await core.engine.signIn(identifier: email, password: pw) else { return }
            if case let .twoFactorRequired(_, token) = outcome, let path = env["CL_DEV_CODE_FILE"] {
                for _ in 0..<120 {
                    if let code = try? String(contentsOfFile: path, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines), code.count == 6 {
                        if (try? await core.engine.completeTwoFactor(pendingToken: token, code: code, isBackupCode: false)) != nil { signedIn = true }
                        return
                    }
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                }
            } else if case .signedIn = outcome { signedIn = true }
        }
        #endif
    }
}


/// Privacy → "Hide from screenshots & recordings": blanks the app while the screen is recorded or
/// mirrored and whenever it isn't active (so the app switcher snapshot is blank too).
struct CaptureShield: View {
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var s = SettingStore.shared
    @ObservedObject private var lock = ScreenLock.shared
    @State private var captured = UIScreen.main.isCaptured
    var body: some View {
        Group { if SwitcherCoverPlan.overlayNeeded(shield: s.raw(screenCaptureKey) == "true", screenLockOn: lock.settings.enabled, captured: captured, active: phase == .active) { Cl.Colors.abyss.ignoresSafeArea() } }
            .allowsHitTesting(false)
            .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in captured = UIScreen.main.isCaptured }
    }
}

/// Item 163 + B5: the SwiftUI overlay above sits INSIDE the root view, so a sheet / full-screen cover presented over it still shows in the app-switcher
/// snapshot. With the shield OR Screen Lock on (`SwitcherCoverPlan`), a top-level window covers everything the moment the app resigns active (before iOS
/// takes its snapshot) and goes away when it becomes active again.
final class SnapshotCover {
    static let shared = SnapshotCover()
    private var window: UIWindow?
    private var started = false
    func start() {
        guard !started else { return }
        started = true
        NotificationCenter.default.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { [weak self] _ in self?.show() }
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in self?.hide() }
    }
    private func show() {
        guard window == nil, SwitcherCoverPlan.windowNeeded(shield: SettingStore.shared.raw(screenCaptureKey) == "true", screenLockOn: ScreenLock.shared.settings.enabled),
              let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
        let w = UIWindow(windowScene: scene)
        w.windowLevel = .alert + 2
        w.backgroundColor = UIColor(Cl.Colors.abyss)   // opaque from the first instant, before the hosting view has drawn
        let host = UIHostingController(rootView: Cl.Colors.abyss.ignoresSafeArea())
        host.view.backgroundColor = .clear
        w.rootViewController = host
        w.isHidden = false
        w.layoutIfNeeded()   // laid out now: the snapshot is taken right after this notification returns
        window = w
    }
    private func hide() { window?.isHidden = true; window = nil }
}

/// ACC-060 (blind): previous friend/group snapshots for the in-app cues. `mineAt` is set by the New Group flow.
@MainActor enum SoundCounts { static var friends: (Int, Int, Int)?; static var groups: Set<String>?; static var mineAt = Date.distantPast }

/// DEBUG only: `-page desktopgaps -screen <name>` opens the slowmode / 18+ / gradient gallery (UI/DesktopGapsGallery.swift); nil in Release.
private func desktopGapsGalleryScreen() -> AnyView? {
    #if DEBUG
    guard UserDefaults.standard.string(forKey: "page") == "desktopgaps" else { return nil }
    return AnyView(DesktopGapsGalleryView(screen: UserDefaults.standard.string(forKey: "screen") ?? "thread"))
    #else
    return nil
    #endif
}

/// DEBUG only: `-page roleicons -screen <name>` opens the role-icons gallery (UI/RoleIconsGallery.swift); nil in Release.
private func roleIconsGalleryScreen() -> AnyView? {
    #if DEBUG
    guard UserDefaults.standard.string(forKey: "page") == "roleicons" else { return nil }
    return AnyView(RoleIconsGalleryView(screen: UserDefaults.standard.string(forKey: "screen") ?? "members"))
    #else
    return nil
    #endif
}

/// DEBUG only: `-page stickers -screen <name>` opens the sticker gallery (UI/StickersGallery.swift); nil in Release.
private func stickersGalleryScreen() -> AnyView? {
    #if DEBUG
    guard UserDefaults.standard.string(forKey: "page") == "stickers" else { return nil }
    return AnyView(StickersGalleryView(screen: UserDefaults.standard.string(forKey: "screen") ?? "rows"))
    #else
    return nil
    #endif
}

/// DEBUG only: `-page discord -screen <name>` opens the Discord-claims gallery (UI/DiscordClaims.swift); nil in Release.
private func discordGalleryScreen() -> AnyView? {
    #if DEBUG
    guard UserDefaults.standard.string(forKey: "page") == "discord" else { return nil }
    return AnyView(DiscordGalleryView(screen: UserDefaults.standard.string(forKey: "screen") ?? "rows"))
    #else
    return nil
    #endif
}

/// nav-ios: the off-main `#channel` / banner lookup in AppRoot's open-request handler.
enum ChannelLookup {
    struct Hit: Sendable { let server: ServerFfi; let channel: ChannelFfi; var selectedServerId: String? = nil }
    @MainActor static var seq = 0
}
