import SwiftUI
import PhotosUI

// srv-settings #160 — twin of Android ui/ServerSettingsHome.kt. Server Settings opens on the server itself: a hero
// (banner full-bleed, the icon on its lower edge, the name under it — editable in place with the Overview rules,
// Manage Server only), a slow glow field behind it in the banner's colours, a menu of tiles for every other section
// (gated as before), then "About" (description, default notifications, system-messages channel picker, IDs). Changes
// collect in a save bar that rises from the bottom.
//
// Motion budget (DesignSystem/Ambient.swift): the glow drifts for 18 s after the page appears, only while the page is
// uncovered, the app active, Reduce Motion off, Background motion on, Low Power Mode off and the phone not low-end;
// otherwise it is drawn once, still.

struct GlowPalette: Equatable { let a: Color; let b: Color; let c: Color }

enum ServerGlow {
    private static var cache: [String: GlowPalette] = [:]
    static func fallback(_ serverId: String) -> GlowPalette { GlowPalette(a: tune(avatarColor(serverId)), b: Cl.Colors.lume, c: Color(red: 0x7C / 255, green: 0x6C / 255, blue: 1)) }

    /// Three distinct lively colours sampled on a 12×6 grid of `img` (cached by `key`).
    static func from(_ key: String, _ img: UIImage, serverId: String) -> GlowPalette {
        if let p = cache[key] { return p }
        let fb = fallback(serverId)
        guard let cg = img.cgImage else { return fb }
        let w = 12, h = 6
        var px = [UInt8](repeating: 0, count: w * h * 4)
        guard let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return fb }
        ctx.interpolationQuality = .medium
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        struct S { let hue: CGFloat; let score: CGFloat; let color: UIColor }
        var samples: [S] = []
        for i in 0..<(w * h) {
            let c = UIColor(red: CGFloat(px[i * 4]) / 255, green: CGFloat(px[i * 4 + 1]) / 255, blue: CGFloat(px[i * 4 + 2]) / 255, alpha: 1)
            var hh: CGFloat = 0, s: CGFloat = 0, v: CGFloat = 0, a: CGFloat = 0
            c.getHue(&hh, saturation: &s, brightness: &v, alpha: &a)
            samples.append(S(hue: hh * 360, score: s * 0.75 + v * 0.35, color: c))
        }
        samples.sort { $0.score > $1.score }
        var picked: [S] = []
        for s in samples where picked.count < 3 {
            if picked.allSatisfy({ hueDistance($0.hue, s.hue) >= 38 }) { picked.append(s) }
        }
        let cols = picked.map { tune(Color($0.color)) }
        let p = GlowPalette(a: cols.count > 0 ? cols[0] : fb.a, b: cols.count > 1 ? cols[1] : fb.b, c: cols.count > 2 ? cols[2] : fb.c)
        cache[key] = p
        return p
    }
    private static func hueDistance(_ a: CGFloat, _ b: CGFloat) -> CGFloat { let d = abs(a - b).truncatingRemainder(dividingBy: 360); return d > 180 ? 360 - d : d }
    private static func tune(_ c: Color) -> Color {
        var h: CGFloat = 0, s: CGFloat = 0, v: CGFloat = 0, a: CGFloat = 0
        UIColor(c).getHue(&h, saturation: &s, brightness: &v, alpha: &a)
        return Color(UIColor(hue: h, saturation: max(s, 0.45), brightness: 0.92, alpha: 1))
    }
}

