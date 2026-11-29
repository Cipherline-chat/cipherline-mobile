import AVFoundation
import SwiftUI

/// Call sheets and notices. Mirrors Android `calls/CallMenus.kt` (+ `CallStats.kt`).

/// A row of a call sheet (icon + label).
struct CallMenuItem: View {
    let icon: ClIcon
    let label: String
    var danger = false
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 14) {
                ClIconView(icon: icon, size: 18, color: danger ? ClDark.Colors.flash : ClDark.Colors.muted)
                ClText(label, Cl.Roles.body, color: danger ? ClDark.Colors.flash : nil)
                Spacer()
            }
            .padding(.horizontal, 20).padding(.vertical, 12).frame(minHeight: 48).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// calls-3 (#9, uncompiled twin of Android CallPersonMenu.kt): long-press on someone — ONE compact sheet. Who it is (+ the one
/// primary action when there is one: Watch / Stop watching), their volume as one slider row, every per-person setting as a grid
/// of small tiles, and in a server call the moderation itself inline (checkbox rows, Move to…, Disconnect) — no second sheet.
/// Gating unchanged: `moderation` is passed only when the page's `canModerate` holds and they are on the roster; the media rows
/// need MODERATE_CALL_MEDIA, Move / Disconnect need MANAGE_CALL_MEMBERS; never on yourself.
struct TileMenuSheet: View {
    struct Moderation { let serverId: String; let member: VoiceMemberFfi; let callId: String?; let channelId: String }
    let tile: CallRoom.Tile
    let focused: Bool
    let pinned: Bool
    let canModerate: Bool
    let onFocus: () -> Void
    let onPin: () -> Void
    let onHideVideo: (Bool) -> Void
    let onProfile: () -> Void
    let onModerate: () -> Void
    var onWatch: () -> Void = {}
    var onStopWatching: () -> Void = {}
    var onReport: () -> Void = {}
    var onFill: (Bool?) -> Void = { _ in }
    var onNickname: (() -> Void)? = nil
    var moderation: Moderation? = nil
    @Environment(\.dismiss) private var dismiss
    @State private var muted = false
    @State private var silenced = false
    @State private var vol: Float = 100
    @State private var status: String?
    @State private var moveOpen = false
    @State private var confirm = false

    private func applyVolumes() { if case let .inCall(room, _, _, _) = CallManager.shared.state { room.reapplyVolumes() } }

