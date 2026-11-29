import LiveKit
import SwiftUI
import UIKit

/// Large calls, fullscreen and the self-view. Mirrors Android `calls/CallStage.kt`.
///
/// Small call (≤ 6 others): every remote gets a grid tile (`GridStage`).
/// Large call: video first — screen shares, then cameras — in a PAGED grid (2×2 portrait, 3×2
/// landscape; 1–2 videos stack / sit side by side), never shrunk below a readable size; everyone
/// without video collapses into one avatar strip under it ("+N" opens the participant list). No
/// video at all: a paged avatar grid (12 per page). The latest speaker is promoted onto the page you
/// are on, and anyone speaking off-screen shows in an "X is speaking" chip. Only the tiles on the
/// page receive video (`CallRoom.setVisibleVideo`); everything else is disabled on the SFU.

/// How many others fit the plain grid before the call switches to the large layout.
let smallCallMax = 6

struct StagePlan {
    let videos: [CallRoom.Tile]
    let audio: [CallRoom.Tile]
}

/// Shares first, then cameras in join order with the latest speaker promoted into `firstPage`.
func planStage(_ remotes: [CallRoom.Tile], firstPage: Int) -> StagePlan {
    // Your own tile rides along with 2+ others (calls-polish #1): your camera takes the last slot of
    // the first page so you always see what you send; without a camera you lead the audio strip.
    let me = remotes.first(where: \.isLocal)
    let others = remotes.filter { !$0.isLocal }
    let shares = others.filter { $0.video != nil && $0.isShare }
    var cams = others.filter { $0.video != nil && !$0.isShare }
    let selfCam = (me?.video != nil) ? me : nil
    let camSlots = max(firstPage - shares.count - (selfCam != nil ? 1 : 0), 1)
    if let latest = cams.max(by: { $0.lastSpokeAt < $1.lastSpokeAt }), latest.lastSpokeAt > 0 {
        let slot = camSlots - 1
        if let idx = cams.firstIndex(where: { $0.id == latest.id }), idx > slot {
            cams.remove(at: idx)
            cams.insert(latest, at: min(slot, cams.count))
        }
    }
    var videos = shares + cams
    if let mine = selfCam { videos.insert(mine, at: min(max(firstPage - 1, 0), videos.count)) }
    // Stable sort: speaking first, join order otherwise.
    let quiet = others.filter { $0.video == nil }
    let audio = quiet.filter(\.speaking) + quiet.filter { !$0.speaking }
    let lead: [CallRoom.Tile] = (me != nil && selfCam == nil) ? [me!] : []
    return StagePlan(videos: videos, audio: lead + audio)
}

func pageSize(landscape: Bool) -> Int { landscape ? 6 : 4 }

private let chipRole = Cl.TypeRole(postScriptName: "Nunito-Bold", size: 12, lineHeight: 16, tracking: 0)

/// The large-call stage. `onVisible` reports which identities are on screen (they get video).
struct BigStage: View {
    let plan: StagePlan
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onTap: (CallRoom.Tile) -> Void
    let onLongPress: (CallRoom.Tile) -> Void
    let onFullscreen: (CallRoom.Tile) -> Void
    let onPeople: () -> Void
    let onVisible: (Set<String>) -> Void
    @State private var page = 0

