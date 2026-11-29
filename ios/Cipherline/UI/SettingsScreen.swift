import SwiftUI
import UIKit
import AVFoundation

// Desktop SettingsScreen.tsx — the twin of Android ui/SettingsScreen.kt: the same panes in the same
// order, titles, descriptions, cards, rows, copy, choices, defaults and pref keys. Left out only what
// can't exist on a phone: Keybinds, Game Activity, Startup & window, capture-method rows.

enum SettingsPane: String, CaseIterable, Identifiable {
    case profile, activityStyle, appearance, accessibility, devices, voice, notifications, privacy, storage, billing, advanced, danger
    var id: String { rawValue }
    /// Title and icon. No description line (settings-clean: the title carries the meaning).
    var meta: (String, ClIcon) {
        switch self {
        case .profile: return ("Profile", .you)
        case .activityStyle: return ("Activity & Style", .star)
        case .appearance: return ("Appearance", .eye)
        case .accessibility: return ("Accessibility", .a11y)
        case .devices: return ("Security & devices", .shield)
        case .voice: return ("Voice & Video", .mic)
        case .notifications: return ("Notifications", .bell)
        case .privacy: return ("Privacy & Safety", .lock)
        case .storage: return ("Storage", .storage)
        case .billing: return ("Subscription", .billing)
        case .advanced: return ("Advanced", .wrench)
        case .danger: return ("Danger Zone", .warning)
        }
    }
    /// Desktop DepthGauge: which depth zone the pane sits in (Surface / Twilight / Midnight / The Abyss).
    var zone: SeaZone {
        switch self {
        case .profile, .activityStyle, .appearance, .accessibility: return .surface
        case .devices, .voice, .notifications: return .twilight
        case .privacy, .storage, .billing: return .midnight
        case .advanced, .danger: return .abyss
        }
    }
}

/// The settings page header: transparent over the water column, title + the zone's depth readout
/// (desktop `.sd-depth`, counting up to the pane's depth in 620 ms; instant under Reduce Motion).
struct SettingsTopBar: View {
    let title: String
    var zone: SeaZone? = nil
    let onBack: () -> Void
    @ClReduceMotion private var reduce
    @State private var shown = 0
    var body: some View {
        HStack(spacing: 10) {
            ClIconButton(icon: .back, label: "Back", action: onBack)
            VStack(alignment: .leading, spacing: 0) {
                ClText(title, Cl.Roles.topBarTitle, lines: 1).accessibilityAddTraits(.isHeader)
                if let zone {
                    Text("\(zone.label.uppercased()) · \(shown == 0 ? "0" : "−\(shown.formatted())") m")
                        .font(.custom("JetBrainsMono-Regular", fixedSize: 11)).tracking(0.6)
                        .foregroundStyle(zone == .abyss ? Cl.Colors.flashText : Cl.Colors.lumeText)   // app themes: readable on light grounds
                        .accessibilityLabel("\(zone.label), \(zone.depth) metres")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.leading, 6).padding(.trailing, 8).padding(.vertical, 10)
        .frame(minHeight: Cl.Geometry.TopBar.minHeight)
        .task(id: zone) {
            guard let zone else { return }
            if reduce || zone.depth == 0 { shown = zone.depth; return }
            let start = Date()
            while true {
                let t = min(1, Date().timeIntervalSince(start) / 0.62)
                shown = Int((1 - pow(1 - t, 3)) * Double(zone.depth))
                if t >= 1 { break }
                try? await Task.sleep(nanoseconds: 16_000_000)
            }
        }
    }
}

// ── The settings store (core `setting:<key>`) ────────────────────────────────────────────────────

final class SettingStore: ObservableObject {
    static let shared = SettingStore()
    func raw(_ k: String) -> String? { Core.shared.engine.setting(key: k) }
    /// A14: true when the store accepted the write.
    @discardableResult func set(_ k: String, _ v: String?) -> Bool { let ok = (try? Core.shared.engine.setSetting(key: k, value: v)) != nil; objectWillChange.send(); return ok }
    func bool(_ k: String, _ d: Bool) -> Binding<Bool> { Binding(get: { self.raw(k).flatMap { Bool($0) } ?? d }, set: { self.set(k, String($0)) }) }
    func str(_ k: String, _ d: String) -> Binding<String> { Binding(get: { self.raw(k) ?? d }, set: { self.set(k, $0) }) }
    func num(_ k: String, _ d: Double) -> Binding<Double> { Binding(get: { self.raw(k).flatMap { Double($0) } ?? d }, set: { self.set(k, String($0)) }) }
}

/// Privacy → "Hide from screenshots & recordings" (read by RootView's capture shield).
let screenCaptureKey = "privacy.screen_capture_protection"

/// An authenticated JSON call; a non-object reply reads as `[:]`.
func apiObj(_ method: String, _ path: String, _ body: [String: Any]? = nil) async throws -> [String: Any] {
    let b = try body.map { String(decoding: try JSONSerialization.data(withJSONObject: $0), as: UTF8.self) }
    let s = try await Core.shared.engine.apiJson(method: method, path: path, bodyJson: b)
    return (try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any]) ?? [:]
}

/// Basics has an explicit Save; this says whether it holds edits (SOC-008).
final class ProfileDirty: ObservableObject { static let shared = ProfileDirty(); @Published var dirty = false }

/// Desktop `formatCooldownRemaining`: `5 h`, `45 min`, rounded UP so the hint never promises a change earlier than the server accepts it.
func cooldownLabel(_ ms: Double) -> String { let min = max(1, Int((ms / 60_000).rounded(.up))); return min < 60 ? "\(min) min" : "\(Int((ms / 3_600_000).rounded(.up))) h" }

let bioMax = 160
private let bioPlaceholders = ["Tell us a little about yourself…", "160 characters of plausible deniability.", "Keep it cryptic.", "The bio is optional. The mystery is free."]
private let bioHint = bioPlaceholders.randomElement() ?? bioPlaceholders[0]

func openURL(_ s: String) { if let u = URL(string: s) { UIApplication.shared.open(u) } }

struct SettingsView: View {
    let onClose: () -> Void
    /// DEV: `SIMCTL_CHILD_CL_DEV_SETTINGS=<pane>` (e.g. notifications) opens on that pane.
    @State private var pane: SettingsPane? = DevHooks.env["CL_DEV_SETTINGS"].flatMap(SettingsPane.init(rawValue:))
    @State private var confirmSignOut = false
    // SOC-008 (desktop `useUnsavedChangesGuard`): leaving Profile with unsaved Basics edits asks first (swipe-back is off while dirty).
    @ObservedObject private var dirty = ProfileDirty.shared
    @State private var confirmDiscard = false
    @State private var deviceCount: Int? = nil
    @State private var searchQuery = ""
    @State private var scanning = false
    @ObservedObject private var near = Near.shared   // proximity sign-in: "Restore a backup" lands on Storage