    var body: some View {
        let t = tile
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) {
                    ClAvatar(id: t.id, name: t.name, size: 40)
                    VStack(alignment: .leading, spacing: 2) {
                        ClText(t.isLocal ? "\(t.name) (you)" : t.name, Cl.Roles.rowTitle, lines: 1)
                        // ios-call-pass: one line that never breaks a word ("Excellen/t" beside "Stop watching" on a 375 pt phone): the
                        // quality word drops before the padlock line does.
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 6) { SignalBars(q: t.quality, size: 12); ClText(qualityLabel(t.quality), Cl.Roles.caption, tone: .tertiary, lines: 1).fixedSize(); E2eeLine(e: t.e2ee).fixedSize() }
                            HStack(spacing: 6) { SignalBars(q: t.quality, size: 12); E2eeLine(e: t.e2ee).fixedSize() }
                            HStack(spacing: 6) { SignalBars(q: t.quality, size: 12) }
                        }
                    }
                    Spacer()
                    if !t.isLocal && t.shareGate { ClButton("Watch", size: .sm) { onWatch(); dismiss() } }
                    else if !t.isLocal && t.isShare { ClButton("Stop watching", variant: .ghost, size: .sm) { onStopWatching(); dismiss() } }
                }
                if !t.isLocal {
                    HStack(spacing: 10) {
                        ClIconView(icon: .volume, size: 18, color: ClDark.Colors.muted)
                        ClSlider(value: Double(vol), onChange: { vol = Float($0); CallAudio.setUserVolume(t.id, vol); applyVolumes() }, min: 0, max: 200, step: 5, resetValue: 100, label: "\(t.name) volume").disabled(muted)
                        ClText("\(Int(vol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 44, alignment: .trailing)
                    }
                }
                if !t.isLocal && t.sharing && !t.shareGate { ShareAudioSlot(tile: t).padding(.horizontal, -20) }
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 8) {
                    if t.camera != nil || t.screen != nil || t.shareGate || t.video != nil {
                        tileButton(focused ? .collapse : .expand, focused ? "Back to grid" : "Focus", on: focused) { onFocus(); dismiss() }
                        tileButton(pinned ? .pinOff : .pin, pinned ? "Unpin" : "Pin", on: pinned) { onPin(); dismiss() }
                    }
                    if !t.isLocal && (t.hasCamera || t.videoHidden) {
                        let what = t.isShare ? "share" : "video"
                        tileButton(t.videoHidden ? .eye : .hide, t.videoHidden ? "Show \(what)" : "Hide \(what)", on: t.videoHidden) { onHideVideo(!t.videoHidden); dismiss() }
                    }
                    if !t.isLocal {
                        tileButton(muted ? .volumeOff : .volume, "Mute for me", on: muted) { muted.toggle(); CallAudio.setUserMuted(t.id, muted); applyVolumes() }
                    }
                    if t.video != nil {
                        let filled = t.fill == true
                        tileButton(filled ? .collapse : .expand, filled ? "Fit to tile" : "Fill tile", on: filled) { onFill(!filled); dismiss() }
                    }
                    if !t.isLocal {
                        tileButton(silenced ? .volumeOff : .volume, "Entrance sound", on: !silenced) { silenced.toggle(); try? Core.shared.engine.setSetting(key: "call.entrance_muted.\(t.id)", value: silenced ? "true" : "false") }
                    }
                    if t.isLocal, let onNickname { tileButton(.edit, "Nickname") { onNickname(); dismiss() } }
                    tileButton(.you, "Profile") { dismiss(); onProfile() }
                    if !t.isLocal { tileButton(.report, "Report", danger: true) { dismiss(); onReport() } }
                }
                if let mod = moderation, canModerate, !t.isLocal { moderationSection(mod) }
                if let status { ClText(status, Cl.Roles.caption, color: ClDark.Colors.flash) }
            }
            .padding(.horizontal, 16).padding(.top, 18).padding(.bottom, 12)
        }
        .background(ClDark.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
        .onAppear {
            muted = CallAudio.userMuted(t.id); vol = CallAudio.userVolume(t.id)
            silenced = Core.shared.engine.setting(key: "call.entrance_muted.\(t.id)") == "true"
        }
    }

    private func tileButton(_ icon: ClIcon, _ label: String, on: Bool = false, danger: Bool = false, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 5) {
                ClIconView(icon: icon, size: 19, color: danger ? ClDark.Colors.flash : on ? ClDark.Colors.lume : ClDark.Colors.text)
                ClText(label, Cl.Roles.caption, color: danger ? ClDark.Colors.flash : ClDark.Colors.text, align: .center, lines: 2)
            }
            .frame(maxWidth: .infinity, minHeight: 64)
            .background(RoundedRectangle(cornerRadius: 12).fill(on ? ClDark.Colors.lume.opacity(0.14) : Color.white.opacity(0.05)))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(on ? ClDark.Colors.lume.opacity(0.45) : Color.white.opacity(0.06), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(on ? "On" : "Off")
    }

    @ViewBuilder private func moderationSection(_ mod: Moderation) -> some View {
        let e = Core.shared.engine
        let info = e.callsChannelInfo(serverId: mod.serverId, channelId: mod.channelId)
        let m = mod.member
        let name = m.name ?? "Someone"
        let room: String? = mod.callId ?? { if case let .voice(_, ch, sid) = CallManager.shared.activeSource, ch == mod.channelId { return sid }; return nil }()
        if m.userId != e.userId(), info?.canModerateMedia == true || info?.canManageMembers == true {
            VStack(alignment: .leading, spacing: 0) {
                // The rows carry their own 20 pt insets (the section is pulled out by 16); the rule and the label line up with the grid.
                Rectangle().fill(ClDark.Colors.border).frame(height: 1).padding(.vertical, 4).padding(.horizontal, 16)
                ClText("MODERATION", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 4).padding(.horizontal, 16)
                if info?.canModerateMedia == true {
                    let ms = e.voiceModerationOf(serverId: mod.serverId, userId: m.userId)
                    ModCheckRow(icon: .micOff, label: "Server mute", initial: m.serverMuted || (ms?.mutedUntilMs ?? 0) > 0) { on in try await e.serverCallMute(serverId: mod.serverId, userId: m.userId, trackType: "audio", muted: on, roomName: room) } onError: { status = $0 }
                    ModCheckRow(icon: .headphonesOff, label: "Server deafen", initial: m.serverDeafened || (ms?.deafenedUntilMs ?? 0) > 0) { on in try await e.serverCallMute(serverId: mod.serverId, userId: m.userId, trackType: "deafen", muted: on, roomName: room) } onError: { status = $0 }
                    if m.camera { ModCheckRow(icon: .videoOff, label: "Disable video", initial: false) { on in try await e.serverCallMute(serverId: mod.serverId, userId: m.userId, trackType: "video", muted: on, roomName: room) } onError: { status = $0 } }
                    if m.screenShare { ModCheckRow(icon: .screenShareOff, label: "Disable screen share", initial: false) { on in try await e.serverCallMute(serverId: mod.serverId, userId: m.userId, trackType: "screenshare", muted: on, roomName: room) } onError: { status = $0 } }
                }
                if info?.canManageMembers == true {
                    if let callId = mod.callId {
                        CallMenuItem(icon: .forward, label: "Move to…") { moveOpen.toggle() }
                        if moveOpen {
                            let huddles = (e.serverLayout(serverId: mod.serverId)?.channels ?? []).filter { $0.kind == "huddle" }
                            ForEach(huddles, id: \.channelId) { h in
                                ForEach(e.huddleCalls(huddleId: h.channelId).filter { $0.callId != callId }, id: \.callId) { c in
                                    CallMenuItem(icon: .volume, label: "\(c.name.isEmpty ? h.name : c.name) (\(c.members.count))") { run("Moved \(name)") { try await e.callMoveMember(userId: m.userId, toCallId: c.callId, toHuddleId: nil) } }.padding(.leading, 30)
                                }
                                CallMenuItem(icon: .plus, label: "New call in \(h.name)") { run("Moved \(name)") { try await e.callMoveMember(userId: m.userId, toCallId: nil, toHuddleId: h.channelId) } }.padding(.leading, 30)
                            }
                        }
                    }
                    CallMenuItem(icon: .phoneHangUp, label: "Disconnect", danger: true) { confirm = true }
                }
            }
            .padding(.horizontal, -16) // the rows carry their own 20 pt insets
            .task { if info?.canModerateMedia == true { _ = try? await e.voiceModerationRefresh(serverId: mod.serverId) } }
            .alert(callDisconnectCopy(name: name)[0], isPresented: $confirm) {
                Button(callDisconnectCopy(name: name)[2], role: .destructive) { run("Disconnected \(name)") { try await e.callDisconnectMember(userId: m.userId, callId: mod.callId, channelId: mod.callId == nil ? mod.channelId : nil) } }
                Button("Cancel", role: .cancel) {}
            } message: { Text(callDisconnectCopy(name: name)[1]) }
        }
    }

    private func run(_ ok: String, _ f: @escaping () async throws -> Void) {
        Task { do { try await f(); CallManager.shared.notice = ok; dismiss() } catch { status = errorText(error) } }
    }
}

