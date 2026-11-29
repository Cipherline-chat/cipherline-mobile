import LiveKit
import SwiftUI

/// The in-call stage (desktop SidebarConference grid + fullscreenCallLayout stage/strip +
/// ParticipantCard / VideoTile), adapted to a phone. Mirrors Android `calls/CallTiles.kt`:
///  - Grid: 1 = one big tile; 2 = stacked (side by side in landscape); 3–4 = 2×2 (a lone last
///    tile spans the row); 5–6 = 2×3 (3×2 landscape); more scroll at a readable tile height.
///  - Focus: one big tile (focused, pinned, or the active speaker in Speaker view) with the others
///    in a strip — under it in portrait, beside it in landscape. People without video in the strip
///    are the desktop AudioOnlyStrip.

/// How the stage is laid out (desktop: grid vs the fullscreen stage + strip).
enum CallLayout { case grid, speaker }

/// Everything a tile needs besides the LiveKit tile: server roster state + display extras.
struct TileExtras {
    let member: VoiceMemberFfi?
    let nameColor: Color?
    let pinned: Bool
}

/// Grid columns for `n` tiles.
func gridColumns(_ n: Int, landscape: Bool) -> Int {
    if !landscape {
        return n <= 2 ? 1 : 2
    }
    switch n {
    case ...1: return 1
    case 2: return 2
    case 3: return 3
    case 4: return 2
    case 5, 6: return 3
    default: return 4
    }
}

struct GridStage: View {
    let tiles: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onTap: (CallRoom.Tile) -> Void
    let onLongPress: (CallRoom.Tile) -> Void
    var onFullscreen: (CallRoom.Tile) -> Void = { _ in }
    @ClReduceMotion private var reduce

    var body: some View {
        GeometryReader { geo in
            let n = tiles.count
            let cols = gridColumns(n, landscape: landscape)
            let rows = max(1, (n + cols - 1) / cols)
            let gap: CGFloat = 8
            let fit = (geo.size.height - gap * CGFloat(rows - 1)) / CGFloat(rows)
            // Fill the stage while it reads well; past that the grid scrolls at a fixed height.
            let minH: CGFloat = landscape ? 120 : 150
            let h = max(fit, minH)
            let scrolls = fit < minH
            // A lone tile on the last row spans it (3 → 2 + 1 wide), so nothing floats half-width.
            let loneLast = cols > 1 && n > 1 && n % cols == 1
            let chunked: [[CallRoom.Tile]] = stride(from: 0, to: n, by: cols).map { Array(tiles[$0 ..< min($0 + cols, n)]) }
            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: gap) {
                    ForEach(Array(chunked.enumerated()), id: \.offset) { idx, row in
                        HStack(spacing: gap) {
                            ForEach(row) { t in
                                ParticipantTile(tile: t, extras: extras(t), large: cols == 1 || n <= 2, focused: false,
                                                onTap: { onTap(t) }, onLongPress: { onLongPress(t) }, onFullscreen: { onFullscreen(t) })
                                    .frame(maxWidth: .infinity)
                            }
                            if row.count < cols && !(loneLast && idx == chunked.count - 1) {
                                ForEach(0 ..< (cols - row.count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity) }
                            }
                        }
                        .frame(height: h)
                    }
                }
                .frame(maxWidth: .infinity, minHeight: geo.size.height, alignment: scrolls ? .top : .center)
                // Join / leave: the others glide to their new cells (Reduce Motion: none).
                .animation(reduce ? nil : .cl(Cl.Easings.standard, Cl.Timings.viewEnter), value: tiles.map(\.id))
            }
        }
    }
}

struct FocusStage: View {
    let stage: CallRoom.Tile
    let rest: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onTapStage: () -> Void
    let onTap: (CallRoom.Tile) -> Void
    let onLongPress: (CallRoom.Tile) -> Void
    var onFullscreen: (CallRoom.Tile) -> Void = { _ in }
    /// Which identities are on screen (stage + the strip items in view) — they get video.
    var onVisible: (Set<String>) -> Void = { _ in }
    @State private var shown = Set<String>()

    private func strip(_ t: CallRoom.Tile) -> some View {
        ParticipantTile(tile: t, extras: extras(t), large: false, focused: false, onTap: { onTap(t) }, onLongPress: { onLongPress(t) }, onFullscreen: { onFullscreen(t) })
            .onAppear { shown.insert(t.id) }
            .onDisappear { shown.remove(t.id) }
    }