    var body: some View {
        VStack(spacing: 0) {
            SettingsTopBar(title: "Settings", onBack: onClose)
            ScrollView {
                VStack(spacing: 0) {
                    // profile-polish A1: you + your status, and the one QR scanner, at the very top.
                    SettingsYouBlock(onScan: { scanning = true }).padding(.horizontal, 0).padding(.top, 6)
                    ClInput(text: $searchQuery, placeholder: "Search settings").padding(.horizontal, 0).padding(.vertical, 6)
                    if !searchQuery.trimmingCharacters(in: .whitespaces).isEmpty {
                        SettingsSearchResults(query: searchQuery) { pane = $0 }
                    } else {
                        // Desktop DepthGauge: the panes in their four depth zones, one card per zone.
                        ForEach(Array(SeaZone.allCases.enumerated()), id: \.offset) { zi, z in
                            HStack {
                                ClText(z.label, Cl.Roles.sectionLabel, tone: z == .abyss ? .careful : .secondary, uppercase: true)
                                Spacer()
                                Text(z.depth == 0 ? "0 m" : "−\(z.depth.formatted()) m").font(.custom("JetBrainsMono-Regular", fixedSize: 10.5))
                                    .foregroundStyle(z == .abyss ? Cl.Colors.flash.opacity(0.8) : Cl.Colors.lume.opacity(0.8))
                            }
                            .padding(.horizontal, 10).padding(.top, zi == 0 ? 8 : 18).padding(.bottom, 6)
                            .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                            VStack(spacing: 0) {
                                let panes = SettingsPane.allCases.filter { $0.zone == z }
                                ForEach(Array(panes.enumerated()), id: \.element) { i, e in
                                    if i > 0 { sdHairline.frame(height: 1).padding(.leading, 64) }
                                    Button { pane = e } label: {
                                        HStack(spacing: 14) {
                                            SdTile(icon: e.meta.1, tone: e == .danger ? .flash : .lume)
                                            ClText(e.meta.0, Cl.Roles.rowTitle, tone: e == .danger ? .careful : .body).frame(maxWidth: .infinity, alignment: .leading)
                                            ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint)
                                        }
                                        .padding(.horizontal, 14).frame(minHeight: 56).contentShape(Rectangle())
                                    }
                                    .buttonStyle(SdPressStyle())
                                }
                            }
                            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(z == .abyss ? Cl.Colors.flash.opacity(0.25) : Cl.Colors.border, lineWidth: 1))
                            .sdEnter(zi, step: 0.045)
                        }
                        // UT-N: sign out only lived inside Danger Zone; a plain row at the end of the list.
                        Button { confirmSignOut = true } label: {
                            HStack(spacing: 14) {
                                SdTile(icon: .signOut, tone: .dim)
                                ClText("Sign out", Cl.Roles.rowTitle, tone: .body).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.horizontal, 14).frame(minHeight: 56).contentShape(Rectangle())
                        }
                        .buttonStyle(SdPressStyle())
                        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                        .padding(.top, 18)
                        .sdEnter(4, step: 0.045)
                    }
                }
                .padding(.horizontal, 12).padding(.vertical, 6).padding(.bottom, 24)
            }
        }
        .settingsSea(pane?.zone ?? .surface)
        .onChange(of: near.openStorage) { if $0 { pane = .storage; near.openStorage = false } }
        // Appearance's Motion pointer card → Accessibility (desktop staging moved Motion there).
        .onReceive(SettingsPaneNav.shared.$open) { p in if let p { pane = p; SettingsPaneNav.shared.open = nil } }
        .onAppear { if near.openStorage { pane = .storage; near.openStorage = false } }
        .clPush(isPresented: $scanning) { ScanAnythingView { scanning = false } }
        .task(id: confirmSignOut) { deviceCount = confirmSignOut ? await Core.shared.engine.deviceCount().map(Int.init) : nil }
        .confirmationDialog("Discard your changes?", isPresented: $confirmDiscard, titleVisibility: .visible) {
            Button("Discard", role: .destructive) { dirty.dirty = false; pane = nil }
            Button("Keep editing", role: .cancel) {}
        } message: { Text("You have edits in Basics that are not saved.") }
        .confirmationDialog("Sign out and remove this phone?", isPresented: $confirmSignOut, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) { Task { await Core.shared.signOutClearingVoip() } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("This phone will be removed from your account’s devices. Your messages live on your devices, not on our servers." + (deviceCount == 1 ? " This is your only device: make a backup first (Settings → Storage), or the old chats can’t come back." : " Signing back in adds it again as a new device.")) }
        // Each pane is its own page: slides in over the list, swipes back to it.
        .clPush(item: $pane, swipeBack: !(pane == .profile && dirty.dirty)) { p in
            VStack(spacing: 0) {
                SettingsTopBar(title: p.meta.0, zone: p.zone, onBack: { if p == .profile && dirty.dirty { confirmDiscard = true } else { pane = nil } })
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        switch p {
                        case .profile: ProfilePaneView()
                        case .activityStyle: OwnLevelProgress(); AchievementsEntry(); ActivityStylePaneView()
                        case .appearance: AppearancePaneView()
                        case .accessibility: AccessibilityPaneView()
                        case .devices: SecurityDevicesPaneView()
                        case .voice: VoiceVideoPaneView()
                        case .notifications: NotificationsPaneView()
                        case .privacy: PrivacyPaneView()
                        case .storage: StoragePaneView()
                        case .billing: BillingPaneView()
                        case .advanced: AdvancedPaneView()
                        case .danger: DangerPaneView()
                        }
                    }
                    .padding(.horizontal, 14).padding(.vertical, 12).padding(.bottom, 24)
                }
            }
            .environment(\.sdStagger, SdStaggerCounter())
            .settingsSea(p.zone)
        }
    }
}

struct SubLabel: View {
    let text: String
    var body: some View { ClText(text, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.top, 14).padding(.bottom, 2) }
}

private struct PctSlider: View {
    @Binding var value: Double
    var min: Double = 0, max: Double = 200, reset: Double = 100, step: Double = 1, enabled = true
    var label: String
    var unit = "%"
    var body: some View {
        HStack(spacing: 10) {
            ClSlider(value: value, onChange: { value = $0 }, min: min, max: max, step: step, resetValue: reset, enabled: enabled, label: label)
            ClText("\(Int(value))\(unit)", Cl.Roles.monoSm, tone: .secondary).frame(width: 46, alignment: .trailing)
        }
    }
}

// ── 1 Profile ────────────────────────────────────────────────────────────────────────────────────

private extension String { var nilIfEmpty: String? { isEmpty ? nil : self } }