/// Desktop tile menu "Screen Audio" slider + "Mute Stream": the share's sound is its own stream, separate from the person's voice.
struct ShareAudioSlot: View {
    let tile: CallRoom.Tile
    @State private var vol: Float
    @State private var muted: Bool
    init(tile: CallRoom.Tile) { self.tile = tile; _vol = State(initialValue: CallAudio.shareVolume(tile.id)); _muted = State(initialValue: CallAudio.shareMuted(tile.id)) }
    private func apply() { if case let .inCall(room, _, _, _) = CallManager.shared.state { room.reapplyVolumes() } }
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 10) {
                ClIconView(icon: .screenShare, size: 18, color: ClDark.Colors.muted)
                ClSlider(value: Double(vol), onChange: { vol = Float($0); CallAudio.setShareVolume(tile.id, vol); apply() }, min: 0, max: 200, step: 5, resetValue: 100, label: "\(tile.name) share volume")
                    .disabled(muted).accessibilityLabel("\(tile.name) screen audio volume").accessibilityValue("\(Int(vol)) percent")
                ClText("\(Int(vol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 48, alignment: .trailing)
            }
            HStack {
                VStack(alignment: .leading, spacing: 0) {
                    ClText("Mute Stream", Cl.Roles.body)
                    ClText("Silences the screen share's sound only.", Cl.Roles.caption, tone: .tertiary)
                }
                Spacer()
                ClToggle(isOn: Binding(get: { muted }, set: { muted = $0; CallAudio.setShareMuted(tile.id, $0); apply() }))
            }
        }
        .padding(.horizontal, 20).padding(.vertical, 4)
    }
}