/// The editable Overview values with the loaded overview as baseline (rebased after a successful save).
final class OverviewDraft: ObservableObject {
    @Published var baseName: String
    @Published var baseDescription: String
    @Published var baseLevel: String
    @Published var baseSystem: String?
    @Published var name: String
    @Published var description: String
    @Published var level: String
    @Published var systemChannel: String?
    init(_ ov: ServerOverviewFfi?, fallbackName: String) {
        let n = ov?.name ?? fallbackName, d = ov?.description ?? "", l = ov?.defaultNotificationLevel ?? "all", s = ov?.systemChannelId
        baseName = n; baseDescription = d; baseLevel = l; baseSystem = s
        name = n; description = d; level = l; systemChannel = s
    }
    var dirty: Bool { name.trimmingCharacters(in: .whitespaces) != baseName || description.trimmingCharacters(in: .whitespaces) != baseDescription || level != baseLevel || systemChannel != baseSystem }
    var valid: Bool { name.trimmingCharacters(in: .whitespaces).count >= 2 }
    func reset() { name = baseName; description = baseDescription; level = baseLevel; systemChannel = baseSystem }
    func rebase() {
        baseName = name.trimmingCharacters(in: .whitespaces); baseDescription = description.trimmingCharacters(in: .whitespaces); baseLevel = level; baseSystem = systemChannel
        name = baseName; description = baseDescription
    }
}

struct SettingsTabItem: Identifiable { let id: String; let title: String; let icon: ClIcon; let visible: Bool; let tint: Color }

struct ServerSettingsHome: View {
    let server: ServerFfi
    let access: SettingsAccessFfi
    let tabs: [SettingsTabItem]
    let onOpen: (String) -> Void
    let onDismiss: () -> Void

    @State private var live: ServerFfi
    @StateObject private var draft: OverviewDraft
    @State private var overview: ServerOverviewFfi?
    @State private var layout: ServerLayoutFfi?
    @State private var saving = false
    @State private var saveError: String?
    @State private var uploading: String?
    @State private var imageError: String?
    @State private var leaveAsk = false
    @State private var scrollY: CGFloat = 0
    @State private var mediaKind: String?
    @State private var pickKind: String?
    @ClReduceMotion private var reduce
    /// This page's presenter (DesignSystem/PageStack.swift). HOOK for the swipe-back guard: `swipeBack` is turned off while
    /// there are unsaved edits, and a rightward drag on the page asks "Discard changes?" instead (srv-settings leftovers #1).
    @Environment(\.pageMotion) private var pageMotion

    init(server: ServerFfi, access: SettingsAccessFfi, tabs: [SettingsTabItem], onOpen: @escaping (String) -> Void, onDismiss: @escaping () -> Void) {
        self.server = server; self.access = access; self.tabs = tabs; self.onOpen = onOpen; self.onDismiss = onDismiss
        _live = State(initialValue: server)
        let ov = access.overview ? Core.shared.engine.serverOverview(serverId: server.serverId) : nil
        _overview = State(initialValue: ov)
        _draft = StateObject(wrappedValue: OverviewDraft(ov, fallbackName: server.name))
        _layout = State(initialValue: access.overview ? Core.shared.engine.serverLayout(serverId: server.serverId) : nil)
    }

    private var canEdit: Bool { access.overview }