    var body: some View {
        let videoMode = !plan.videos.isEmpty
        let items = videoMode ? plan.videos : plan.audio
        let per = videoMode ? pageSize(landscape: landscape) : 12
        let pages = max(1, (items.count + per - 1) / per)
        let cur = min(page, pages - 1)
        let onPage = Array(items.dropFirst(cur * per).prefix(per))
        let stripFits = landscape ? 10 : 6
        let visibleIds = Set(onPage.map(\.id)).union(videoMode ? plan.audio.prefix(stripFits).map(\.id) : [])
        let offscreen = (plan.videos + plan.audio).filter { $0.speaking && !$0.micMuted && !visibleIds.contains($0.id) }
        VStack(spacing: 8) {
            TabView(selection: $page) {
                ForEach(0 ..< pages, id: \.self) { i in
                    let slice = Array(items.dropFirst(i * per).prefix(per))
                    Group {
                        if videoMode { VideoPage(slice: slice, extras: extras, landscape: landscape, onTap: onTap, onLongPress: onLongPress, onFullscreen: onFullscreen) }
                        else { AvatarPage(slice: slice, extras: extras, landscape: landscape, onLongPress: onLongPress) }
                    }
                    .padding(.horizontal, 4)
                    .tag(i)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // Landscape: the chip floats top-centre (no row to spare), clear of the tiles' corner chrome.
            .overlay(alignment: .top) {
                if landscape && !offscreen.isEmpty { SpeakingChip(names: offscreen.map(\.name), onTap: onPeople).padding(.top, 6) }
            }
            // Portrait: one fixed row for the page dots, which the "X is speaking" chip takes over while
            // someone off-page talks — a speaker starting never resizes the grid.
            if !landscape {
                ZStack {
                    if !offscreen.isEmpty { SpeakingChip(names: offscreen.map(\.name), onTap: onPeople) }
                    else if pages > 1 { PageDots(pages: pages, current: cur) }
                }
                .frame(height: 30)
            } else if pages > 1 { PageDots(pages: pages, current: cur) }
            if videoMode && !plan.audio.isEmpty { AudioStrip(audio: plan.audio, extras: extras, fits: stripFits, onPeople: onPeople) }
        }
        .task(id: videoMode ? onPage.map(\.id).joined(separator: ",") : "none") { onVisible(videoMode ? Set(onPage.map(\.id)) : []) }
        .onChange(of: pages) { n in if page >= n { page = n - 1 } }
    }
}

private struct VideoPage: View {
    let slice: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onTap: (CallRoom.Tile) -> Void
    let onLongPress: (CallRoom.Tile) -> Void
    let onFullscreen: (CallRoom.Tile) -> Void

    var body: some View {
        let n = slice.count
        let cols: Int = n <= 1 ? 1 : (!landscape && n == 2) ? 1 : landscape ? max(min(3, n), n == 4 ? 2 : 1) : 2
        let rows = max(1, (n + cols - 1) / cols)
        VStack(spacing: 8) {
            ForEach(0 ..< rows, id: \.self) { r in
                let row = Array(slice.dropFirst(r * cols).prefix(cols))
                HStack(spacing: 8) {
                    ForEach(row) { t in
                        ParticipantTile(tile: t, extras: extras(t), large: n <= 2, focused: false,
                                        onTap: { onTap(t) }, onLongPress: { onLongPress(t) }, onFullscreen: { onFullscreen(t) })
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    // Keep the last row's tiles the same width as the others.
                    ForEach(0 ..< max(0, cols - row.count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity) }
                }
                .frame(maxHeight: .infinity)
            }
        }
    }
}

private struct AvatarPage: View {
    let slice: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onLongPress: (CallRoom.Tile) -> Void

    var body: some View {
        let cols = landscape ? 6 : 3
        let rows = max(1, (slice.count + cols - 1) / cols)
        VStack(spacing: 6) {
            Spacer(minLength: 0)
            ForEach(0 ..< rows, id: \.self) { r in
                let row = Array(slice.dropFirst(r * cols).prefix(cols))
                HStack(spacing: 6) {
                    ForEach(row) { t in AvatarCell(tile: t, extras: extras(t)) { onLongPress(t) } }
                    ForEach(0 ..< max(0, cols - row.count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity) }
                }
            }
            Spacer(minLength: 0)
        }
    }
}

/// A compact audio-only person: avatar in the speaking ring, mute badge, name (role colour).
struct AvatarCell: View {
    let tile: CallRoom.Tile
    let extras: TileExtras
    let onTap: () -> Void

    var body: some View {
        let t = tile, m = extras.member
        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true
        let deaf = m?.deafened == true || m?.serverDeafened == true
        let speaking = t.speaking && !muted && !deaf
        VStack(spacing: 6) {
            SpeakingAvatar(userId: t.id, name: t.name, size: 52, speaking: speaking, dimmed: muted || deaf, glow: 6)
                .overlay(alignment: .bottomTrailing) {
                    if muted || deaf {
                        ClIconView(icon: deaf ? .headphonesOff : .micOff, size: 9, color: .white)
                            .frame(width: 18, height: 18)
                            .background(m?.serverMuted == true || m?.serverDeafened == true ? CallLook.serverRed : ClDark.Colors.flash, in: Circle())
                            .overlay(Circle().strokeBorder(ClDark.Colors.abyss, lineWidth: 2))
                    }
                }
            ClText(t.name, chipRole, color: extras.nameColor ?? CallLook.cardText, lines: 1)
        }
        .padding(.vertical, 10).padding(.horizontal, 4)
        .frame(maxWidth: .infinity)
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(t.name + (speaking ? ", speaking" : "") + (deaf ? ", deafened" : muted ? ", muted" : ""))
        .accessibilityAddTraits(.isButton)
    }
}

/// Everyone without video under a video stage — desktop AudioOnlyStrip, with "+N" for the rest.
private struct AudioStrip: View {
    let audio: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let fits: Int
    let onPeople: () -> Void

    var body: some View {
        let shown = audio.count <= fits ? audio : Array(audio.prefix(fits - 1))
        let more = audio.count - shown.count
        HStack(spacing: 8) {
            ForEach(shown) { t in
                let m = extras(t).member
                let muted = t.micMuted || m?.muted == true || m?.serverMuted == true
                SpeakingAvatar(userId: t.id, name: t.name, size: 36, speaking: t.speaking && !muted, dimmed: muted, glow: 4)
            }
            if more > 0 {
                ClText("+\(more)", chipRole, color: ClDark.Colors.muted)
                    .frame(width: 36, height: 36).background(Color.white.opacity(0.10), in: Circle())
            }
            Spacer(minLength: 0)
            ClIconView(icon: .users, size: 16, color: ClDark.Colors.faint)
        }
        .padding(.horizontal, 10).padding(.vertical, 6).frame(minHeight: 56)
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onTapGesture(perform: onPeople)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(audio.count) without video. Show everyone")
        .accessibilityAddTraits(.isButton)
    }
}

private struct SpeakingChip: View {
    let names: [String]
    let onTap: () -> Void
    var body: some View {
        let text: String = {
            switch names.count {
            case 1: return "\(names[0]) is speaking"
            case 2: return "\(names[0]) and \(names[1]) are speaking"
            default: return "\(names[0]) and \(names.count - 1) others are speaking"
            }
        }()
        HStack(spacing: 6) {
            Circle().fill(ClDark.Colors.speakingRing).frame(width: 7, height: 7)
            ClText(text, chipRole, color: ClDark.Colors.text, lines: 1)
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(ClDark.Colors.speakingRing.opacity(0.14), in: Capsule())
        .overlay(Capsule().strokeBorder(ClDark.Colors.speakingRing.opacity(0.4), lineWidth: 1))
        .frame(maxWidth: .infinity)
        .contentShape(Capsule())
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
        .accessibilityAddTraits(.isButton)
    }
}

private struct PageDots: View {
    let pages: Int
    let current: Int
    var body: some View {
        HStack(spacing: 6) {
            ForEach(0 ..< pages, id: \.self) { i in
                Circle().fill(i == current ? ClDark.Colors.lume : Color.white.opacity(0.25)).frame(width: i == current ? 8 : 6, height: i == current ? 8 : 6)
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Page \(current + 1) of \(pages), swipe for more")
    }
}

/// Everyone in the call (desktop roster): speaking ring, role colour, mute / deafen / camera / share.
struct ParticipantListSheet: View {
    let tiles: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let onPick: (CallRoom.Tile) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        // Stable order (call-layouts): you first, then by name — rows no longer jump while people talk.
        let sorted = rosterOrder(tiles)
        VStack(alignment: .leading, spacing: 0) {
            ClText("In this call · \(tiles.count)", Cl.Roles.title).padding(.horizontal, 20).padding(.top, 20).padding(.bottom, 4)
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(sorted) { t in
                        let x = extras(t), m = x.member
                        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true
                        let deaf = m?.deafened == true || m?.serverDeafened == true
                        Button { dismiss(); onPick(t) } label: {
                            HStack(spacing: 12) {
                                SpeakingAvatar(userId: t.id, name: t.name, size: 36, speaking: t.speaking && !muted && !deaf, dimmed: muted || deaf, glow: 4)
                                ClText(t.name + (t.isLocal ? " (you)" : ""), Cl.Roles.rowTitle, color: x.nameColor, lines: 1)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                HStack(spacing: 6) {
                                    if let m { MemberStatusGlyphs(m: m) } else {
                                        if deaf { ClIconView(icon: .headphonesOff, size: 14, color: CallLook.selfRed) }
                                        else if muted { ClIconView(icon: .micOff, size: 14, color: CallLook.selfRed) }
                                        if t.isShare { ClIconView(icon: .screenShare, size: 14, color: ClDark.Colors.muted) }
                                        else if t.video != nil { ClIconView(icon: .video, size: 14, color: ClDark.Colors.muted) }
                                    }
                                }
                            }
                            .padding(.horizontal, 20).padding(.vertical, 6).frame(minHeight: 56).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(t.name + (t.isLocal ? " (you)" : "") + (t.speaking && !muted ? ", speaking" : "") + (deaf ? ", deafened" : muted ? ", muted" : "")
                                            + (t.isShare ? ", sharing screen" : t.video != nil ? ", camera on" : ""))
                    }
                }
                .padding(.bottom, 12)
            }
        }
        .background(ClDark.Colors.deep.ignoresSafeArea())   // popup surface (member-card spec)
    }
}

/// Orientation requests for the call screen (iOS 16 `requestGeometryUpdate`). Works only if the
/// app's supported orientations include landscape (the generated Info.plist sets none, so the
/// iPhone defaults apply).
enum CallOrientation {
    private static var scene: UIWindowScene? { UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first }
    static var isLandscape: Bool { scene?.interfaceOrientation.isLandscape ?? false }
    static func request(landscape: Bool) {
        scene?.requestGeometryUpdate(.iOS(interfaceOrientations: landscape ? .landscape : .portrait)) { _ in }
    }
    static func toggle() { request(landscape: !isLandscape) }
}

// MARK: fullscreen

/// Fullscreen viewer (desktop FullscreenOverlay): one video or screen share fills the screen,
/// immersive, pinch to zoom + drag to pan, double-tap toggles 2.5× at the finger, swipe sideways
/// between sources (when not zoomed), swipe down leaves. The chrome — Close, the person's name with
/// their mic / speaking state, Fill / Fit (desktop "Fill Entire Screen"), Rotate and the person's
/// options (desktop's tile menu: pin, volume, mute for me, hide video, profile, moderation) — hides
/// after a few seconds (never under VoiceOver) and comes back on a tap; the name pill stays.
/// A screen share turns the phone to landscape; rotating keeps the same person (`onCurrent`).
struct FullscreenViewer: View {
    @ObservedObject var call: CallRoom
    let sources: [CallRoom.Tile]
    let startId: String
    var extras: (CallRoom.Tile) -> TileExtras = { _ in TileExtras(member: nil, nameColor: nil, pinned: false) }
    var onCurrent: (String) -> Void = { _ in }
    var onOptions: (CallRoom.Tile) -> Void = { _ in }
    /// calls-3 (#7): the call controls (the call page's console), shown with the chrome on a tap — along the bottom in portrait,
    /// stacked on the right in landscape (the Bool = vertical). nil = none.
    var controlsBar: ((Bool) -> AnyView)? = nil
    /// calls-3 (#7) — ANNOTATION SLOT for the annotation lane: drawn in the top bar where the "Fill entire screen" square was, for
    /// someone ELSE's picture only (camera or share), given the tile on screen. One 48 pt control. Default: nothing.
    var annotateSlot: (CallRoom.Tile) -> AnyView = { _ in AnyView(EmptyView()) }
    let onExit: () -> Void
    /// Leaves through the presentation itself too: if the call page under the cover went away
    /// (minimised, ended) its binding no longer reaches this cover, which then could never close.
    @Environment(\.dismiss) private var dismissCover
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
    @State private var index = 0
    @State private var controls = true
    @State private var touch = 0
    @State private var zoomed = false
    @State private var fill = false
    @State private var landscapeBefore = false
    @State private var turned = false
    /// ios-call-pass: the layout follows the size class (it re-renders on rotation); `CallOrientation.isLandscape` is a plain read of
    /// the scene and never re-rendered this view, so after turning the phone the controls stayed laid out for the old orientation.
    @Environment(\.verticalSizeClass) private var vSize
    private var isLandscape: Bool { vSize == .compact }

    private func exit() { onExit(); dismissCover() }

    var body: some View {
        let current = sources.indices.contains(index) ? sources[index] : nil
        ZStack {
            Color.black.ignoresSafeArea()
            if let t = current {
                ZoomableVideo(tile: t, fill: fill, onZoomed: { zoomed = $0 }, onTap: { controls.toggle(); touch += 1 },
                              onSwipe: { dx, dy in
                                  // ios-calls-3 #1: swipe down = leave full screen back to the call page (never minimise from here).
                                  if dy > 120 && abs(dy) > abs(dx) { exit() }
                                  else if dx < -60, index < sources.count - 1 { index += 1 }
                                  else if dx > 60, index > 0 { index -= 1 }
                              })
                    .id(t.id)
                    .ignoresSafeArea()
            }
            // lane annotation: strokes + pen over the fullscreen video (not zoom-aware on iOS yet), toolbar and request dock.
            if let t = current, let tr = call.annotationTransport, let v = t.video {
                AnnotationLayer(transport: tr, key: annotationKey(t, me: tr.me()), frame: CGSize(width: Double(v.dimensions?.width ?? 0), height: Double(v.dimensions?.height ?? 0)), fit: !fill, mirror: t.mirror).ignoresSafeArea()
            }
            if let tr = call.annotationTransport { AnnotationFullscreenLayer(transport: tr, tile: current) }
            // The name pill stays when the chrome hides (desktop keeps the name on a fullscreen video).
            if let t = current, !(controls && controlsBar != nil && !isLandscape) {
                VStack { Spacer(); HStack { FsNamePill(tile: t, extras: extras(t)); Spacer() } }.padding(12)
            }
            if controls {
                VStack(spacing: 0) {
                    HStack(spacing: 0) {
                        fsButton(.close, "Exit full screen", filled: true) { exit() }
                        VStack(alignment: .leading, spacing: 0) {
                            ClText(current.map { $0.isLocal ? "You" : $0.name } ?? "", Cl.Roles.rowTitle, color: .white, lines: 1)
                            ClText((current?.isShare == true ? "Screen share" : "Camera") + (sources.count > 1 ? " · \(index + 1) of \(sources.count)" : ""), Cl.Roles.caption, color: Color.white.opacity(0.75), lines: 1)
                        }
                        .padding(.leading, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        // calls-3 (#7/#8): no fill square (pinch fills). Someone else's picture: the annotation slot. Your own camera: the
                        // back camera's torch when it has one, nothing from the front camera.
                        if let t = current, let tr = call.annotationTransport { AnnotateButton(transport: tr, tile: t) }
                        if let c = current, c.isLocal, !c.isShare {
                            // call-popups-dark: shown the moment the back camera is selected (disabled while the session switches), gone the
                            // moment the front one is (TorchControl).
                            let torch = TorchControl.of(selectedFront: call.selectedFront, cameraOn: call.cameraOn, backHasTorch: CallRoom.backHasTorch, sendingBack: call.torchAvailable)
                            let lit = TorchControl.lit(torch, torchOn: call.torchOn)
                            if torch != .hidden { fsButton(lit ? .flashlight : .flashlightOff, lit ? "Turn flashlight off" : "Turn flashlight on", filled: lit, enabled: torch == .ready) { touch += 1; call.setTorch(!call.torchOn) } }
                            fsButton(.camera, "Flip camera") { touch += 1; Task { await call.flipCamera() } }
                        }
                        if let t = current { fsButton(.moreVertical, "Options for \(t.isLocal ? "you" : t.name)") { touch += 1; onOptions(t) } }
                    }
                    // ios-call-pass: in landscape the call rail owns the right edge top to bottom; the top bar stops short of it.
                    .padding(.leading, 4).padding(.trailing, isLandscape && controlsBar != nil ? 80 : 4).padding(.top, 4).padding(.bottom, 20)
                    .background(LinearGradient(colors: [Color.black.opacity(0.7), Color.black.opacity(0.35), .clear], startPoint: .top, endPoint: .bottom).ignoresSafeArea(edges: .top))
                    Spacer()
                    if sources.count > 1 {
                        HStack(spacing: 6) {
                            ForEach(0 ..< sources.count, id: \.self) { i in
                                Circle().fill(i == index ? ClDark.Colors.lume : Color.white.opacity(0.35)).frame(width: i == index ? 8 : 6, height: i == index ? 8 : 6)
                            }
                        }
                        .padding(.bottom, zoomed ? 8 : 22)
                    }
                    if zoomed {
                        ClText("Double-tap to zoom out", Cl.Roles.caption, color: Color.white.opacity(0.85))
                            .padding(.horizontal, 12).padding(.vertical, 6).background(Color.black.opacity(0.5), in: Capsule()).padding(.bottom, 40)
                    }
                    // calls-3 (#7): the call controls along the bottom (portrait).
                    if let bar = controlsBar, !isLandscape {
                        bar(false).padding(.horizontal, 12).padding(.vertical, 10)
                            .background(LinearGradient(colors: [.clear, Color.black.opacity(0.6)], startPoint: .top, endPoint: .bottom).ignoresSafeArea(edges: .bottom))
                            .simultaneousGesture(TapGesture().onEnded { touch += 1 })
                    }
                }
                .overlay(alignment: .trailing) {
                    // …and stacked on the right in landscape.
                    // ios-call-pass: the full height (it started 60 pt down and its Leave button ran off the bottom of a 375 pt landscape screen).
                    if let bar = controlsBar, isLandscape { bar(true).padding(.trailing, 8).padding(.vertical, 8).simultaneousGesture(TapGesture().onEnded { touch += 1 }) }
                }
                .transition(.opacity)
            }
        }
        .statusBarHidden(!controls)
        .persistentSystemOverlays(.hidden)
        .animation(.easeOut(duration: 0.18), value: controls)
        .task(id: "\(controls)-\(touch)-\(voiceOver)") {
            // VoiceOver users keep the chrome: a control that vanishes on a timer can't be found.
            guard controls, !voiceOver else { return }
            try? await Task.sleep(nanoseconds: 4_000_000_000)
            if !Task.isCancelled { controls = false }
        }
        .onAppear {
            let start = max(0, sources.firstIndex { $0.id == startId } ?? 0)
            index = start
            landscapeBefore = CallOrientation.isLandscape
            // A screen share reads best sideways: turn to landscape when one is opened.
            if sources.indices.contains(start), sources[start].isShare { turned = true; CallOrientation.request(landscape: true) }
        }
        .onDisappear { if turned { CallOrientation.request(landscape: landscapeBefore) } }
        .onChange(of: index) { i in if sources.indices.contains(i) { onCurrent(sources[i].id) } }
        // A source joining / leaving reorders the list: stay on the same person.
        .onChange(of: sources.map(\.id)) { ids in
            if let want = ids.firstIndex(of: startId) { index = want } else if index >= ids.count { index = max(0, ids.count - 1) }
        }
        .accessibilityAction(.escape) { exit() }
    }

    private func fsButton(_ icon: ClIcon, _ label: String, filled: Bool = false, enabled: Bool = true, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ZStack {
                if filled { Circle().fill(Color.white.opacity(0.16)).frame(width: 38, height: 38) }
                ClIconView(icon: icon, size: 20, color: .white.opacity(enabled ? 1 : 0.4))
            }
            .frame(width: 48, height: 48).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
    }
}

/// Name + mic / speaking state on a fullscreen video (desktop's fullscreen name pill).
private struct FsNamePill: View {
    let tile: CallRoom.Tile
    let extras: TileExtras
    var body: some View {
        let m = extras.member
        let deaf = m?.deafened == true || m?.serverDeafened == true
        let muted = tile.micMuted || m?.muted == true || m?.serverMuted == true
        let speaking = tile.speaking && !muted && !deaf
        HStack(spacing: 6) {
            if deaf { ClIconView(icon: .headphonesOff, size: 13, color: CallLook.selfRed) }
            else if muted { ClIconView(icon: .micOff, size: 13, color: CallLook.selfRed) }
            else if speaking { Circle().fill(ClDark.Colors.speakingRing).frame(width: 8, height: 8) }
            else { ClIconView(icon: .mic, size: 13, color: Color.white.opacity(0.7)) }
            ClText(tile.isLocal ? "You" : tile.name, Cl.Roles.tooltip, color: extras.nameColor ?? .white, lines: 1)
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(Color.black.opacity(0.55), in: Capsule())
        .overlay(Capsule().strokeBorder(ClDark.Colors.speakingRing, lineWidth: 1.5).opacity(speaking ? 1 : 0))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel((tile.isLocal ? "You" : tile.name) + (speaking ? ", speaking" : "") + (deaf ? ", deafened" : muted ? ", muted" : ""))
    }
}

/// Pinch-zoom (1×–5×) + pan, clamped so the picture never leaves the screen; double-tap 1× ⇄ 2.5×.
/// At 1× a one-finger drag is reported through `onSwipe` (next source / swipe down to exit).
private struct ZoomableVideo: View {
    let tile: CallRoom.Tile
    var fill = false
    let onZoomed: (Bool) -> Void
    let onTap: () -> Void
    let onSwipe: (CGFloat, CGFloat) -> Void
    @State private var scale: CGFloat = 1
    @State private var baseScale: CGFloat = 1
    @State private var off = CGSize.zero
    @State private var baseOff = CGSize.zero

    private func clamp(_ o: CGSize, _ s: CGFloat, _ size: CGSize) -> CGSize {
        let mx = size.width * (s - 1) / 2, my = size.height * (s - 1) / 2
        return CGSize(width: min(max(o.width, -mx), mx), height: min(max(o.height, -my), my))
    }

    private func doubleTap(_ size: CGSize) -> some Gesture {
        SpatialTapGesture(count: 2).onEnded { (e: SpatialTapGesture.Value) in
            if scale > 1.05 { scale = 1; off = .zero }
            else {
                scale = 2.5
                let target = CGSize(width: (size.width / 2 - e.location.x) * 1.5, height: (size.height / 2 - e.location.y) * 1.5)
                off = clamp(target, scale, size)
            }
            baseScale = scale; baseOff = off; onZoomed(scale > 1.05)
        }
    }

    private func pinch(_ size: CGSize) -> some Gesture {
        MagnificationGesture()
            .onChanged { (v: CGFloat) in
                scale = min(max(baseScale * v, 1), 5); off = clamp(off, scale, size); onZoomed(scale > 1.05)
            }
            .onEnded { (_: CGFloat) in
                baseScale = scale; baseOff = off
                if scale < 1.05 { scale = 1; baseScale = 1; off = .zero; baseOff = .zero }
                onZoomed(scale > 1.05)
            }
    }

    private func pan(_ size: CGSize) -> some Gesture {
        DragGesture(minimumDistance: 8)
            .onChanged { (v: DragGesture.Value) in
                guard scale > 1.01 else { return }
                off = clamp(CGSize(width: baseOff.width + v.translation.width, height: baseOff.height + v.translation.height), scale, size)
            }
            .onEnded { (v: DragGesture.Value) in
                if scale > 1.01 { baseOff = off } else { onSwipe(v.translation.width, v.translation.height) }
            }
    }

    private var label: String {
        (tile.isShare ? "\(tile.name)'s screen" : "\(tile.name)'s camera") + (scale > 1.05 ? ", zoomed" : "")
    }

    @ViewBuilder private var media: some View {
        if let v = tile.video { SwiftUIVideoView(v, layoutMode: fill ? .fill : .fit, mirrorMode: tile.mirror ? .mirror : .off) }
        else { SpeakingAvatar(userId: tile.id, name: tile.name, size: 120, speaking: tile.speaking) }
    }

    var body: some View {
        GeometryReader { geo in
            media
                .frame(width: geo.size.width, height: geo.size.height)
                .scaleEffect(scale)
                .offset(off)
                .contentShape(Rectangle())
                .gesture(doubleTap(geo.size))
                .onTapGesture(perform: onTap)
                .gesture(pinch(geo.size))
                .simultaneousGesture(pan(geo.size))
                .accessibilityLabel(label)
        }
    }
}