/// Per-person volume (0–200 %, step 5, remembered on this phone) and "Mute for me" — the
/// call-audio lane's per-user playback chain (`CallAudio.userVolume` / `userMuted`). Only changes
/// what you hear.
struct TileVolumeSlot: View {
    let tile: CallRoom.Tile
    @State private var vol: Float
    @State private var muted: Bool

    init(tile: CallRoom.Tile) {
        self.tile = tile
        _vol = State(initialValue: CallAudio.userVolume(tile.id))
        _muted = State(initialValue: CallAudio.userMuted(tile.id))
    }

    private func apply() {
        if case let .inCall(room, _, _, _) = CallManager.shared.state { room.reapplyVolumes() }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 10) {
                ClIconView(icon: .volume, size: 18, color: ClDark.Colors.muted)
                ClSlider(value: Double(vol), onChange: { vol = Float($0); CallAudio.setUserVolume(tile.id, vol); apply() }, min: 0, max: 200, step: 5, resetValue: 100, enabled: !muted, label: "\(tile.name) volume")
                ClText("\(Int(vol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 48, alignment: .trailing)
                    .onTapGesture(count: 2) { vol = 100; CallAudio.setUserVolume(tile.id, 100); apply() } // reset to 100 %
            }
            HStack {
                VStack(alignment: .leading, spacing: 0) {
                    ClText("Mute for me", Cl.Roles.body)
                    ClText("They still hear you.", Cl.Roles.caption, tone: .tertiary)
                }
                Spacer()
                ClToggle(isOn: Binding(get: { muted }, set: { muted = $0; CallAudio.setUserMuted(tile.id, $0); apply() }), label: nil)
                    .environment(\.clRowLabel, "Mute \(tile.name) for me")
            }
            .frame(minHeight: 52)
        }
        .padding(.horizontal, 20).padding(.vertical, 4)
    }
}

/// True when something besides the earpiece and loudspeaker can carry the call (Bluetooth,
/// headset, USB, AirPlay, car): then the speaker control opens the route sheet.
func callExternalRouteAvailable() -> Bool {
    let s = AVAudioSession.sharedInstance()
    let builtIn: Set<AVAudioSession.Port> = [.builtInMic, .builtInReceiver, .builtInSpeaker]
    let outs = s.currentRoute.outputs.contains { !builtIn.contains($0.portType) }
    let ins = (s.availableInputs ?? []).contains { !builtIn.contains($0.portType) }
    return outs || ins
}

struct E2eeLine: View {
    let e: CallRoom.E2ee
    var body: some View {
        let (icon, text, tint): (ClIcon, String, Color) = {
            switch e {
            case .ok: return (.lock, "Encrypted", ClDark.Colors.lume)
            case .pending: return (.lock, "Securing…", ClDark.Colors.glow)
            case .failed: return (.shieldAlert, "Can't decrypt", ClDark.Colors.danger)
            }
        }()
        HStack(spacing: 3) {
            ClIconView(icon: icon, size: 11, color: tint)
            ClText(text, Cl.Roles.caption, color: tint, lines: 1)
        }
    }
}