    var body: some View {
        // The status-bar inset is read from this GeometryReader (the ScrollView below ignores the top safe area); reading
        // UIApplication windows inside `body` caused an AttributeGraph cycle elsewhere (ios-compile-2).
        GeometryReader { root in
        ZStack(alignment: .top) {
            Cl.Colors.abyss.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 0) {
                    GeometryReader { g in Color.clear.preference(key: HomeScrollKey.self, value: -g.frame(in: .named("srvHome")).minY) }.frame(height: 0)
                    ServerHero(server: live, access: access, draft: draft, canEdit: canEdit, uploading: uploading, imageError: imageError, scrollY: scrollY, safeTop: root.safeAreaInsets.top,
                               onEditIcon: { request("icon") }, onEditBanner: { request("banner") })
                    VStack(alignment: .leading, spacing: 14) {
                        if !tabs.isEmpty {
                            sectionLabel("Manage").sdEnter(2)
                            MenuGrid(tabs: tabs, onOpen: onOpen)
                        }
                        if canEdit {
                            sectionLabel("About").padding(.top, 6).sdEnter(4)
                            aboutCard.sdEnter(5)
                            detailsCard.sdEnter(6)
                        }
                        if tabs.isEmpty && !canEdit {
                            ClText("You don't have access to this server's settings.", Cl.Roles.bodySm, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 20)
                        }
                    }
                    .padding(.horizontal, 16)
                    Color.clear.frame(height: draft.dirty ? 110 : 28)
                }
            }
            .coordinateSpace(name: "srvHome")
            .onPreferenceChange(HomeScrollKey.self) { scrollY = $0 }
            .scrollDismissesKeyboard(.interactively)
            .ignoresSafeArea(edges: .top)
            topChrome
        }
        }
        .overlay(alignment: .bottom) { saveBar }
        .modifier(ServerMediaEditor(server: live, kind: $mediaKind, pick: $pickKind, onUploaded: upload, onRemove: remove, onError: { imageError = $0 }))
        .onReceive(Core.shared.events) { e in if case .serversChanged = e, let s = Core.shared.engine.servers()?.first(where: { $0.serverId == server.serverId }) { live = s } }
        .task(id: server.serverId) {
            if canEdit, layout == nil { layout = Core.shared.engine.serverLayout(serverId: server.serverId) }
        }
        .onChange(of: draft.dirty) { d in pageMotion?.swipeBack = !d }
        .onDisappear { pageMotion?.swipeBack = true }
        .simultaneousGesture(DragGesture(minimumDistance: 20).onEnded { g in
            if draft.dirty && g.translation.width >= 56 && g.translation.width >= 2 * abs(g.translation.height) { leaveAsk = true }
        })
        .confirmationDialog("Discard changes?", isPresented: $leaveAsk, titleVisibility: .visible) {
            Button("Discard", role: .destructive) { draft.reset(); onDismiss() }
        } message: { Text("You have unsaved changes. They will be lost if you leave.") }
    }

    private func request(_ kind: String) {
        let has = kind == "banner" ? live.bannerAttachment != nil : live.iconAttachment != nil
        if has { mediaKind = kind } else { pickKind = kind }
    }

    private func sectionLabel(_ t: String) -> some View {
        ClText(t, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.leading, 4).accessibilityAddTraits(.isHeader)
    }

    // ── top chrome: the Back chip (the server header's ServerHeaderAction family: opaque themed surface + ring, so it reads on any
    // banner and in every theme; light-server-settings replaced a black disc + white arrow that was a grey blot in Light); a solid
    // bar with the name fades in once the hero is gone ──
    private var topChrome: some View {
        let fade = min(max((scrollY - 180) / 120, 0), 1)
        return HStack(spacing: 8) {
            ServerHeaderAction(icon: .back, label: "Back") { if draft.dirty { leaveAsk = true } else { onDismiss() } }
            ClText(live.name, Cl.Roles.topBarTitle, lines: 1).opacity(fade).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 8).frame(minHeight: 56)
        .background(Cl.Colors.abyss.opacity(fade).ignoresSafeArea(edges: .top))
    }

    private var aboutCard: some View {
        AdminCard {
            subHead("Description")
            ClInput(text: $draft.description, placeholder: "Tell people what this server is about. Shown in the invite preview and server panel.", helper: "\(draft.description.count)/1000")
                .onChange(of: draft.description) { if $0.count > 1000 { draft.description = String($0.prefix(1000)) } }
            subHead("Default notifications", info: "What new members get when they join. Each member can change it for themselves.").padding(.top, 6)
            SdSegmented(options: ["All Messages", "@Mentions Only"], selected: draft.level == "mentions" ? 1 : 0, label: "Default notifications") { draft.level = $0 == 1 ? "mentions" : "all" }
            subHead("System messages channel", info: "Joins, leaves, kicks and bans are posted here. None turns them off.").padding(.top, 6)
            ChannelPickerField(title: "System messages channel", layout: layout, selectedId: draft.systemChannel, noneLabel: "None — system messages disabled", filter: { $0.kind == "text" }) { draft.systemChannel = $0 }
        }
    }

    private var detailsCard: some View {
        AdminCard {
            subHead("Server ID")
            ClText(server.serverId, Cl.Roles.monoSm, tone: .tertiary)
            if let o = overview?.ownerUserId { subHead("Owner").padding(.top, 4); ClText(o, Cl.Roles.monoSm, tone: .tertiary) }
            ClText("The icon and banner are encrypted.", Cl.Roles.caption, tone: .secondary).padding(.top, 6)
        }
    }

    private func subHead(_ t: String, info: String? = nil) -> some View {
        HStack(spacing: 0) {
            ClText(t, Cl.Roles.fieldLabel, tone: .secondary)
            if let info { SdInfoButton(about: t, text: info).padding(.leading, 4) }
        }
        .frame(minHeight: 24)
    }

    @ViewBuilder private var saveBar: some View {
        if draft.dirty {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    ClText(draft.valid ? "Unsaved changes" : "Server names need at least 2 characters", Cl.Roles.label, tone: draft.valid ? .warm : .careful, lines: 2).frame(maxWidth: .infinity, alignment: .leading)
                    ClButton("Reset", variant: .ghost, size: .sm, enabled: !saving) { draft.reset(); saveError = nil }
                    ClButton(saving ? "Saving…" : "Save", size: .sm, enabled: draft.valid && !saving && uploading == nil, loading: saving) { save() }
                }
                if let saveError { ClText(saveError, Cl.Roles.caption, tone: .careful) }
            }
            .padding(.leading, 16).padding(.trailing, 8).padding(.vertical, 8)
            .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).stroke(Cl.Colors.lume.opacity(0.35), lineWidth: 1))
            .padding(.horizontal, 12).padding(.bottom, 10)
            .transition(reduce ? .opacity : .move(edge: .bottom).combined(with: .opacity))
        }
    }

    private func save() {
        saving = true; saveError = nil
        let d = draft
        let n = d.name.trimmingCharacters(in: .whitespaces), ds = d.description.trimmingCharacters(in: .whitespaces)
        Task {
            do {
                try await Core.shared.engine.updateServer(serverId: server.serverId,
                    name: n != d.baseName ? n : nil,
                    description: ds != d.baseDescription ? ds : nil,
                    defaultNotificationLevel: d.level != d.baseLevel ? d.level : nil,
                    systemChannelId: d.systemChannel != d.baseSystem ? (d.systemChannel ?? "") : nil)
                d.rebase(); FlowSnack.shared.show("Saved!")
            } catch { saveError = errorText(error) }
            saving = false
        }
    }

    private func reloadLive() { if let s = Core.shared.engine.servers()?.first(where: { $0.serverId == server.serverId }) { live = s } }

    private func upload(_ kind: String, _ bytes: Data) {
        uploading = kind; imageError = nil
        let mime = bytes.count > 12 && bytes.prefix(4) == Data("RIFF".utf8) && bytes.dropFirst(8).prefix(4) == Data("WEBP".utf8) ? "image/webp" : "image/jpeg"
        Task {
            do { try await Core.shared.engine.setServerImage(serverId: server.serverId, kind: kind, bytes: bytes, mime: mime); reloadLive(); FlowSnack.shared.show(kind == "icon" ? "Server icon updated." : "Banner updated.") }
            catch { imageError = errorText(error) }
            uploading = nil
        }
    }

    private func remove(_ kind: String) {
        uploading = kind; imageError = nil
        Task {
            do { try await Core.shared.engine.clearServerImage(serverId: server.serverId, kind: kind); reloadLive(); FlowSnack.shared.show(kind == "icon" ? "Server icon removed." : "Banner removed.") }
            catch { imageError = errorText(error) }
            uploading = nil
        }
    }
}