private struct ProfilePaneView: View {
    @State private var profile: ProfileFfi?
    @State private var username = ""
    @State private var bio = ""
    @State private var zone: String?
    @State private var saving = false
    @State private var note: String?
    /// The time zone picker is pushed at the app root (RootPageNav): standard slide + swipe-back.
    private func openZonePicker() {
        let cur = zone, zoneB = $zone, noteB = $note
        RootPageNav.shared.show("time-zone") {
            TimeZonePickerView(current: cur, onPick: { zoneB.wrappedValue = $0; noteB.wrappedValue = nil; RootPageNav.shared.close() }, onBack: { RootPageNav.shared.close() })
        }
    }
    @State private var statusOpen = false
    @State private var tab = 0
    @State private var me: [String: Any]?
    @State private var nameError: String?
    @State private var avatarId: String?
    @State private var bannerId: String?
    @ObservedObject private var own = OwnStatus.shared
    private func statusTitle(_ s: String) -> String { switch s { case "away": "Idle"; case "dnd": "Do Not Disturb"; case "offline": "Offline (appearing offline)"; default: "Online" } }
    var body: some View {
        // Desktop / Android: Basics · Style · Showcase · Privacy as tabs at the top of the pane.
        ProfileTabBar(selected: $tab)
        Group { profileTabContent }.clTabSwipe($tab, count: 4)   // B7: swipe between Basics · Style · Showcase · Privacy
    }
    @ViewBuilder private var profileTabContent: some View {
        if tab != 0 { ProfileTabsView(tab: tab) }
        else if let p = profile {
            SdCard(title: "Basics") {
                ProfileImagePickers(userId: Core.shared.me ?? "", username: p.username, avatarId: avatarId, bannerId: bannerId, onDone: { Task { await reloadMe(); profile = try? await Core.shared.engine.myProfile(); Avatars.shared.invalidate() } })
                VStack(alignment: .leading, spacing: 0) {
                    ClText(p.username, Cl.Roles.title)
                    // UT-N: the full tag, copyable — friends add you with it.
                    if let t = p.tag {
                        HStack(spacing: 8) {
                            ClText(t, Cl.Roles.mono, tone: .secondary)
                            ClButton("Copy tag", variant: .link, size: .sm) { UIPasteboard.general.string = t }
                        }
                    }
                }
                .padding(.vertical, 8)
                // Desktop `usernameFieldState` (SOC-005): format 3-32 letters / digits / underscore and the 24 h cooldown shown BEFORE saving; the
                // server's filter / clash / cooldown messages show beside the field. (The profanity word list is not mirrored: the server enforces it.)
                let cooldownMs: Double = (me?["username_pending"] as? Bool == true) ? 0 : max(0, ((me?["next_username_change_at"] as? String).flatMap { parseIsoDate($0) }?.timeIntervalSinceNow ?? 0) * 1000)
                let nameLocked = cooldownMs > 0
                let u0 = username.trimmingCharacters(in: .whitespaces)
                let nameBad = !nameLocked && !u0.isEmpty && u0 != p.username && u0.range(of: "^[A-Za-z0-9_]{3,32}$", options: .regularExpression) == nil
                // profile-polish A3: the #number right beside the username (Pro only; locked + explainer otherwise).
                HStack(alignment: .top, spacing: 8) {
                    ClInput(text: Binding(get: { nameLocked ? p.username : username }, set: { username = $0; nameError = nil }), label: "Username", placeholder: "Username",
                            helper: nameLocked ? "You can change your username again in \(cooldownLabel(cooldownMs))." : nil,
                            error: nameError ?? (nameBad ? "3–32 characters: letters, digits, underscore." : nil), enabled: !nameLocked, plain: true)
                    TagFieldView(current: p.tag.flatMap { UInt32($0.split(separator: "#").last ?? "") }, pendingRename: u0 != p.username) {
                        Task { profile = try? await Core.shared.engine.myProfile(); await reloadMe() }
                    }
                }
                // Desktop `ProfilePane`: 160 characters (the API's `@MaxLength(160)`), a live count, a placeholder from an owned pool.
                ClInput(text: Binding(get: { bio }, set: { bio = String($0.prefix(bioMax)); note = nil }), label: "About me", placeholder: bioHint, helper: "\(bio.count) / \(bioMax)").padding(.top, 10).padding(.bottom, 12)   // A4: room under the counter
                SdRow(title: "Show my local time", info: "People see the time where you are, never your time zone’s name.", icon: .clock) {
                    ClToggle(isOn: Binding(get: { zone != nil }, set: { zone = $0 ? TimeZone.current.identifier : nil; note = nil }))
                }
                // profile-polish #9: a searchable zone list on its own page (the typed field sat under the keyboard).
                if let z = zone {
                    Button { openZonePicker() } label: {
                        HStack { VStack(alignment: .leading, spacing: 2) {
                            ClText(z.split(separator: "/").last.map { $0.replacingOccurrences(of: "_", with: " ") } ?? z, Cl.Roles.fieldInput, lines: 1)
                            ClText(offsetLabel(TimeZone(identifier: z)?.secondsFromGMT() ?? 0), Cl.Roles.rowSub, tone: .tertiary)
                        }; Spacer(); ClIconView(icon: .chevronDown, size: 16, color: Cl.Colors.faint) }
                        .padding(.horizontal, 12).frame(minHeight: 48).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 10))
                    }.buttonStyle(.plain).accessibilityLabel("Time zone: \(z). Change")
                }
                if let note { ClText(note, Cl.Roles.bodySm, tone: note.hasPrefix("Saved") ? .ok : .careful).padding(.top, 8) }
                ClButton("Save changes", enabled: !username.trimmingCharacters(in: .whitespaces).isEmpty && !saving && !nameBad, loading: saving) { save(p) }.padding(.top, 12)
            }
            // profile-polish A1: status moved to the top of Settings (SettingsYouBlock).
            Color.clear.frame(height: 0)
            .onChange(of: username) { _ in ProfileDirty.shared.dirty = isDirty(p) }
            .onChange(of: bio) { _ in ProfileDirty.shared.dirty = isDirty(p) }
            .onChange(of: zone) { _ in ProfileDirty.shared.dirty = isDirty(p) }
            .onDisappear { ProfileDirty.shared.dirty = false }
        } else {
            // Owner 2026-11-29 ("couldn't open my profile on a new account, it had a try again button"): both reads below are PATIENT in the core
            // (cl_sync::own_me — transient failures, a short rate limit and a session still being set up are retried with back-off), so "Loading…"
            // stays up through them and the error + Try again only shows when retrying cannot help.
            VStack(alignment: .leading, spacing: 8) {
                ClText(loadFailed ? "Couldn't load your profile." : "Loading…", Cl.Roles.caption, tone: .tertiary)
                if loadFailed { ClButton("Try again", variant: .ghost, size: .sm) { Task { await loadBasics() } } }
            }
            .task { await loadBasics() }
        }
    }
    @State private var loadFailed = false
    private func loadBasics() async {
        loadFailed = false
        do { let p = try await Core.shared.engine.myProfile(); username = p.username; bio = p.bio ?? ""; profile = p } catch { loadFailed = true; return }
        if let me = await reloadMe(), let z = me["time_zone"] as? String, !z.isEmpty { zone = z }
    }
    @discardableResult private func reloadMe() async -> [String: Any]? {
        guard let s = try? await Core.shared.engine.authMeJson(), let me = (try? JSONSerialization.jsonObject(with: Data(s.utf8))) as? [String: Any] else { return nil }
        self.me = me
        avatarId = (me["avatar_url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        bannerId = (me["banner_url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        return me
    }
    private func isDirty(_ p: ProfileFfi) -> Bool {
        let saved = (me?["time_zone"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        return username.trimmingCharacters(in: .whitespaces) != p.username || bio != (p.bio ?? "") || zone != saved
    }
    private func save(_ p: ProfileFfi) {
        Task {
            saving = true
            let z = zone?.trimmingCharacters(in: .whitespaces)
            if let z, TimeZone(identifier: z) == nil { note = "Pick a zone from the list, like Europe/Paris."; saving = false; return }
            do {
                let u = username.trimmingCharacters(in: .whitespaces)
                try await Core.shared.engine.updateProfile(username: u == p.username ? nil : u, bio: bio == (p.bio ?? "") ? nil : bio)
                _ = try await apiObj("PATCH", "/auth/profile", ["time_zone": z ?? ""])
                note = "Saved."; nameError = nil; profile = try? await Core.shared.engine.myProfile(); await reloadMe()
            } catch {
                let m = errorText(error)
                // A rejection about the username (filter, clash, cooldown) belongs next to that field.
                if m.localizedCaseInsensitiveContains("username") || m.localizedCaseInsensitiveContains("taken") || m.localizedCaseInsensitiveContains("allowed") { nameError = m } else { note = m }
            }
            saving = false
        }
    }
}

// ── 2 Activity & Style ───────────────────────────────────────────────────────────────────────────

private struct ActivityStylePaneView: View {
    var body: some View {
        ActivityGroup() // SOC-029/030 (FriendsActivity.swift): Spotify showcase, most played.
        MyEmojisCard()
        MyStickersCard()
        CallPersonalizeCard()
        // ios-profile item 9 (owner 2026-11-20): the "Calls on this device" card is gone. Its "Speaking ring: Default / None" select
        // wrote `call.speaking_ring`, which NOTHING reads (no call view, no core, no Android twin): the ring always showed, so it did
        // nothing. Its other row, "Hear others' entrance sounds", moved into CallPersonalizeCard just above (same key, same default).
    }
}

// ── 3 Appearance ─────────────────────────────────────────────────────────────────────────────────

private struct AppearancePaneView: View {
    @ObservedObject private var s = SettingStore.shared
    var body: some View {
        ThemeCard()   // app themes (ThemeSettings.swift): the first card of Appearance, as on desktop
        // Desktop Appearance → Link previews → "Compact embeds" (embedPrefs.ts; this device only, never backed up).
        LinkPreviewsCard()
        // Desktop staging: Motion moved to Settings → Accessibility → Motion & effects; Appearance keeps a pointer card.
        SdCard(title: "Motion") {
            SdRow(title: "Motion & effects", value: "Now in Settings → Accessibility", icon: .a11y, first: true) {
                ClButton("Open", variant: .ghost, size: .sm, accessibilityLabel: "Open Accessibility settings") { SettingsPaneNav.shared.open = .accessibility }
            }
        }
        // Desktop Settings → Appearance → Message styles (CardStylePicker.swift).
        SdCard(title: "Message styles") { MessageStylesSettingsCard() }
    }
}

// ── 5 Voice & Video ──────────────────────────────────────────────────────────────────────────────

private func audioRoutes(input: Bool) -> [SdOption<String>] {
    let session = AVAudioSession.sharedInstance()
    let ports = input ? (session.availableInputs ?? []) : session.currentRoute.outputs
    return ports.map { SdOption(value: $0.portName, label: $0.portName) }
}

private struct VoiceVideoPaneView: View {
    @ObservedObject private var s = SettingStore.shared
    private let help = [
        "auto": "Other people’s cameras sharpen with the size you show them at, and drop in quality when lots of cameras are on.",
        "reduced": "Easier on your phone: other cameras in low quality (the one speaking a little sharper), at most 9 decoded at once — the rest show their avatar until they talk. A camera you focus stays sharp.",
        "datasaver": "For metered connections: every camera in low quality, a focused one in medium, at most 9 at once, and screen shares capped at 30 fps where the sharer allows it.",
    ]
    var body: some View {
        let mic = s.str("voice.mic_device", ""), spk = s.str("voice.speaker_device", ""), ns = s.str("voice.noise_suppression_mode", "light")
        let eq = s.bool("voice.eq_enabled", false), cam = s.str("voice.camera", "front"), camQ = s.str("voice.camera_quality", "auto"), inc = s.str("voice.incoming_video_mode", "auto")
        SdCard(title: "Input") {
            SdRow(title: "Microphone", icon: .mic, first: true, stacked: true) {
                ClSelect(value: mic.wrappedValue, onChange: { AudioProfiles.switchProfile(s, kind: "mic", old: mic.wrappedValue, new: $0, keys: AudioProfiles.micKeys); mic.wrappedValue = $0 }, options: [.init(value: "", label: "Default Microphone")] + audioRoutes(input: true), label: "Microphone", fill: true)
            }
            SdRow(title: "Input volume", info: "With Auto gain control on, raise this only if your mic is still too quiet.", stacked: true) { PctSlider(value: s.num("voice.mic_volume", 100), label: "Input volume") }
            SdRow(title: "Mic test", stacked: true) {
                MicTest(inputPct: s.num("voice.mic_volume", 100).wrappedValue, gateOn: s.bool("voice.voice_gate_manual", false).wrappedValue,
                        thresholdDb: s.num("voice.voice_gate_manual_db", -55).wrappedValue)
            }
        }
        SdCard(title: "Output") {
            SdRow(title: "Speakers", icon: .volume, first: true, stacked: true) {
                ClSelect(value: spk.wrappedValue, onChange: { AudioProfiles.switchProfile(s, kind: "speaker", old: spk.wrappedValue, new: $0, keys: AudioProfiles.speakerKeys); spk.wrappedValue = $0 }, options: [.init(value: "", label: "Default Speakers")] + audioRoutes(input: false), label: "Speakers", fill: true)
            }
            SdRow(title: "Output volume", stacked: true) { PctSlider(value: s.num("voice.speaker_volume", 100), label: "Output volume") }
            SdRow(title: "Speaker test", stacked: true) { TestSpeakersButton(volume: Float(s.num("voice.speaker_volume", 100).wrappedValue)) }
            SdRow(title: "Normalize voice volume", info: "Gently raises quiet people so everyone sounds about equally loud. Only changes what you hear.") { ClToggle(isOn: s.bool("voice.normalize_incoming_volume", true)) }
            // ios-round-2: "Mic EQ & audio health" stay hidden on iOS (no mic EQ or audio-health probe; they were switches that did nothing here).
        }
        SdCard(title: "Voice processing") {
            SdRow(title: "Noise suppression", info: "Off: no cleanup, your mic as it is. Light (adds \(AudioEngineV2.lightLatencyMs) ms) cleans background noise out of your mic on your phone, before anyone hears it: it turns the background under your voice down as far as it will go without touching your voice, and sends silence while you are not talking. It does not remove other people talking near you.", first: true, stacked: true) {
                // A stored "strong" (old setting / desktop backup) shows as Light and is not rewritten.
                ClSelect(value: AudioEngineParams.normalizeNoiseMode(ns.wrappedValue), onChange: { ns.wrappedValue = $0 }, options: [.init(value: "off", label: "Off"), .init(value: "light", label: "Light")], label: "Noise suppression engine", fill: true)
            }
            SdRow(title: "Noise gate", info: "Off by default. When on, whenever your microphone is quieter than the line you set, nothing is sent, so room noise and breathing disappear. Anything under the line is cut, including soft speech. Drag the marker so your room sits to its left and your voice to its right; Mic test shows your microphone level as the gate sees it.") { ClToggle(isOn: s.bool("voice.voice_gate_manual", false)) }
            if s.bool("voice.voice_gate_manual", false).wrappedValue {
                SdRow(title: "Gate threshold", stacked: true) {
                    PctSlider(value: s.num("voice.voice_gate_manual_db", -55), min: -80, max: -20, reset: -55, label: "Noise gate threshold", unit: " dB")
                }
            }
            SdRow(title: "Push to talk") { ClToggle(isOn: s.bool("voice.push_to_talk", false)) }
            SdRow(title: "Echo cancellation", info: "Stops people hearing themselves when your mic picks up your speakers. Leave it off with headphones.") { ClToggle(isOn: s.bool("voice.echo_cancellation", false)) }
            SdRow(title: "Auto gain control", info: "Evens out whisper-to-shout swings in your own voice before it is sent. Remembered per microphone.") { ClToggle(isOn: s.bool("voice.volume_normalization", true)) }
        }
        SdCard(title: "Video") {
            SdRow(title: "Camera", info: "The preview never starts on its own: your camera is only on while it’s showing.", icon: .camera, first: true, stacked: true) {
                ClSelect(value: cam.wrappedValue, onChange: { cam.wrappedValue = $0 }, options: [.init(value: "front", label: "Front camera"), .init(value: "back", label: "Back camera")], label: "Camera", fill: true)
            }
            SdRow(title: "Camera quality", stacked: true) {
                ClSelect(value: camQ.wrappedValue, onChange: { camQ.wrappedValue = $0 }, options: ["auto", "1440p", "1080p", "720p", "480p"].map { .init(value: $0, label: $0 == "auto" ? "Auto (best your camera does)" : $0) }, label: "Camera quality", fill: true)
            }
            SdRow(title: "Incoming video quality", info: help[inc.wrappedValue], stacked: true) {
                ClSelect(value: inc.wrappedValue, onChange: { inc.wrappedValue = $0 }, options: [.init(value: "auto", label: "Auto"), .init(value: "reduced", label: "Reduced"), .init(value: "datasaver", label: "Data saver")], label: "Incoming video quality", fill: true)
            }
            SdDisclosure(title: "Picture adjustments") {
                ForEach([("Brightness", "voice.camera_brightness"), ("Contrast", "voice.camera_contrast"), ("Saturation", "voice.camera_saturation")], id: \.0) { item in
                    HStack(spacing: 10) {
                        ClText(item.0, Cl.Roles.bodySm, tone: .secondary).frame(width: 84, alignment: .leading)
                        PctSlider(value: s.num(item.1, 100), label: item.0)
                    }
                }
                ClButton("Reset picture", variant: .ghost, size: .sm) { for k in ["voice.camera_brightness", "voice.camera_contrast", "voice.camera_saturation"] { s.set(k, nil) } }.padding(.vertical, 8)
                CameraPreview(brightness: s.num("voice.camera_brightness", 100).wrappedValue, contrast: s.num("voice.camera_contrast", 100).wrappedValue,
                              saturation: s.num("voice.camera_saturation", 100).wrappedValue, back: s.str("voice.camera", "front").wrappedValue == "back")
            }
        }
    }
}

// ── 6 Notifications ──────────────────────────────────────────────────────────────────────────────

private let notifKeys = ["notif.enabled", "notif.sounds_enabled", "notif.master_volume", "notif.show_preview", "notif.show_sender_avatar",
    "notif.quick_reply_enabled", "notif.suppress_when_active_conv", "notif.suppress_when_app_open", "notif.tips", "notif.show_badge_count",
    "notif.badge_only_mentions", "notif.badge_includes_muted", "notif.dnd_manual", "notif.dnd_schedule_enabled", "notif.dnd_start", "notif.dnd_end",
    "notif.dnd_days", "notif.dnd_when_in_call", "notif.dnd_when_screensharing", "notif.dnd_when_status_away", "notif.dnd_let_mentions_through",
    "notif.keywords", "notif.ring_volume", "notif.lock_screen", "notif.app_sounds_enabled", "notif.app_sounds_volume", "notif.ringback_enabled"]

private struct NotificationsPaneView: View {
    @ObservedObject private var s = SettingStore.shared
    @State private var systemAllowed = true
    @Environment(\.scenePhase) private var scenePhase
    @State private var newKeyword = ""
    @State private var probe = ""
    @State private var confirmReset = false
    var body: some View {
        let sounds = s.bool("notif.sounds_enabled", true), master = s.num("notif.master_volume", 80), preview = s.str("notif.show_preview", "full")
        let badge = s.bool("notif.show_badge_count", true), dnd = s.bool("notif.dnd_manual", false), sched = s.bool("notif.dnd_schedule_enabled", false)
        let days = s.str("notif.dnd_days", "0123456"), keywords = s.str("notif.keywords", ""), ring = s.num("notif.ring_volume", 70)
        // The master switch also decides whether the server may wake this phone at all.
        Color.clear.frame(height: 0)
            .task(id: "\(s.bool("notif.enabled", true).wrappedValue)\(scenePhase == .active)") {
                systemAllowed = await Push.shared.allowedBySystem()
                Push.shared.syncToken()
            }
        SdCard(title: "General") {
            SdRow(title: "Notifications", first: true) { ClToggle(isOn: s.bool("notif.enabled", true)) }
            if s.bool("notif.enabled", true).wrappedValue && !systemAllowed {
                SdRow(title: "Turned off in iOS", note: "Blocked by iOS. Allow them in Settings.", icon: .bell, tone: .warm) {
                    ClButton("Open Settings", variant: .ghost, size: .sm) { openURL(UIApplication.openNotificationSettingsURLString) }
                }
            }
            SdRow(title: "Notification sounds") { ClToggle(isOn: sounds) }
            if sounds.wrappedValue {
                HStack(spacing: 8) {
                    ClIconView(icon: .volumeOff, size: 13, color: Cl.Colors.faint)
                    ClSlider(value: master.wrappedValue, onChange: { master.wrappedValue = $0 }, max: 100, step: 5, resetValue: 80, label: "Notification volume")
                    ClIconView(icon: .volume, size: 13, color: Cl.Colors.faint)
                    ClText("\(Int(master.wrappedValue))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 40, alignment: .trailing)
                }
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(Cl.Colors.abyss.opacity(0.6), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                .padding(.bottom, 8)
            }
            SdRow(title: "Message preview", stacked: true) {
                ClSelect(value: preview.wrappedValue, onChange: { preview.wrappedValue = $0 }, options: [.init(value: "full", label: "Full message"), .init(value: "sender_only", label: "Sender name only"), .init(value: "hidden", label: "Hidden")], label: "Message preview", fill: true)
            }
            SdRow(title: "Idle timeout", info: "After this long away you show as Away, and new messages start going to your other devices.", stacked: true) {
                let idleMin = SettingStore.shared.str("notif.idle_timeout_minutes", "5")
                ClSelect(value: idleMin.wrappedValue, onChange: { idleMin.wrappedValue = $0 }, options: [1, 2, 5, 10, 15, 30].map { SdOption(value: String($0), label: $0 == 1 ? "1 minute" : "\($0) minutes") }, label: "Idle timeout", fill: true)
            }
            SdDisclosure(title: "More options") {
                SdRow(title: "Show profile pictures", note: preview.wrappedValue == "full" ? nil : "Needs Message preview: Full message.", first: true, enabled: preview.wrappedValue == "full") { ClToggle(isOn: s.bool("notif.show_sender_avatar", true)) }
                SdRow(title: "Quick reply from notification") { ClToggle(isOn: s.bool("notif.quick_reply_enabled", true)) }
                SdRow(title: "Silent when the chat is open") { ClToggle(isOn: s.bool("notif.suppress_when_active_conv", true)) }
                SdRow(title: "Silent while the app is open") { ClToggle(isOn: s.bool("notif.suppress_when_app_open", true)) }
                SdRow(title: "Getting-started tips") { ClToggle(isOn: s.bool("notif.tips", true)) }
                SdRow(title: "On the lock screen", info: "While your phone is locked. With no choice here this follows Screen Lock: hidden (only “New message”) while Screen Lock is on, shown while it is off. “Hidden” above always shows only “New message”. iOS also has its own switch: Settings → Notifications → Cipherline → Show Previews.", stacked: true) {
                    let lockPick = Binding<String>(get: { NsePlan.lockMode(stored: s.raw("notif.lock_screen"), screenLockOn: ScreenLock.shared.settings.enabled) }, set: { s.set("notif.lock_screen", $0) })
                    ClSelect(value: lockPick.wrappedValue, onChange: { lockPick.wrappedValue = $0 }, options: [.init(value: "show", label: "Show content"), .init(value: "hide", label: "Hide content"), .init(value: "none", label: "Don’t show at all")], label: "Lock screen notifications", fill: true)
                    ClButton("Open iOS Settings", variant: .ghost, size: .sm) { openURL(UIApplication.openNotificationSettingsURLString) }
                }
                SdRow(title: "Show unread badge") { ClToggle(isOn: badge) }
                if badge.wrappedValue {
                    VStack(spacing: 0) {
                        SdRow(title: "Count mentions only") { ClToggle(isOn: s.bool("notif.badge_only_mentions", false)) }
                        SdRow(title: "Count muted chats") { ClToggle(isOn: s.bool("notif.badge_includes_muted", false)) }
                    }
                    .padding(.leading, 16)
                }
            }
        }
        SdCard(title: "Do Not Disturb") {
            SdRow(title: "Pause all notifications", first: true, badge: dnd.wrappedValue ? AnyView(SdChip(text: "Active", tone: .flash)) : nil) { ClToggle(isOn: dnd) }
            SdDisclosure(title: "Schedule & auto-pause") {
                SubLabel(text: "Quiet hours schedule")
                SdRow(title: "Enable schedule", first: true) { ClToggle(isOn: sched) }
                if sched.wrappedValue {
                    HStack(spacing: 8) { ClText("From", Cl.Roles.caption, tone: .tertiary).frame(width: 34, alignment: .leading); TimePick(minutes: s.num("notif.dnd_start", 22 * 60)) }.padding(.vertical, 4)
                    HStack(spacing: 8) { ClText("To", Cl.Roles.caption, tone: .tertiary).frame(width: 34, alignment: .leading); TimePick(minutes: s.num("notif.dnd_end", 8 * 60)) }.padding(.vertical, 4)
                    HStack(spacing: 6) {
                        ForEach(0..<7, id: \.self) { i in
                            let on = days.wrappedValue.contains(String(i))
                            Button {
                                days.wrappedValue = on ? days.wrappedValue.replacingOccurrences(of: String(i), with: "") : String((days.wrappedValue + String(i)).sorted())
                            } label: {
                                ClText(["S", "M", "T", "W", "T", "F", "S"][i], Cl.Roles.label, tone: on ? .accent : .tertiary).frame(width: 34, height: 34)
                                    .background(on ? Cl.Colors.lume.opacity(0.18) : Cl.Colors.surface, in: Circle())
                                    .overlay(Circle().strokeBorder(on ? Cl.Colors.lume.opacity(0.4) : Cl.Colors.border, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 6)
                }
                SubLabel(text: "Auto-pause when…")
                SdRow(title: "In a voice or video call", icon: .phone, first: true) { ClToggle(isOn: s.bool("notif.dnd_when_in_call", false)) }
                SdRow(title: "Status is Do Not Disturb", value: "Always", icon: .bellOff) { ClToggle(isOn: .constant(true), enabled: false) }
                SdRow(title: "Status is Idle / Away", icon: .clock) { ClToggle(isOn: s.bool("notif.dnd_when_status_away", false)) }
            }
            SdRow(title: "Let @mentions through") { ClToggle(isOn: s.bool("notif.dnd_let_mentions_through", false)) }
        }
        SdCard(title: "Mention keywords") {
            let list = keywords.wrappedValue.split(separator: "\n").map(String.init).filter { !$0.isEmpty }
            if list.isEmpty { ClText("No keywords added yet", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 6) }
            else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(list, id: \.self) { kw in
                            Button { keywords.wrappedValue = list.filter { $0 != kw }.joined(separator: "\n") } label: {
                                HStack(spacing: 6) { ClText(kw, Cl.Roles.label, tone: .accent); ClIconView(icon: .close, size: 11, color: Cl.Colors.lume) }
                                    .padding(.leading, 10).padding(.trailing, 8).padding(.vertical, 5)
                                    .background(Cl.Colors.lume.opacity(0.15), in: Capsule()).overlay(Capsule().strokeBorder(Cl.Colors.lume.opacity(0.2), lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(.vertical, 6)
            }
            HStack(spacing: 8) {
                ClInput(text: Binding(get: { newKeyword }, set: { newKeyword = String($0.prefix(60)) }), placeholder: "Add a keyword…")
                ClButton("Add", enabled: !newKeyword.trimmingCharacters(in: .whitespaces).isEmpty) {
                    let k = newKeyword.trimmingCharacters(in: .whitespaces).lowercased()
                    if !k.isEmpty && !list.contains(k) { keywords.wrappedValue = (list + [k]).joined(separator: "\n") }
                    newKeyword = ""
                }
            }
            // Try a phrase against the list: whole words only ("deploy" is not in "redeployment").
            if !list.isEmpty {
                SubLabel(text: "Try a message")
                ClInput(text: $probe, placeholder: "Type a message to test…")
                if !probe.isEmpty {
                    let hit = keywordMatches(text: probe, keywords: list)
                    ClText(hit != nil ? "Matches “\(hit!)” — this would notify you." : "No keyword matches this.", Cl.Roles.caption, tone: hit != nil ? .accent : .tertiary).padding(.top, 6)
                }
            }
        }
        // ACC-059 (desktop `sound_groups.app` + the `ringing` category). iOS has no per-category notification channels: the system
        // owns the alert sound; these are the cues Cipherline plays itself. Written blind.
        SdCard(title: "In-app sounds") {
            SdRow(title: "Outgoing ring", first: true) { ClToggle(isOn: s.bool("notif.ringback_enabled", true)) }.disabled(!sounds.wrappedValue)
            SdRow(title: "App sounds", info: "Joining and leaving a call, mute and deafen, camera and screen sharing, friend requests, invites and pins.") { ClToggle(isOn: s.bool("notif.app_sounds_enabled", true)) }.disabled(!sounds.wrappedValue)
            if s.bool("notif.app_sounds_enabled", true).wrappedValue && sounds.wrappedValue {
                PctSlider(value: s.num("notif.app_sounds_volume", 100), max: 100, reset: 100, step: 5, enabled: true, label: "App sounds volume")
                ClButton("Test", variant: .ghost, size: .sm, icon: .play) { CallSounds.play(.join) }
            }
        }
        SdCard(title: "Incoming calls") {
            ClText("Ringtone volume", Cl.Roles.bodyStrong)
            if !sounds.wrappedValue { ClText("Turn on Notification sounds to hear incoming calls.", Cl.Roles.caption, tone: .warm).padding(.top, 2) }
            PctSlider(value: ring, max: 100, reset: 70, step: 5, enabled: sounds.wrappedValue, label: "Incoming call ringtone volume")
            ClButton("Test", variant: .ghost, size: .sm, icon: .play) {
                CallSounds.testRing(ringPct: Float(ring.wrappedValue), masterPct: Float(s.num("notif.master_volume", 80).wrappedValue))
            }.disabled(!sounds.wrappedValue)
        }
        HStack(spacing: 8) {
            if confirmReset {
                ClText("Reset all notification settings?", Cl.Roles.bodySm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
                ClButton("Cancel", variant: .ghost, size: .sm) { confirmReset = false }
                ClButton("Reset", variant: .danger, size: .sm) { for k in notifKeys { s.set(k, nil) }; confirmReset = false }
            } else {
                Spacer()
                ClButton("Reset to defaults", variant: .ghost, size: .sm, icon: .refresh) { confirmReset = true }
            }
        }
        .padding(.horizontal, 4)
    }
}

private struct TimePick: View {
    @Binding var minutes: Double
    var body: some View {
        let m = Int(minutes), h = m / 60, mm = m % 60
        HStack(spacing: 4) {
            ClSelect(value: h, onChange: { minutes = Double($0 * 60 + mm) }, options: (0..<24).map { SdOption(value: $0, label: String(format: "%02d", $0)) }, label: "Hour")
            ClText(":", Cl.Roles.bodyStrong, tone: .tertiary)
            ClSelect(value: mm - mm % 5, onChange: { minutes = Double(h * 60 + $0) }, options: (0..<12).map { SdOption(value: $0 * 5, label: String(format: "%02d", $0 * 5)) }, label: "Minute")
        }
    }
}

private struct LinkPreviewsCard: View {
    @ObservedObject private var prefs = EmbedPrefs.shared
    var body: some View {
        SdCard(title: "Link previews", info: "How videos linked in messages appear. Nothing loads from a video’s site until you press play.") {
            SdRow(title: "Compact embeds", info: prefs.compact ? "Videos show as a small card and open into a player when you press play." : "Videos always show at full player size. Turn on to show them as a small card instead.", icon: .video, tone: prefs.compact ? .lume : .dim, first: true) {
                ClToggle(isOn: Binding(get: { prefs.compact }, set: { prefs.setCompact($0) }))
            }
        }
    }
}

// ── 7 Privacy & Safety ───────────────────────────────────────────────────────────────────────────

private struct PrivacyPaneView: View {
    @ObservedObject private var s = SettingStore.shared
    @State private var receipts = Core.shared.engine.pref(key: "read_receipts")
    @State private var requests = Core.shared.engine.pref(key: "allow_friend_requests")
    @State private var mobile = Core.shared.engine.pref(key: "show_mobile_presence")
    var body: some View {
        // B6: off = no more donations to the system, and the stored ones are deleted right away (a failed save changes nothing).
        let shareSuggest = Binding<Bool>(get: { ShareSuggestionPref.isOn(s.raw(ShareSuggestionPref.key)) }, set: { on in
            guard s.set(ShareSuggestionPref.key, String(on)) else { return }
            if !on { ShareSuggestions.clear() }
        })
        let typing = s.bool("privacy.typing_indicators", true), images = s.str("privacy.image_auto_load", "known"), klipy = s.bool("privacy.klipy_enabled", false), shield = s.bool(screenCaptureKey, false)
        ScreenLockCard()
        SdCard(title: "What others see", info: "Typing and read receipts go through our server as signals. It sees which chat and when, never what was said. Turn them off and other people stop seeing yours.") {
            SdRow(title: "Send read receipts", info: "When off, you won’t see other people’s read receipts either. Where you’ve read up to is still saved on our server, so your other devices stay in sync.", icon: .check, tone: receipts ? .lume : .dim, first: true) {
                ClToggle(isOn: Binding(get: { receipts }, set: { receipts = $0; setPref("read_receipts", $0) }))
            }
            SdRow(title: "Show typing indicators", icon: .edit, tone: typing.wrappedValue ? .lume : .dim) { ClToggle(isOn: typing) }
            SdRow(title: "Show chats in share suggestions", info: "Your recent chats can appear as shortcuts in the share sheet of other apps. Turn this off and Cipherline stops offering them and removes the ones already there.", icon: .share, tone: shareSuggest.wrappedValue ? .lume : .dim) { ClToggle(isOn: shareSuggest) }
            SdRow(title: "Allow friend requests", icon: .addFriend, tone: requests ? .lume : .dim) {
                ClToggle(isOn: Binding(get: { requests }, set: { requests = $0; setPref("allow_friend_requests", $0) }))
            }
            SdRow(title: "Show when you’re on mobile", info: "When you’re only online on your phone, people who can see your status see a small phone instead of the dot. It never says which phone.", icon: smartphoneIcon, tone: mobile ? .lume : .dim) {
                ClToggle(isOn: Binding(get: { mobile }, set: { mobile = $0; setPref("show_mobile_presence", $0) }))
            }
        }
        SdCard(title: "Images & GIFs", info: "Images from unknown hosts aren’t loaded until you tap, so the sender can’t learn your IP or that you read it. Well-known media hosts are safe to load.") {
            SdRow(title: "Load linked images", icon: .image, first: true, stacked: true) {
                ClSelect(value: images.wrappedValue, onChange: { images.wrappedValue = $0 }, options: [.init(value: "known", label: "Known hosts only (recommended)"), .init(value: "always", label: "Always"), .init(value: "never", label: "Never")], label: "Load linked images", fill: true)
            }
            // Desktop Privacy → "Show embeds" (2026-11-23; `privacy.show_embeds`, default on, backed up). Off: links only.
            let showEmbeds = s.bool("privacy.show_embeds", true)
            SdRow(title: "Show embeds", info: "Previews others send don’t contact the site. Directly linked images and GIFs load from the site, and videos and players connect when you press play, which shares your IP address with that site. Turn this off to show links only.", icon: .link, tone: showEmbeds.wrappedValue ? .lume : .dim) { ClToggle(isOn: showEmbeds) }
            SdRow(title: "GIF search (KLIPY)", info: "KLIPY sees your IP address and what you search for, and KLIPY GIFs in your chats load from its servers. Off: nothing is sent to KLIPY.", icon: .search, tone: klipy.wrappedValue ? .lume : .dim) { ClToggle(isOn: klipy) }
        }
        // Desktop Privacy & safety → "Explicit images" (owner decision D3a): acts on the SENDER's label; this phone never scans anything.
        ExplicitImagesCard()
        // Desktop Privacy → "Opening links" + "Trusted websites" (external-link-warning).
        LinkWarningCards()
        // Link previews built on THIS phone (docs/handoff/embeds-send.md). Hidden in a build whose privacy policy does not yet disclose them
        // (Info.plist CLLinkPreviews: on in every build since the owner approved it on 2026-11-27; off only in a build made with CL_LINK_PREVIEWS=0).
        if LinkPreviewsGate.available {
            let previews = s.bool("privacy.generate_link_previews", true)
            SdCard(title: "Link previews") {
                SdRow(title: "Generate link previews", info: "When you type or paste a link, your device visits it to build a preview that travels inside the encrypted message, so the people you send it to see it without contacting the site. For a page with no preview picture, your device loads the page in a locked-down hidden window to take a snapshot of it. The site’s scripts run there for a few seconds.",
                      icon: .link, tone: previews.wrappedValue ? .lume : .dim, first: true) { ClToggle(isOn: previews) }
            }
        }
        SdCard(title: "This device") {
            SdRow(title: "Hide from screenshots & recordings", info: "iOS doesn’t let any app block a still screenshot; recordings, mirroring and the app switcher go blank.", icon: .hide, tone: shield.wrappedValue ? .lume : .dim, first: true) { ClToggle(isOn: shield) }
        }
        VStack(alignment: .leading, spacing: 8) {
            // srv-settings #162: side by side only while both labels fit on one line, else stacked full width.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    ClButton("Privacy Policy", variant: .ghost, size: .sm, icon: .external) { openURL("https://cipherline.chat/privacy") }.fixedSize()
                    ClButton("Terms of Service", variant: .ghost, size: .sm, icon: .external) { openURL("https://cipherline.chat/terms") }.fixedSize()
                }
                VStack(spacing: 8) {
                    ClButton("Privacy Policy", variant: .ghost, size: .sm, fullWidth: true, icon: .external) { openURL("https://cipherline.chat/privacy") }
                    ClButton("Terms of Service", variant: .ghost, size: .sm, fullWidth: true, icon: .external) { openURL("https://cipherline.chat/terms") }
                }
            }
        }
        .padding(.horizontal, 6)
    }
    private func setPref(_ key: String, _ v: Bool) { Task { try? await Core.shared.engine.setPref(key: key, on: v) } }
}

// ── 8 Storage ────────────────────────────────────────────────────────────────────────────────────

func dirSize(_ url: URL) -> Int64 {
    guard let e = FileManager.default.enumerator(at: url, includingPropertiesForKeys: [.fileSizeKey]) else { return 0 }
    var n: Int64 = 0
    for case let f as URL in e { n += Int64((try? f.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
    return n
}

private struct StoragePaneView: View {
    @State private var version = 0
    @State private var pending: RetentionChange?
    private let kinds = [("dm", "Direct Messages"), ("group", "Group Chats"), ("server", "Server Channels")]

    /// Desktop StorageSettings "Default retention": the engine owns these (cl-sync retention.rs),
    /// and a shorter window asks first, with how many existing items it removes.
    private func change(_ type: String, _ label: String, attachment: Bool, old: String, new: String) {
        guard new != old else { return }
        let engine = Core.shared.engine
        let apply = { try? engine.setRetentionDefault(chatType: type, attachment: attachment, choice: new); version += 1 }
        let order = retentionChoices(attachment: attachment)
        if (order.firstIndex(of: new) ?? 0) > (order.firstIndex(of: old) ?? 0) {
            pending = RetentionChange(
                title: "Shortening \(label) \(attachment ? "attachments" : "messages") to \(retentionLabel(choice: new))",
                count: engine.retentionDefaultPreview(chatType: type, attachment: attachment, choice: new),
                noun: attachment ? "attachments" : "messages",
                apply: apply,
                removeNow: { _ = engine.sweepRetention(conversationId: nil) })
        } else { apply() }
    }

    var body: some View {
        let _ = version
        MoveHistoryCard()   // Near/NearTransfer.swift: "Move your history", the own-device LAN transfer
        SdCard(title: "Default retention", info: "Applies to this device only: it doesn’t sync and isn’t in backups. A chat can override it from its info page.") {
            ForEach(0..<3, id: \.self) { i in
                let t = kinds[i]
                let m = Core.shared.engine.retentionDefault(chatType: t.0, attachment: false)
                let a = Core.shared.engine.retentionDefault(chatType: t.0, attachment: true)
                SdRow(title: t.1, first: i == 0, stacked: true) {
                    AdaptivePair {   // usertest3: stacks when narrow (Android AdaptivePair twin)
                        VStack(alignment: .leading, spacing: 0) { SubLabel(text: "Messages"); ClSelect(value: m, onChange: { change(t.0, t.1, attachment: false, old: m, new: $0) }, options: retentionOptions(attachment: false), label: "\(t.1) messages", fill: true) }
                        VStack(alignment: .leading, spacing: 0) { SubLabel(text: "Attachments"); ClSelect(value: a, onChange: { change(t.0, t.1, attachment: true, old: a, new: $0) }, options: retentionOptions(attachment: true), label: "\(t.1) attachments", fill: true) }
                    }
                }
            }
            if let p = pending { RetentionConfirm(change: p) { pending = nil } }
        }
        ConversationStorageCards()   // UI/StoragePane.swift (notif-settings lane)
        BackupsCardView()
    }
}

// ── 9 Subscription ───────────────────────────────────────────────────────────────────────────────

private struct BillingPaneView: View {
    var body: some View { BillingPaneBlock() }   // UI/Billing.swift (client-gate lane)
}

// ── 10 Advanced ──────────────────────────────────────────────────────────────────────────────────

private struct AdvancedPaneView: View {
    var body: some View {
        // UI/Diagnostics.swift (notif-settings lane): Help & feedback, Troubleshooting logs, About.
        #if DEBUG
        if DevHooks.env["CL_DEV_LASTSHARE_FIRST"] != nil { LastShareCard() } // DEV only: the card at the top for an unattended screenshot
        #endif
        HelpFeedbackCard()
        TroubleshootingCard()
        LastShareCard()   // ios-share-audio-2: Calls/ShareDiag.swift
        KeyDiagnosticsCard()
        AboutCard()
    }
}

// ── 11 Danger Zone ───────────────────────────────────────────────────────────────────────────────

private struct DangerPaneView: View {
    @State private var deleting = false
    @State private var confirmOut = false   // ACC-016: desktop confirms before signing out (written blind, no Mac)
    var body: some View {
        SdCard(danger: true) {
            SdRow(title: "Sign out", info: "Removes this phone from your account. Messages live on your devices, so back up first if it’s your only one.", icon: .signOut, tone: .dim, first: true, stacked: true) {
                ClButton("Sign out", variant: .ghost, size: .sm, icon: .signOut) { confirmOut = true }
            }
            SdRow(title: "Delete account", note: "Permanent. It can’t be undone.", icon: .trash, tone: .flash, stacked: true) {
                ClButton("Delete account", variant: .danger, size: .sm) { deleting = true }
            }
        }
        .sheet(isPresented: $deleting) { ClPopupHost { DeleteAccountSheet { deleting = false }.presentationDetents([.medium, .large]) } }
        .confirmationDialog("Sign out and remove this phone?", isPresented: $confirmOut, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) { Task { await Core.shared.signOutClearingVoip() } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("This phone will be removed from your account’s devices. Your messages live on your devices, not on our servers. If this is your only device, make a backup first (Settings → Storage).") }
    }
}

/// The user's avatar, top right of the home pages: opens Settings (desktop's user panel).
struct SettingsAvatarButton: View {
    let onOpen: () -> Void
    /// Loaded off the main thread (and re-read on engine events), never in `body`.
    @State private var name = "You"
    var body: some View {
        Button(action: onOpen) {
            ClAvatar(id: Core.shared.me ?? "", name: name, size: 30)
                .frame(width: 44, height: 44).contentShape(Circle())   // usertest3: a full touch target
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Settings")
        .task { await reload() }
        .onReceive(Core.shared.events) { _ in Task { await reload() } }
    }

    private func reload() async {
        let tag = await engineIO { Core.shared.engine.myTag() }
        if let n = tag.map({ String($0.split(separator: "#").first ?? "You") }), n != name { name = n }
    }
}


/// Desktop "Test speakers": a short sound through the selected output, with a status note.
private struct TestSpeakersButton: View {
    let volume: Float
    @State private var note: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ClButton("Test speakers", variant: .ghost, size: .sm) { CallSounds.play(.join); note = "Played through the selected speakers at \(Int(volume))%. Didn’t hear it? Check the volume or pick another output." }
            if let note { ClText(note, Cl.Roles.caption, tone: .tertiary) }
        }
    }
}

/// Desktop useAudioDeviceProfiles: processing settings are remembered PER microphone / speaker. Switching device saves the current
/// values under the old one and restores whatever was saved for the new one (a never-seen device keeps the current values).
enum AudioProfiles {
    static let micKeys: [(String, Character)] = [("voice.mic_volume", "n"), ("voice.noise_suppression_mode", "s"), ("voice.echo_cancellation", "b"), ("voice.volume_normalization", "b"), ("voice.eq_enabled", "b")]
        + ["80", "250", "1k", "4k", "12k"].map { ("voice.eq_band_\($0)", "n") }
    static let speakerKeys: [(String, Character)] = [("voice.speaker_volume", "n"), ("voice.normalize_incoming_volume", "b")]
    private static func key(_ kind: String, _ device: String) -> String { "voice.profile.\(kind).\(device.isEmpty ? "default" : device)" }
    @MainActor static func switchProfile(_ s: SettingStore, kind: String, old: String, new: String, keys: [(String, Character)]) {
        var cur: [String: String] = [:]
        for (k, t) in keys { switch t { case "n": cur[k] = String(s.num(k, 0).wrappedValue); case "b": cur[k] = String(s.bool(k, false).wrappedValue); default: cur[k] = s.str(k, "").wrappedValue } }
        if let d = try? JSONSerialization.data(withJSONObject: cur), let js = String(data: d, encoding: .utf8) { try? Core.shared.engine.setSetting(key: key(kind, old), value: js) }
        guard let js = Core.shared.engine.setting(key: key(kind, new)), let d = js.data(using: .utf8), let o = (try? JSONSerialization.jsonObject(with: d)) as? [String: String] else { return }
        for (k, t) in keys { guard let v = o[k] else { continue }
            switch t { case "n": if let f = Double(v) { s.num(k, 0).wrappedValue = f }; case "b": if let b = Bool(v) { s.bool(k, false).wrappedValue = b }; default: s.str(k, "").wrappedValue = v } }
    }
}