/// The console's "More" (calls-ux-2 L10, Android CallMenus twin): Audio output…, Camera quality…, the mic / output sliders,
/// Call options… (server calls), Call stats. Flip (own tile), Voice & Video settings, Everyone in the call, Rotate screen and the
/// Layout radio left this menu (layout = tap a picture to focus it).
struct CallMoreSheet: View {
    let onStats: () -> Void
    var onRoute: () -> Void = {}
    var onCameraQuality: (() -> Void)? = nil
    var onCallOptions: (() -> Void)? = nil
    var onReport: (() -> Void)? = nil
    @State private var micVol = CallAudio.micVolume()
    @State private var outVol = CallAudio.speakerVolume()
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            CallMenuItem(icon: .speaker, label: "Audio output…") { dismiss(); onRoute() }
            if let onCameraQuality { CallMenuItem(icon: .video, label: "Camera quality…") { dismiss(); onCameraQuality() } }
            // Desktop ControlBar mic / speaker menus: volume without leaving the call.
            VStack(spacing: 2) {
                HStack(spacing: 10) {
                    ClIconView(icon: .mic, size: 18, color: ClDark.Colors.muted)
                    ClSlider(value: Double(micVol), onChange: { micVol = Float($0); CallAudio.setMicVolume(micVol) }, min: 0, max: 200, step: 5, resetValue: 100, label: "Microphone volume")
                    ClText("\(Int(micVol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 48, alignment: .trailing)
                }
                HStack(spacing: 10) {
                    ClIconView(icon: .volume, size: 18, color: ClDark.Colors.muted)
                    ClSlider(value: Double(outVol), onChange: { outVol = Float($0); CallAudio.setSpeakerVolume(outVol); if case let .inCall(room, _, _, _) = CallManager.shared.state { room.reapplyVolumes() } }, min: 0, max: 200, step: 5, resetValue: 100, label: "Output volume")
                    ClText("\(Int(outVol))%", Cl.Roles.monoSm, tone: .secondary).frame(width: 48, alignment: .trailing)
                }
            }.padding(.horizontal, 20).padding(.vertical, 4)
            if let onCallOptions { CallMenuItem(icon: .settings, label: "Call options…") { dismiss(); onCallOptions() } }
            CallMenuItem(icon: .signal, label: "Call stats") { dismiss(); onStats() }
            if let onReport { CallMenuItem(icon: .send, label: "Report call quality…") { dismiss(); onReport() } }
        }
        .padding(.top, 8).padding(.bottom, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// In-call camera quality (Android CameraQualitySheet): the same choice as Settings › Voice & Video, applied to the running camera.
struct CameraQualitySheet: View {
    let call: CallRoom
    @Environment(\.dismiss) private var dismiss
    @State private var pick = Core.shared.engine.setting(key: "voice.camera_quality") ?? "auto"
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ClText("Camera quality", Cl.Roles.title)
            ClText("Higher sizes use more battery and data. Auto steps down by itself when the phone is hot or the connection is poor.", Cl.Roles.caption, tone: .tertiary).padding(.bottom, 8)
            ForEach([("auto", "Auto (best your camera does)"), ("1440p", "1440p"), ("1080p", "1080p"), ("720p", "720p"), ("480p", "480p")], id: \.0) { id, label in
                Button {
                    pick = id; try? Core.shared.engine.setSetting(key: "voice.camera_quality", value: id)
                    Task { await call.applyCameraQuality() }; dismiss()
                } label: {
                    HStack { ClText(label, Cl.Roles.bodyStrong).frame(maxWidth: .infinity, alignment: .leading); if id == pick { ClIconView(icon: .check, size: 18, color: ClDark.Colors.lume) } }
                        .padding(.horizontal, 12).frame(minHeight: 52)
                        .background(id == pick ? ClDark.Colors.lume.opacity(0.12) : .clear, in: RoundedRectangle(cornerRadius: 12))
                        .contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityAddTraits(id == pick ? [.isSelected, .isButton] : .isButton)
            }
        }
        .padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// "Call options…" for a server call (Android InCallServerCallSheet): rename / copy the call id / end it for everyone, as the
/// call card allows. Voice channels have no call card: just the channel id.
struct InCallOptionsSheet: View {
    let serverId: String
    let channelId: String
    let callId: String?
    @Environment(\.dismiss) private var dismiss
    @State private var renaming = false
    @State private var ending = false
    @State private var draft = ""
    @State private var error: String?
    var body: some View {
        let e = Core.shared.engine
        let card = callId.flatMap { e.huddleCallCard(serverId: serverId, channelId: channelId, callId: $0) }
        VStack(alignment: .leading, spacing: 0) {
            ClText("Call options", Cl.Roles.title).padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 8)
            if card?.canRename == true { CallMenuItem(icon: .edit, label: "Rename call…") { draft = ""; renaming = true } }
            CallMenuItem(icon: .copy, label: callId == nil ? "Copy channel ID" : "Copy call ID") { UIPasteboard.general.string = callId ?? channelId; CallManager.shared.notice = callId == nil ? "Channel ID copied" : "Call ID copied"; dismiss() }
            if card?.canEnd == true { CallMenuItem(icon: .phoneHangUp, label: "End call for everyone…", danger: true) { ending = true } }
            if let error { ClText(error, Cl.Roles.caption, tone: .careful).padding(.horizontal, 20) }
        }
        .padding(.bottom, 12).frame(maxWidth: .infinity, alignment: .leading)
        .alert("Rename call", isPresented: $renaming) {
            TextField("Call name", text: $draft)
            Button("Rename") { let t = String(draft.trimmingCharacters(in: .whitespacesAndNewlines).prefix(60)); if let c = callId, !t.isEmpty { Task { do { try await e.huddleRename(callId: c, name: t); CallManager.shared.notice = "Call renamed"; dismiss() } catch { self.error = errorText(error) } } } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Everyone in the call sees the new name.") }
        .alert("End call for everyone?", isPresented: $ending) {
            Button("End Call", role: .destructive) { if let c = callId { Task { do { try await e.huddleEnd(callId: c); await MainActor.run { dismiss(); CallManager.shared.endedForEveryone(c, byMe: true) } } catch { self.error = errorText(error) } } } }
            Button("Cancel", role: .cancel) {}
        }
    }
}

private struct UnusedLayoutChoice: View {
    var body: some View { EmptyView() }
    private func choice(_ icon: ClIcon, _ title: String, _ sub: String, _ selected: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 14) {
                ClIconView(icon: icon, size: 18, color: selected ? ClDark.Colors.lume : ClDark.Colors.muted)
                VStack(alignment: .leading, spacing: 0) {
                    ClText(title, Cl.Roles.body, color: selected ? ClDark.Colors.lume : nil)
                    ClText(sub, Cl.Roles.caption, tone: .tertiary)
                }
                Spacer()
                if selected { ClIconView(icon: .check, size: 18, color: ClDark.Colors.lume) }
            }
            .padding(.horizontal, 20).padding(.vertical, 8).frame(minHeight: 56).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(title), \(sub)")
        .accessibilityAddTraits(selected ? AccessibilityTraits([.isButton, .isSelected]) : AccessibilityTraits.isButton)
    }
}

/// Call stats — desktop CallStatsPill + StreamStatsHud as a sheet: your connection quality, and per
/// person their connection and encryption. Local only; nothing here is sent anywhere.
///
/// TODO(mac): the Android sheet also shows round trip, resolution, frame rate, codec, bitrate,
/// loss and jitter (WebRTC getStats). LiveKit Swift 2.18's statistics surface (`Track.statistics` /
/// a `TrackDelegate` statistics callback after enabling stats reporting) could not be verified
/// without building on a Mac, so this sheet stays to what `Participant.connectionQuality` and the
/// E2EE state give. Add a `StreamLine` per track here once the API is confirmed.
struct CallStatsSheet: View {
    @ObservedObject var call: CallRoom

    var body: some View {
        let tiles = call.tiles
        let me = tiles.first { $0.isLocal }
        let others = tiles.filter { !$0.isLocal }
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ClText("Call stats", Cl.Roles.title)
                section("Your connection") {
                    HStack(spacing: 8) {
                        SignalBars(q: me?.quality ?? .unknown, size: 16)
                        ClText(qualityLabel(me?.quality ?? .unknown), Cl.Roles.bodyStrong)
                        Spacer()
                    }
                    // calls-3 #2 (Android twin): where the sound REALLY goes (read back from the audio session), and in red
                    // what was asked for when the two differ; the camera's last problem when there was one.
                    HStack(spacing: 4) {
                        ClText("Audio output: \(routeLabel(call.actualRoute))", Cl.Roles.caption, tone: .secondary)
                        if call.speakerAsked != (call.actualRoute == "speaker"), call.actualRoute == "speaker" || call.actualRoute == "earpiece" {
                            ClText("(asked for \(call.speakerAsked ? "Speaker" : "Earpiece"))", Cl.Roles.caption, color: ClDark.Colors.danger)
                        }
                    }
                    if let p = call.cameraProblem { ClText("Camera: \(p)", Cl.Roles.caption, color: ClDark.Colors.danger) }
                }
                ForEach(others) { t in
                    section(t.name) {
                        HStack(spacing: 8) {
                            SignalBars(q: t.quality, size: 14)
                            ClText(qualityLabel(t.quality), Cl.Roles.caption, tone: .secondary)
                            Spacer()
                            E2eeLine(e: t.e2ee)
                        }
                    }
                }
                if others.isEmpty { ClText("Nobody else is in the call yet.", Cl.Roles.caption, tone: .tertiary) }
                ClText("Stats stay on this device.", Cl.Roles.caption, tone: .tertiary)
            }
            .padding(.horizontal, 20).padding(.vertical, 20)
        }
        .background(ClDark.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
    }

    private func routeLabel(_ r: String) -> String {
        switch r { case "speaker": return "Speaker"; case "earpiece": return "Earpiece"; case "wired": return "Headphones"; case "bluetooth": return "Bluetooth"; default: return "Unknown" }
    }

    private func section<C: View>(_ title: String, @ViewBuilder _ content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ClText(title, Cl.Roles.caption, tone: .tertiary, lines: 1, uppercase: true)
            content()
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.white.opacity(0.06), lineWidth: 1))
    }
}