    var body: some View {
        let gap: CGFloat = 8
        let key = stage.id + "|" + shown.sorted().joined(separator: ",")
        Group {
            if landscape {
                HStack(spacing: gap) {
                    ParticipantTile(tile: stage, extras: extras(stage), large: true, focused: true, onTap: onTapStage, onLongPress: { onLongPress(stage) }, onFullscreen: { onFullscreen(stage) })
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    if !rest.isEmpty {
                        ScrollView(.vertical, showsIndicators: false) {
                            LazyVStack(spacing: gap) { ForEach(rest) { t in strip(t).frame(height: 100) } }
                        }
                        .frame(width: 168)
                    }
                }
            } else {
                VStack(spacing: gap) {
                    ParticipantTile(tile: stage, extras: extras(stage), large: true, focused: true, onTap: onTapStage, onLongPress: { onLongPress(stage) }, onFullscreen: { onFullscreen(stage) })
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    if !rest.isEmpty {
                        ScrollView(.horizontal, showsIndicators: false) {
                            LazyHStack(spacing: gap) { ForEach(rest) { t in strip(t).frame(width: 132, height: 116) } }
                        }
                        .frame(height: 116)
                    }
                }
            }
        }
        .task(id: key) { onVisible(Set([stage.id]).union(shown)) }
    }
}

/// One participant. No video: desktop ParticipantCard — the round avatar in the speaking ring
/// (grows 5 % while talking; not under Reduce Motion), dimmed when muted / deafened, a red badge
/// for mute / deafen, the name pill (role colour in servers) under it. Video: the picture fills the
/// tile, the name rides in a corner pill, the speaking ring is the tile's rim. Corner chrome: a pin
/// when pinned, the signal bars when the link is poor, and the per-person encryption state while it
/// is not settled ("Securing…" amber, "Can't decrypt" red — never a plaintext fallback).
struct ParticipantTile: View {
    let tile: CallRoom.Tile
    let extras: TileExtras
    let large: Bool
    let focused: Bool
    let onTap: () -> Void
    let onLongPress: () -> Void
    /// Video / share tiles: the fullscreen button and double-tap.
    var onFullscreen: (() -> Void)? = nil
    @ClReduceMotion private var reduce