private struct HomeScrollKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    // light-server-settings: `value = nextValue()` let the siblings that set nothing (their default 0) overwrite the reading, so
    // scrollY stayed 0: the solid bar + name never faded in behind Back (content scrolled bare under the status bar) and the
    // banner never drifted. Only one view reports, so the sum is that reading.
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value += nextValue() }
}

// MARK: - Hero

private struct ServerHero: View {
    let server: ServerFfi
    let access: SettingsAccessFfi
    @ObservedObject var draft: OverviewDraft
    let canEdit: Bool
    let uploading: String?
    let imageError: String?
    let scrollY: CGFloat
    let safeTop: CGFloat
    let onEditIcon: () -> Void
    let onEditBanner: () -> Void
    @State private var banner: UIImage?
    @State private var palette: GlowPalette?
    @State private var entered = false
    @State private var glowRunning = false
    @State private var editingName = false
    @AmbientActive private var ambient
    @AppStorage("cl.settings.ambient") private var motionOn = true
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    @ClReduceMotion private var reduce

    private var glowActive: Bool { ambient && motionOn && !lowPower && !DeviceClass.lowEnd }

    var body: some View {
        let pal = palette ?? ServerGlow.fallback(server.serverId)
        VStack(spacing: 0) {
            GeometryReader { g in
                let w = g.size.width
                ZStack(alignment: .topTrailing) {
                    if let banner, server.bannerAttachment != nil {
                        ClAnimatedPicture(key: server.bannerAttachment, still: banner, priority: true, maxPx: 2048)
                            .frame(width: w, height: g.size.height).clipped()
                            .mask(LinearGradient(stops: fadeStops(), startPoint: .top, endPoint: .bottom))
                    }
                    // The page's own colour as the wash (Dark: near-black, Light: cream), so the words read in every theme.
                    if uploading == "banner" { Cl.Colors.abyss.opacity(0.72).overlay(ClText("Uploading banner…", Cl.Roles.label)) }
                    if canEdit {
                        // light-server-settings: the server header's chip family (ServerHeaderAction) with its word, not a black glass
                        // pill: opaque themed surface + ring, so it reads on any banner picture and on the plain glow, in every theme.
                        ServerHeaderAction(icon: server.bannerAttachment != nil ? .camera : .image,
                                           label: server.bannerAttachment != nil ? "Change or remove the server banner" : "Upload a server banner",
                                           text: server.bannerAttachment != nil ? "Banner" : "Add banner", enabled: uploading == nil, action: onEditBanner)
                        // Never wider than the space right of the Back chip (8 inset + 48 + a gap), so large text truncates the
                        // label instead of sliding the pill under the chevron. Centred on the Back chip's 56 pt row.
                        .frame(maxWidth: max(0, w - 56 - 8 - 8), alignment: .trailing)
                        .frame(minHeight: 56)
                        .padding(.top, safeTop).padding(.trailing, 8)
                    }
                }
                // Fill the hero: with no banner picture the ZStack shrinks to the pill and pinned it top-LEFT, under the Back button.
                .frame(width: w, height: g.size.height, alignment: .topTrailing)
                .offset(y: max(0, scrollY) * 0.5)   // parallax
                .scaleEffect(entered || reduce || DeviceClass.lowEnd ? 1 : 1.06)
                .opacity(entered || reduce || DeviceClass.lowEnd ? 1 : 0)
            }
            .frame(height: max(UIScreen.main.bounds.width / 2.5, 150) + 24 + safeTop)
            VStack(spacing: 0) {
                heroIcon(pal)
                nameBlock.padding(.top, 12).sdEnter(1)
                if let imageError { ClText(imageError, Cl.Roles.bodySm, tone: .careful, align: .center).padding(.top, 8) }
            }
            .padding(.horizontal, 20)
            .padding(.top, -56)
            .padding(.bottom, 22)   // room between the subtitle and MANAGE (the simulator showed them touching)
        }
        .background(alignment: .top) {
            if glowRunning {
                // ios-120-all: display rate (was 30 fps); 30 again in Low Power Mode / on a low-RAM phone.
                TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 1.0 / 30))) { tl in GlowField(palette: pal, t: tl.date.timeIntervalSinceReferenceDate) }
            } else { GlowField(palette: pal, t: 4) }
        }
        .task(id: server.bannerAttachment) {
            if let a = server.bannerAttachment {
                banner = ServerImages.shared.cached(a)
                if banner == nil || AnimatedMedia.needsBytes(a) { banner = await ServerImages.shared.load(serverId: server.serverId, att: a, banner: true) }
                if let b = banner { palette = ServerGlow.from(a, b, serverId: server.serverId) }
            } else {
                banner = nil
                if let i = server.iconAttachment, let img = await ServerImages.shared.load(serverId: server.serverId, att: i) { palette = ServerGlow.from(i, img, serverId: server.serverId) }
                else { palette = ServerGlow.fallback(server.serverId) }
            }
        }
        .onAppear { withAnimation(reduce ? nil : .easeOut(duration: 0.7)) { entered = true } }
        .task(id: glowActive) {
            guard glowActive else { glowRunning = false; return }
            glowRunning = true
            try? await Task.sleep(nanoseconds: 18_000_000_000)
            glowRunning = false
        }
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)) { _ in lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled }
    }

    private func fadeStops() -> [Gradient.Stop] {
        var s: [Gradient.Stop] = [.init(color: .black, location: 0)]
        let start = 0.32, n = 9
        for i in 0...n {
            let f = Double(i) / Double(n), t = f * f * f * (f * (f * 6 - 15) + 10)
            s.append(.init(color: .black.opacity(1 - t), location: start + (1 - start) * f))
        }
        return s
    }

    private func heroIcon(_ pal: GlowPalette) -> some View {
        ZStack(alignment: .bottomTrailing) {
            Circle().fill(RadialGradient(colors: [pal.a.opacity(0.45), .clear], center: .center, startRadius: 0, endRadius: 70)).frame(width: 140, height: 140).frame(width: 112, height: 112)
            Button(action: onEditIcon) {
                ServerIconView(serverId: server.serverId, name: server.name, attachment: server.iconAttachment, size: 90, radius: 26)
                    .overlay { if uploading == "icon" { RoundedRectangle(cornerRadius: 26).fill(Cl.Colors.abyss.opacity(0.72)).overlay(ClText("Uploading…", Cl.Roles.caption)) } }
                    .padding(5).background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 30, style: .continuous))
            }
            .buttonStyle(SdPressStyle())
            .disabled(!canEdit || uploading != nil)
            .frame(width: 112, height: 112)
            .accessibilityLabel(!canEdit ? "\(server.name) icon" : server.iconAttachment != nil ? "Server icon. Change or remove" : "Upload server icon")
            if canEdit && uploading != "icon" {
                Circle().fill(Cl.Colors.lume).frame(width: 30, height: 30).overlay(ClIconView(icon: .camera, size: 15, color: Cl.Colors.onLume))
                    .overlay(Circle().stroke(Cl.Colors.abyss, lineWidth: 2.5)).offset(x: -8, y: -8).allowsHitTesting(false)
            }
        }
        .frame(width: 112, height: 112)
        .scaleEffect(entered || reduce ? 1 : 0.7)
        .animation(reduce ? nil : .spring(response: 0.45, dampingFraction: 0.6).delay(0.1), value: entered)
    }

    @ViewBuilder private var nameBlock: some View {
        if editingName && canEdit {
            VStack(alignment: .trailing, spacing: 8) {
                // Opens focused (keyboard up) with the whole name selected: typing replaces it.
                ClInput(text: $draft.name, label: "Server name", placeholder: "Server name", helper: "\(draft.name.count)/50", error: draft.valid ? nil : "Server names need at least 2 characters", autoFocus: true)
                    .onChange(of: draft.name) { raw in let k = String(plainText(raw).prefix(50)); if k != raw { draft.name = k } }
                    .onSubmit { if draft.valid { editingName = false } }
                    .onAppear {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { UIApplication.shared.sendAction(#selector(UIResponder.selectAll(_:)), to: nil, from: nil, for: nil) }
                    }
                ClButton("Done", variant: .ghost, size: .sm, enabled: draft.valid, icon: .check) { editingName = false }
            }
        } else {
            VStack(spacing: 4) {
                HStack(spacing: 2) {
                    if canEdit { Color.clear.frame(width: 40, height: 1) }
                    ClText(draft.name.trimmingCharacters(in: .whitespaces).isEmpty || !canEdit ? server.name : draft.name, Cl.Roles.spaceTitle, align: .center, lines: 2).accessibilityAddTraits(.isHeader)
                    if canEdit { ClIconButton(icon: .edit, label: "Rename server", tone: Cl.Colors.muted) { editingName = true }.frame(width: 40, height: 40) }
                }
                HStack(spacing: 6) {
                    if access.isOwner { ClIconView(icon: .crown, size: 14, color: Cl.Colors.glow) }
                    ClText(access.isOwner ? "You own this server" : access.overview ? "You can manage this server" : "Your roles let you manage parts of it", Cl.Roles.caption, tone: .secondary)
                    if canEdit && draft.name.trimmingCharacters(in: .whitespaces) != draft.baseName { ClText("· renamed", Cl.Roles.caption, tone: .warm) }
                }
            }
            .frame(maxWidth: .infinity)
        }
    }
}

/// Three radial lights drifting on slow Lissajous paths (periods 8 / 10 / 13 s), melting into the page at the foot.
private struct GlowField: View {
    let palette: GlowPalette
    let t: Double
    var body: some View {
        Canvas { ctx, size in
            let w = size.width, h = size.height, r = max(w, h) * 0.62, k = 2 * Double.pi
            func light(_ c: Color, _ a: Double, _ x: Double, _ y: Double, _ rr: Double) {
                let g = Gradient(stops: [.init(color: c.opacity(a), location: 0), .init(color: c.opacity(a * 0.42), location: 0.45), .init(color: .clear, location: 1)])
                ctx.fill(Path(ellipseIn: CGRect(x: x - rr, y: y - rr, width: rr * 2, height: rr * 2)), with: .radialGradient(g, center: CGPoint(x: x, y: y), startRadius: 0, endRadius: rr))
            }
            light(palette.a, 0.38, w * (0.20 + 0.16 * sin(t * k / 8)), h * (0.30 + 0.12 * cos(t * k / 10)), r)
            light(palette.b, 0.30, w * (0.82 + 0.13 * cos(t * k / 10)), h * (0.24 + 0.13 * sin(t * k / 13)), r * 0.85)
            light(palette.c, 0.25, w * (0.50 + 0.20 * sin(t * k / 13)), h * (0.76 + 0.08 * sin(t * k / 8)), r * 0.9)
            ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .linearGradient(Gradient(stops: [.init(color: .clear, location: 0), .init(color: .clear, location: 0.62), .init(color: Cl.Colors.abyss, location: 1)]), startPoint: .zero, endPoint: CGPoint(x: 0, y: h)))
        }
        .ignoresSafeArea(edges: .top)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// MARK: - Menu

private struct MenuGrid: View {
    let tabs: [SettingsTabItem]
    let onOpen: (String) -> Void
    @Environment(\.dynamicTypeSize) private var type
    var body: some View {
        // Two columns only while a tile keeps its title on one line (Android: ≥ 150 pt per tile, scaled by the font size).
        let cols = type >= .xxLarge || UIScreen.main.bounds.width < 350 ? 1 : 2
        let rows = stride(from: 0, to: tabs.count, by: cols).map { Array(tabs[$0..<min($0 + cols, tabs.count)]) }
        VStack(spacing: 10) {
            ForEach(rows.indices, id: \.self) { r in
                HStack(spacing: 10) {
                    ForEach(Array(rows[r].enumerated()), id: \.element.id) { c, t in
                        MenuTile(tab: t) { onOpen(t.id) }.sdEnter(3 + r * cols + c, step: 0.045)
                    }
                }
            }
        }
    }
}

private struct MenuTile: View {
    let tab: SettingsTabItem
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                ClIconView(icon: tab.icon, size: 18, color: tab.tint)
                    .frame(width: 38, height: 38)
                    .background(tab.tint.opacity(0.13), in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).strokeBorder(tab.tint.opacity(0.28), lineWidth: 1))
                ClText(tab.title, Cl.Roles.rowTitle, lines: 1).frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 64)
            .background(TileBackground(tint: tab.tint))
            .contentShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .buttonStyle(TilePressStyle(tint: tab.tint))
        .accessibilityLabel(tab.title)
    }
}