/// The strip above the stage for states that need words (desktop puts them where "Reconnecting…"
/// sits): reconnecting, listen-only, and someone whose media cannot be decrypted (named — "someone"
/// is not actionable; desktop CallEncryptionIndicator 'mixed').
struct CallNotices: View {
    let reconnecting: Bool
    let listenOnly: Bool
    let undecryptable: [String]
    let speakDenied: String

    var body: some View {
        VStack(spacing: 0) {
            if reconnecting { notice(.refresh, "Reconnecting… your call will pick up where it left off.", ClDark.Colors.glow) }
            if listenOnly { notice(.micOff, "Listen only — \(speakDenied).", ClDark.Colors.muted) }
            if !undecryptable.isEmpty {
                let who: String = {
                    switch undecryptable.count {
                    case 1: return undecryptable[0]
                    case 2: return "\(undecryptable[0]) and \(undecryptable[1])"
                    default: return "\(undecryptable[0]) and \(undecryptable.count - 1) others"
                    }
                }()
                notice(.shieldAlert, "Can't decrypt \(who)'s audio or video. Nothing unencrypted is ever played — ask them to rejoin.", ClDark.Colors.danger)
            }
        }
    }

    private func notice(_ icon: ClIcon, _ text: String, _ tint: Color) -> some View {
        HStack(spacing: 8) {
            ClIconView(icon: icon, size: 14, color: tint)
            ClText(text, Cl.Roles.caption, color: ClDark.Colors.muted).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(tint.opacity(0.3), lineWidth: 1))
        .padding(.horizontal, 12).padding(.vertical, 4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
    }
}

/// Desktop selfParticipantMenu "Change Nickname" (server calls): the member's nickname for this server only.
struct CallNicknameSheet: View {
    let serverId: String
    @State private var nick = ""
    @State private var error: String?
    @State private var saving = false
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ClText("Change Nickname", Cl.Roles.title)
            TextField("Your username", text: Binding(get: { nick }, set: { nick = String($0.prefix(32)); error = nil })).textFieldStyle(.roundedBorder)
            ClText("\(nick.count)/32 · Leave empty to go back to your username. Only applies to this server.", Cl.Roles.caption, tone: .tertiary)
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack { Spacer(); ClButton("Cancel", variant: .ghost) { dismiss() }
                ClButton("Save") { Task { saving = true
                    do { try await Core.shared.engine.setMyNickname(serverId: serverId, nickname: nick.trimmingCharacters(in: .whitespaces).isEmpty ? nil : nick.trimmingCharacters(in: .whitespaces)); dismiss() }
                    catch { self.error = "\(error.localizedDescription)" }
                    saving = false } }.disabled(saving) }
        }
        .padding(20)
        .task { nick = (try? await Core.shared.engine.myNickname(serverId: serverId)) ?? "" }
        .background(ClDark.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
    }
}