    var body: some View {
        let t = tile
        let m = extras.member
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        let name = t.isLocal ? "You" : t.name
        let deafened = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
        let speaking = t.speaking && !muted && !deafened
        let serverMod = m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened
        let poor = !t.isLocal && (t.quality == .poor || t.quality == .lost)
        ZStack {
            ClDark.Colors.deep
            if let v = t.video {
                FirstFrameVideo(track: v, fill: t.fill ?? false, mirror: t.mirror, userId: t.isLocal ? (Core.shared.me ?? t.id) : t.id, name: t.name, remote: !t.isLocal,
                                latch: t.isShare && !DevHooks.shareOld) // DEV: the pre-fix behaviour switch (before/after counts), Debug only
                    .background(ShareSizeReport(on: t.isShare && !t.isLocal, sid: (v as? Track)?.sid?.stringValue))
                VStack {
                    Spacer()
                    HStack {
                        HStack(spacing: 4) {
                            if deafened { ClIconView(icon: .headphonesOff, size: 12, color: CallLook.selfRed) }
                            else if muted { ClIconView(icon: .micOff, size: 12, color: CallLook.selfRed) }
                            if t.isShare { ClIconView(icon: .screenShare, size: 12, color: ClDark.Colors.muted) }
                            ClText(name, Cl.Roles.tooltip, color: extras.nameColor ?? CallLook.cardText, lines: 1)
                        }
                        .padding(.horizontal, 10).padding(.vertical, 4)
                        .background(Color.black.opacity(0.45), in: Capsule())
                        Spacer()
                    }
                }
                .padding(8)
            } else {
                GeometryReader { geo in
                    let avatar = min(max(min(geo.size.width, geo.size.height) * 0.42, 36), large ? 112 : 72)
                    VStack(spacing: avatar > 64 ? 12 : 6) {
                        SpeakingAvatar(userId: t.id, name: t.name, size: avatar, speaking: speaking, dimmed: muted || deafened, glow: avatar > 64 ? 16 : 8)
                            .scaleEffect(speaking && !reduce ? 1.05 : 1)
                            .animation(reduce ? nil : .cl(Cl.Easings.standard, Cl.Timings.viewEnter), value: speaking)
                            .overlay(alignment: .bottomTrailing) {
                                if deafened || muted {
                                    ClIconView(icon: deafened ? .headphonesOff : .micOff, size: avatar > 64 ? 14 : 10, color: .white)
                                        .frame(width: avatar > 64 ? 28 : 20, height: avatar > 64 ? 28 : 20)
                                        .background(serverMod ? CallLook.serverRed : ClDark.Colors.flash, in: Circle())
                                        .overlay(Circle().strokeBorder(ClDark.Colors.abyss, lineWidth: 2))
                                }
                            }
                        ClText(name, Cl.Roles.tooltip, color: extras.nameColor ?? CallLook.cardText, lines: 1)
                            .padding(.horizontal, 10).padding(.vertical, 3)
                            .background(Color.white.opacity(0.05), in: Capsule())
                        if t.videoHidden { ClText("Video hidden", Cl.Roles.tooltip, color: ClDark.Colors.faint, lines: 1) }
                        // Desktop ScreenShareGate: a share is opt-in to VIEW.
                        if t.shareGate { WatchGate(tile: t, compact: false) }
                    }
                    .padding(8)
                    .frame(width: geo.size.width, height: geo.size.height)
                }
            }
            // A person on camera who is ALSO sharing: the share is still behind its Watch gate.
            if t.shareGate, t.video != nil { VStack { Spacer(); WatchGate(tile: t, compact: true).padding(.bottom, 8) } }
            // Who is watching this share (desktop ViewerCountBadge).
            // ios-call-pass: on the share itself (and on your own tile while you share) — not on the sharer's CAMERA tile too.
            if (t.isShare || (t.isLocal && t.sharing)) && !t.viewers.isEmpty {
                VStack { HStack {
                    HStack(spacing: 4) { ClIconView(icon: .eye, size: 12, color: ClDark.Colors.glow); ClText("\(t.viewers.count)", Cl.Roles.tooltip, color: ClDark.Colors.glow) }
                        .padding(.horizontal, 8).padding(.vertical, 4).background(Color.black.opacity(0.5), in: Capsule())
                        .accessibilityElement(children: .ignore).accessibilityLabel("\(t.viewers.count) watching: \(t.viewerNames.joined(separator: ", "))")
                    Spacer() }.padding(.leading, extras.pinned ? 40 : 8).padding(.top, 8); Spacer() }
            }
            // Your own tile: Flip instead of fullscreen (you are not a source to watch).
            if t.isLocal, t.video != nil, !t.isShare {
                VStack {
                    Spacer()
                    HStack {
                        Spacer()
                        Button { if case let .inCall(room, _, _, _) = CallManager.shared.state { Task { await room.flipCamera() } } } label: {
                            Image(systemName: "arrow.triangle.2.circlepath.camera").font(.system(size: 14, weight: .semibold)).foregroundColor(.white)
                                .frame(width: 30, height: 30).background(Color.black.opacity(0.45), in: Circle())
                                .frame(width: 48, height: 48).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Switch between front and back camera")
                    }
                }
            }
            // Fullscreen: a share offers it prominently (reading a screen needs it); a camera discreetly.
            if t.video != nil, !t.isLocal, let onFullscreen {
                VStack {
                    Spacer()
                    HStack {
                        Spacer()
                        Button(action: onFullscreen) {
                            Group {
                                if t.isShare && large {
                                    ClIconView(icon: .expand, size: 13, color: ClDark.Colors.onLume)
                                        .padding(.horizontal, 10).padding(.vertical, 6)
                                        .background(ClDark.Colors.lume, in: Capsule())
                                } else {
                                    ClIconView(icon: .expand, size: 14, color: .white)
                                        .frame(width: 30, height: 30).background(Color.black.opacity(0.45), in: Circle())
                                }
                            }
                            .frame(width: 48, height: 48).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Full screen" + (t.isShare ? " (screen share)" : ""))
                    }
                }
            }
            // Corner chrome: pin (top-left), then the states that need attention (top-right).
            VStack {
                HStack(alignment: .top) {
                    if extras.pinned {
                        ClIconView(icon: .pin, size: 13, color: ClDark.Colors.lume)
                            .frame(width: 24, height: 24)
                            .background(Color.black.opacity(0.45), in: Circle())
                    }
                    Spacer()
                    HStack(spacing: 6) {
                        if t.moderated { TileChip(icon: .shield, label: nil, tint: CallLook.serverRed) }
                        switch t.e2ee {
                        case .pending: TileChip(icon: .lock, label: large ? "Securing…" : nil, tint: ClDark.Colors.glow)
                        case .failed: TileChip(icon: .shieldAlert, label: large ? "Can't decrypt" : nil, tint: ClDark.Colors.danger)
                        case .ok: EmptyView()
                        }
                        if poor {
                            SignalBars(q: t.quality, size: 14)
                                .padding(.horizontal, 6).padding(.vertical, 5)
                                .background(Color.black.opacity(0.45), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                    }
                }
                Spacer()
            }
            .padding(8)
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(Color.white.opacity(0.06), lineWidth: 1))
        // Video tiles: the speaking ring is the rim (desktop VideoTile).
        .overlay(shape.strokeBorder(ClDark.Colors.speakingRing, lineWidth: 3).opacity(t.video != nil && speaking ? 1 : 0)
            .animation(reduce ? nil : .cl(Cl.Easings.standard, Cl.Timings.viewEnter), value: speaking))
        .contentShape(shape)
        .onTapGesture(count: 2) { if t.video != nil && !t.isLocal { onFullscreen?() } else { onTap() } }
        .onTapGesture(perform: onTap)
        .onLongPressGesture(minimumDuration: 0.4, perform: onLongPress)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label(name: name, speaking: speaking, deafened: deafened, muted: muted, poor: poor))
        .accessibilityHint(focused ? "Tap to return to the grid" : "Tap to focus")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(named: "Options for \(name)", onLongPress)
    }

    private func label(name: String, speaking: Bool, deafened: Bool, muted: Bool, poor: Bool) -> String {
        var s = name
        if speaking { s += ", speaking" }
        if deafened { s += ", deafened" } else if muted { s += ", muted" }
        if tile.isShare { s += ", sharing screen" }
        if tile.videoHidden { s += ", video hidden" }
        switch tile.e2ee { case .pending: s += ", securing"; case .failed: s += ", media can't be decrypted"; case .ok: break }
        if poor { s += ", poor connection" }
        if extras.pinned { s += ", pinned" }
        return s
    }
}

private struct TileChip: View {
    let icon: ClIcon
    let label: String?
    let tint: Color
    var body: some View {
        HStack(spacing: 4) {
            ClIconView(icon: icon, size: 12, color: tint)
            if let label { ClText(label, Cl.Roles.tooltip, color: tint, lines: 1) }
        }
        .padding(.horizontal, 8).padding(.vertical, 4)
        .background(Color.black.opacity(0.5), in: Capsule())
    }
}

/// Four rising bars coloured by LiveKit's ConnectionQuality (desktop ping colours).
struct SignalBars: View {
    let q: CallRoom.Quality
    let size: CGFloat
    var body: some View {
        let (lit, color): (Int, Color) = {
            switch q {
            case .excellent: return (4, ClDark.Colors.ok)
            case .good: return (3, ClDark.Colors.ok)
            case .poor: return (2, ClDark.Colors.glow)
            case .lost: return (1, ClDark.Colors.danger)
            case .unknown: return (0, ClDark.Colors.faint)
            }
        }()
        let w = size / 7
        HStack(alignment: .bottom, spacing: w) {
            ForEach(0 ..< 4, id: \.self) { i in
                RoundedRectangle(cornerRadius: w / 2).fill(i < lit ? color : Color.white.opacity(0.18))
                    .frame(width: w, height: size * CGFloat(i + 1) / 4)
            }
        }
        .frame(width: size, height: size, alignment: .bottomLeading)
        .accessibilityHidden(true)
    }
}

func qualityLabel(_ q: CallRoom.Quality) -> String {
    switch q {
    case .excellent: return "Excellent"
    case .good: return "Good"
    case .poor: return "Poor"
    case .lost: return "Connection lost"
    case .unknown: return "Measuring…"
    }
}

/// Outgoing DM call with nobody in yet — desktop JoiningCallView RingingTile: the callee's avatar
/// with soft waves and "Calling…" (static under Reduce Motion).
struct RingingTile: View {
    let userId: String
    let name: String
    @ClReduceMotion private var reduce

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        VStack(spacing: 14) {
            // ios-120-all: the ringing ripple at the display rate (was 30 fps).
            TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 1.0 / 30), paused: reduce)) { ctx in
                let wave = reduce ? 0 : ctx.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.8) / 1.8
                ZStack {
                    ForEach(0 ..< 2, id: \.self) { k in
                        let p = reduce ? 0.5 : (wave + Double(k) * 0.5).truncatingRemainder(dividingBy: 1)
                        Circle().stroke(ClDark.Colors.lume.opacity(0.35 * (1 - p)), lineWidth: 2)
                            .frame(width: 96 + 52 * p, height: 96 + 52 * p)
                    }
                    ClAvatar(id: userId, name: name, size: 96)
                }
                .frame(width: 148, height: 148)
            }
            ClText(name, Cl.Roles.title, align: .center, lines: 1)
            ClText("Calling…", Cl.Roles.caption, color: ClDark.Colors.faint)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(ClDark.Colors.deep, in: shape)
        .overlay(shape.strokeBorder(Color.white.opacity(0.06), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Calling \(name)")
    }
}


/// Desktop ScreenShareGate: "X is sharing their screen" + Watch (the share is not received until chosen).
struct WatchGate: View {
    let tile: CallRoom.Tile
    let compact: Bool
    var body: some View {
        VStack(spacing: 6) {
            if !compact { ClText("is sharing their screen", Cl.Roles.tooltip, color: ClDark.Colors.muted, lines: 1) }
            Button {
                if case let .inCall(room, _, _, _) = CallManager.shared.state { room.watchShare(tile.id) }
            } label: {
                HStack(spacing: 6) {
                    ClIconView(icon: .eye, size: 14, color: ClDark.Colors.onLume)
                    ClText(compact ? "Watch screen" : "Watch", Cl.Roles.tooltip, color: ClDark.Colors.onLume)
                }
                .padding(.horizontal, 14).padding(.vertical, 6).frame(minHeight: 36)
                .background(ClDark.Colors.lume, in: Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Watch \(tile.name)'s screen share")
        }
    }
}


/// calls-4 twin (Android `CallVideo` onSizeChanged): a remote share reports how big its picture is on screen, in device
/// pixels, so the copy asked of the SFU fits it (CallRoom.reportShareSize / ShareLayerPick).
private struct ShareSizeReport: View {
    let on: Bool
    let sid: String?
    @Environment(\.displayScale) private var scale
    var body: some View {
        GeometryReader { g in
            Color.clear
                .onAppear { report(g.size) }
                .onChange(of: g.size) { new in report(new) }
                .onChange(of: sid) { _ in report(g.size) }
        }
    }
    private func report(_ s: CGSize) {
        guard on, case let .inCall(room, _, _, _) = CallManager.shared.state else { return }
        room.reportShareSize(trackSid: sid, viewW: Int(s.width * scale), viewH: Int(s.height * scale))
    }
}

/// calls-ux-2 B2 (Android renderer guard): a remote picture stays invisible (the person's avatar shows under it) until
/// its first frame is drawn — never a black tile — and a renderer that is attached but has drawn nothing is re-added
/// at 1 s and once more at 2 s (seen on Android: a decoding track drawing nothing until re-attached).
///
/// ios-call-2 #8 (owner: a watched screen share went BLACK in the grid / focus view, never full screen): LiveKit's VideoView
/// sets `isRendering = false` after 2 s without a new frame (a still desktop, a layer switch waiting for a keyframe). This view
/// hid the picture on that, so the tile fell back to the dark avatar card, while full screen (a plain VideoView) kept showing
/// the last frame. Now the hide-until-first-frame is LATCHED per track: once a track has drawn a frame it stays visible for good
/// — in this view and in every view that later shows the same track after a layout change (VideoView redraws the track's
/// cached last frame at once), so recomposition never blanks it either.
@MainActor
enum RenderedTracks {
    private static var seen = Set<ObjectIdentifier>()
    static func has(_ t: VideoTrack) -> Bool { seen.contains(ObjectIdentifier(t)) }
    static func mark(_ t: VideoTrack) { seen.insert(ObjectIdentifier(t)); if seen.count > 64 { seen = [ObjectIdentifier(t)] } }
}

struct FirstFrameVideo: View {
    let track: VideoTrack
    let fill: Bool
    let mirror: Bool
    let userId: String
    let name: String
    var remote = true
    /// Keep the last frame once one has drawn (screen shares). A camera still falls back to the avatar when it freezes.
    var latch = false
    @State private var rendering = false
    @State private var gen = 0
    @State private var latched = false
    var body: some View {
        let shown = !remote || rendering || (latch && (latched || RenderedTracks.has(track)))
        ZStack {
            if !shown { ClAvatar(id: userId, name: name, size: 64) }
            SwiftUIVideoView(track, layoutMode: fill ? .fill : .fit, mirrorMode: mirror ? .mirror : .off, isRendering: $rendering)
                .id(gen)
                .opacity(shown ? 1 : 0)
        }
        .onChange(of: shown) { v in if remote { NSLog("[render] \(latch ? "share" : "video") picture \(v ? "SHOWN" : "HIDDEN")") } }
        .onChange(of: rendering) { r in
            NSLog("[render] \(remote ? "remote" : "local") rendering=\(r) gen=\(gen) latched=\(latched)")
            if r && latch { latched = true; RenderedTracks.mark(track) }
        }
        .task(id: gen) {
            guard remote, gen < 2 else { return }
            try? await Task.sleep(nanoseconds: 1_000_000_000)
            if !Task.isCancelled && !rendering && !(latch && (latched || RenderedTracks.has(track))) { gen += 1 }
        }
    }
}