private struct TileBackground: View {
    let tint: Color
    var body: some View {
        RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Cl.Colors.deep)
            .overlay(RadialGradient(colors: [tint.opacity(0.10), .clear], center: UnitPoint(x: 0.12, y: 0.5), startRadius: 0, endRadius: 180).clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous)))
    }
}

/// Press: the tile squeezes to 0.96 and its border lights up in its own colour (none under Reduce Motion but the border).
private struct TilePressStyle: ButtonStyle {
    let tint: Color
    @ClReduceMotion private var reduce
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(configuration.isPressed ? tint.opacity(0.55) : Cl.Colors.border, lineWidth: 1))
            .scaleEffect(configuration.isPressed && !reduce ? 0.96 : 1)
            .animation(reduce ? nil : .spring(response: 0.25, dampingFraction: 0.6), value: configuration.isPressed)
    }
}

// MARK: - Media editing (was ServerOverviewMediaCard)

/// Picker → desktop validation → position step (animated GIF / WebP kept animated) → upload; a sheet with
/// Upload new… / Remove when a picture exists; Remove confirms.
struct ServerMediaEditor: ViewModifier {
    let server: ServerFfi
    @Binding var kind: String?
    @Binding var pick: String?
    let onUploaded: (String, Data) -> Void
    let onRemove: (String) -> Void
    let onError: (String?) -> Void
    @State private var item: PhotosPickerItem?
    @State private var picking: String?
    @State private var crop: (String, UIImage, Data)?
    @State private var confirmRemove: String?

    func body(content: Content) -> some View {
        content
            .confirmationDialog(kind == "banner" ? "Server banner" : "Server icon", isPresented: Binding(get: { kind != nil }, set: { if !$0 { kind = nil } }), titleVisibility: .visible) {
                let k = kind ?? "icon"
                Button(k == "banner" ? "Upload a new banner" : "Upload a new icon") { kind = nil; KeyboardFocus.resign(); DispatchQueue.main.async { pick = k } }
                Button(k == "banner" ? "Remove banner" : "Remove icon", role: .destructive) { kind = nil; confirmRemove = k }
            }
            .photosPicker(isPresented: Binding(get: { pick != nil }, set: { if !$0 { pick = nil } }), selection: $item, matching: .images)
            .onChange(of: pick) { p in if let p { picking = p } }
            .onChange(of: item) { it in if let it { let k = picking ?? "icon"; Task { await picked(it, k) } } }
            .fullScreenCover(item: Binding(get: { crop.map { CropItem(image: $0.1, data: $0.2) } }, set: { if $0 == nil { crop = nil } })) { ci in
                let k = crop?.0 ?? "icon"
                PanZoomCrop(image: ci.image, circle: false, outW: k == "banner" ? 1200 : 512, outH: k == "banner" ? 480 : 512,
                            title: k == "banner" ? "Position the server banner" : "Position the server icon", animatedSource: ci.data) { data in
                    crop = nil; onUploaded(k, data)
                } onCancel: { crop = nil }
            }
            .confirmationDialog(confirmRemove == "banner" ? "Remove the banner?" : "Remove the server icon?", isPresented: Binding(get: { confirmRemove != nil }, set: { if !$0 { confirmRemove = nil } }), titleVisibility: .visible) {
                Button("Remove", role: .destructive) { if let k = confirmRemove { confirmRemove = nil; onRemove(k) } }
            } message: { Text(confirmRemove == "banner" ? "The server header goes back to plain." : "The server shows its initials instead.") }
    }

    /// Desktop `validateImageUpload`: JPG / PNG / WEBP / GIF, at most 10 MiB; then the position step.
    private func picked(_ it: PhotosPickerItem, _ k: String) async {
        defer { item = nil }
        onError(nil)
        guard let data = try? await it.loadTransferable(type: Data.self), let img = UIImage(data: data) else { onError("Unsupported file type. Use JPG, PNG, WEBP, or GIF."); return }
        if data.count > 10 * 1024 * 1024 { onError(String(format: "File is %.1f MB. Maximum is 10 MB.", Double(data.count) / 1_048_576)); return }
        crop = (k, img, data)
    }
}
