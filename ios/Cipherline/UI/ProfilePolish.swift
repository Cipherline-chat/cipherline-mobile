import SwiftUI
import UIKit

// profile-polish lane (docs/handoff/profile-polish.md) — iOS twins of the Android changes:
// ProfileSurface.kt / ProfileChrome.kt / AvatarPicker.kt / TimeZonePicker.kt / SettingsTop.kt and the
// tag field in ProfileEditor.kt. iOS: WRITTEN BLIND (no Mac build this round).

/// How tall the profile banner is below the status bar (profile-polish #7: was 150).
let profileBannerH: CGFloat = 112

// ── #5: the theme paints the whole profile ───────────────────────────────────────────────────

/// Desktop `themeCardStyle`: the page is a gradient of the two tinted stops; the tint strength comes
/// from the core (`profileThemeSurface`) so every text tone keeps ≥ 4.5:1 and text never flips.
struct ProfileLook {
    let from: Color, to: Color, primary: Color, accent: Color, ring: Color
    init?(primary: String?, accent: String?) {
        guard let p = primary, let a = accent, let s = profileThemeSurface(primary: p, accent: a),
              let f = Color(hex: s.from), let t = Color(hex: s.to), let pr = Color(hex: s.primary), let ac = Color(hex: s.accent), let r = Color(hex: s.ring) else { return nil }
        from = f; to = t; self.primary = pr; self.accent = ac; ring = r
    }
}

private struct ProfileLookKey: EnvironmentKey { static let defaultValue: ProfileLook? = nil }
extension EnvironmentValues {
    var profileLook: ProfileLook? { get { self[ProfileLookKey.self] } set { self[ProfileLookKey.self] = newValue } }
}

/// A card on a profile: the theme's white wash, else the plain surface.
func profileCardFill(_ look: ProfileLook?) -> Color { look != nil ? Color.white.opacity(0.06) : ClDark.Colors.surface }

// ── #2 / #6: the floating bar buttons ───────────────────────────────────────────────────────

struct ProfileBarDisc: View {
    let icon: ClIcon
    var body: some View {
        ClIconView(icon: icon, size: 18, color: .white)
            .frame(width: 40, height: 40)
            .background(ClDark.Colors.abyss.opacity(0.82), in: Circle())
            .overlay(Circle().stroke(Color.white.opacity(0.12), lineWidth: 1))
            .frame(width: 48, height: 48).contentShape(Rectangle())
    }
}

struct ProfileBarButton: View {
    let icon: ClIcon
    let label: String
    let action: () -> Void
    var body: some View { Button(action: action) { ProfileBarDisc(icon: icon) }.buttonStyle(.plain).accessibilityLabel(label) }
}

// ── #3: one badge pill ──────────────────────────────────────────────────────────────────────

/// The SAME capsule for level, Pro, legacy and admin badges (icon + caption, min 28 pt), so a row is one height.
struct BadgePill: View {
    let label: String
    let sfIcon: String
    let color: Color
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: sfIcon).font(.system(size: 12, weight: .semibold)).foregroundStyle(color)
            ClText(label, Cl.Roles.caption, tone: .secondary, lines: 1)
        }
        .padding(.horizontal, 10).padding(.vertical, 5).frame(minHeight: 28)
        .background(color.opacity(0.14), in: Capsule()).overlay(Capsule().stroke(color.opacity(0.3), lineWidth: 1))
    }
}

// ── #4: the picture, full size ──────────────────────────────────────────────────────────────

struct AvatarViewer: View {
    let userId: String
    let name: String
    let onClose: () -> Void
    @State private var image: UIImage?
    @State private var scale: CGFloat = 1
    var body: some View {
        MediaLightbox(favourite: nil, onFavourite: {}, onClose: onClose) {
            Group {
                if let image { ClAnimatedPicture(key: "avatarview:\(userId)", still: image, priority: true, maxPx: 2048).aspectRatio(1, contentMode: .fit) }
                else { ProgressView().tint(.white) }
            }
            .scaleEffect(scale)
            .gesture(MagnificationGesture().onChanged { scale = min(6, max(1, $0)) })
            .onTapGesture(count: 2) { withAnimation(.spring()) { scale = scale > 1 ? 1 : 2.5 } }
            .accessibilityLabel("\(name)'s profile picture")
        }
        .task {
            if let b = await Core.shared.engine.avatar(userId: userId, network: true) { AnimatedMedia.offer("avatarview:\(userId)", b); image = ImageGuard.image(b) }
        }
    }
}

// ── #8: the picture picker frame ────────────────────────────────────────────────────────────

/// The badge is a sibling of the clipped picture (it used to sit inside the clip and lose its outer half).
struct AvatarPickerFrame<Content: View>: View {
    let size: CGFloat
    var cornerRadius: CGFloat? = nil   // nil = circle
    var ring: CGFloat = 0
    var surface: Color = ClDark.Colors.deep
    var badge: String? = "camera.fill"
    let label: String
    let action: () -> Void
    @ViewBuilder let content: () -> Content
    var body: some View {
        Button(action: action) {
            ZStack(alignment: .bottomTrailing) {
                Group {
                    if let r = cornerRadius { content().clipShape(RoundedRectangle(cornerRadius: r)) } else { content().clipShape(Circle()) }
                }
                .padding(ring)
                .background(surface, in: cornerRadius.map { AnyShape(RoundedRectangle(cornerRadius: $0)) } ?? AnyShape(Circle()))
                .frame(width: size, height: size)
                if let badge {
                    Image(systemName: badge).font(.system(size: 12, weight: .bold)).foregroundStyle(ClDark.Colors.onLume)
                        .frame(width: 26, height: 26).background(ClDark.Colors.lume, in: Circle()).overlay(Circle().stroke(surface, lineWidth: 2))
                        .offset(x: cornerRadius == nil ? 1 : 4, y: cornerRadius == nil ? 1 : 4)
                }
            }
        }
        .buttonStyle(.plain).accessibilityLabel(label)
    }
}

// ── #9: the time-zone picker ────────────────────────────────────────────────────────────────

struct ZoneRowModel: Identifiable { let id: String; let city: String; let region: String; let offset: String; let seconds: Int; let abbrev: String; let search: String }

private let zoneAreas: Set<String> = ["Africa", "America", "Antarctica", "Arctic", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific"]

func offsetLabel(_ seconds: Int) -> String {
    if seconds == 0 { return "UTC" }
    let a = abs(seconds), h = a / 3600, m = (a % 3600) / 60
    return "UTC" + (seconds < 0 ? "−" : "+") + "\(h)" + (m != 0 ? String(format: ":%02d", m) : "")
}

func zoneRows() -> [ZoneRowModel] {
    let now = Date()
    return (TimeZone.knownTimeZoneIdentifiers.filter { zoneAreas.contains(String($0.split(separator: "/").first ?? "")) && $0.contains("/") } + ["UTC"]).compactMap { id in
        guard let z = TimeZone(identifier: id) else { return nil }
        let off = z.secondsFromGMT(for: now)
        let parts = id.split(separator: "/").map(String.init)
        let city = parts.last!.replacingOccurrences(of: "_", with: " ")
        let region = parts.count > 1 ? parts.dropLast().joined(separator: " / ").replacingOccurrences(of: "_", with: " ") : "Coordinated Universal Time"
        let ab = z.abbreviation(for: now).flatMap { $0.hasPrefix("GMT") ? nil : $0 } ?? ""
        let ol = offsetLabel(off)
        let forms = [ol, ol.replacingOccurrences(of: "UTC", with: "GMT"), ol.replacingOccurrences(of: "−", with: "-"), String(format: "%+03d:%02d", off / 3600, abs(off % 3600) / 60)]
        let long = z.localizedName(for: .standard, locale: Locale(identifier: "en_US")) ?? ""
        return ZoneRowModel(id: id, city: city, region: region, offset: ol, seconds: off, abbrev: ab, search: ([id, city, region, ab, long] + forms).joined(separator: " ").lowercased())
    }.sorted { ($0.seconds, $0.city) < ($1.seconds, $1.city) }
}

func filterZones(_ rows: [ZoneRowModel], _ q: String) -> [ZoneRowModel] {
    let words = q.lowercased().replacingOccurrences(of: "−", with: "-").split(whereSeparator: \.isWhitespace).map(String.init)
    if words.isEmpty { return rows }
    return rows.filter { r in let s = r.search.replacingOccurrences(of: "−", with: "-"); return words.allSatisfy { s.contains($0) } }
}

/// A full-height page: search at the top, results above the keyboard (SwiftUI keeps the list above it).
struct TimeZonePickerView: View {
    let current: String?
    let onPick: (String) -> Void
    let onBack: () -> Void
    @State private var q = ""
    private let rows = zoneRows()
    private var device: String { TimeZone.current.identifier }
    private func time(_ id: String) -> String { A11yClock.time(Date(), zone: TimeZone(identifier: id)) }   // Accessibility → Time format
    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Time zone", onBack: onBack) { EmptyView() }
            ClSearchField(text: $q, placeholder: "Search a city, region, “CST” or “UTC+5:30”").padding(.horizontal, 14).padding(.vertical, 8)
            ScrollViewReader { proxy in
                List {
                    if q.isEmpty {
                        row("Use device time zone", rows.first { $0.id == device }.map { "\($0.city) · \($0.offset)" } ?? device, time(device), current == device) { onPick(device) }
                    }
                    let shown = filterZones(rows, q)
                    if shown.isEmpty { ClText("No time zone matches “\(q)”. Try a nearby big city or an offset like UTC+2.", Cl.Roles.body, tone: .tertiary) }
                    ForEach(shown) { r in ClTracked {
                        row(r.city, "\(r.region) · \(r.offset)" + (r.abbrev.isEmpty ? "" : " · \(r.abbrev)"), time(r.id), r.id == current) { onPick(r.id) }.id(r.id)
                    }}
                }
                .listStyle(.plain).scrollContentBackground(.hidden)
                .onAppear { if let c = current { proxy.scrollTo(c, anchor: .center) } }
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
    }
    private func row(_ title: String, _ sub: String, _ t: String, _ on: Bool, _ pick: @escaping () -> Void) -> some View {
        Button(action: pick) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) { ClText(title, Cl.Roles.rowTitle, tone: on ? .accent : .body, lines: 1); ClText(sub, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
                Spacer()
                ClText(t, Cl.Roles.monoSm, tone: .secondary)
                if on { Image(systemName: "checkmark").foregroundStyle(Cl.Colors.lume) }
            }.frame(minHeight: 48)
        }
        .listRowBackground(on ? Cl.Colors.lume.opacity(0.1) : Color.clear)
        .accessibilityAddTraits(on ? [.isSelected] : [])
    }
}

// ── A1: the top of Settings — you + status, and one QR scanner ───────────────────────────────

struct SettingsYouBlock: View {
    let onScan: () -> Void
    @ObservedObject private var own = OwnStatus.shared
    @State private var statusOpen = false
    @State private var tag: String?
    var body: some View {
        let st = own.value
        let name = tag.map { String($0.split(separator: "#").first ?? "") } ?? "You"
        HStack(spacing: 8) {
            Button { statusOpen = true } label: {
                HStack(spacing: 12) {
                    // Android SettingsTop: presence on the avatar and the #number beside the name.
                    ClAvatar(id: Core.shared.me ?? "", name: name, size: 40, status: clPresenceOf(st.status.isEmpty ? "online" : st.status), surface: Cl.Colors.surface)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            ClText(name, Cl.Roles.rowTitle, lines: 1)
                            if let t = tag, let n = t.split(separator: "#").dropFirst().first { ClText("#" + n, Cl.Roles.monoSm, tone: .tertiary, lines: 1) }
                        }
                        if st.text != nil || st.emoji != nil { StatusLine(emoji: st.emoji, text: st.text, fallback: nil, size: 16) { ClText($0, Cl.Roles.rowSub, tone: .secondary, lines: 1) } }
                        else { ClText(statusTitle(st.status) + " · Set a custom status", Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
                    }
                    Spacer()
                    ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint)
                }
                .padding(.horizontal, 12).padding(.vertical, 10).frame(minHeight: 64)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16)).overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.border, lineWidth: 1))
            }
            .buttonStyle(.plain).accessibilityLabel("\(name), \(statusTitle(st.status)). Set your status")
            Button(action: onScan) {
                VStack(spacing: 2) { Image(systemName: "qrcode.viewfinder").font(.system(size: 22)).foregroundStyle(Cl.Colors.lume); ClText("Scan", Cl.Roles.caption, tone: .secondary) }
                    .frame(width: 64, height: 64)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16)).overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.border, lineWidth: 1))
            }
            .buttonStyle(.plain).accessibilityLabel("Scan QR code")
        }
        .padding(.bottom, 8)   // member-card lane #3: the caller gives it the same side insets as the search field
        .task { tag = Core.shared.engine.myTag(); await own.refresh() }
        .sheet(isPresented: $statusOpen) { ClPopupHost { StatusSheet { statusOpen = false } } }
    }
    private func statusTitle(_ s: String) -> String { switch s { case "away": "Idle"; case "dnd": "Do Not Disturb"; case "offline": "Offline (appearing offline)"; default: "Online" } }
}

/// = core `history_offer::RETIRED_XFER_CODE`: an older desktop's "Transfer data" QR is recognised only to say where history transfer lives now.
let retiredXferCode = "That transfer code is from an older version of Cipherline. To bring your history over, open Settings › Storage › Transfer from another device on this phone, with both devices on the same Wi‑Fi."

/// One scanner for every code a signed-in phone can act on: a new device's sign-in code (approve it). An older desktop's
/// retired "Transfer data" code points at Settings › Storage. A code it can't use says where it belongs.
struct ScanAnythingView: View {
    let onBack: () -> Void
    @State private var routed: (kind: String, text: String)?
    @State private var note: String?
    var body: some View {
        if let r = routed, r.kind == "link" { LinkScanView(onBack: onBack, initial: r.text) }
        else if let r = routed, r.kind == "near" { NearAddDevicePage(initial: r.text, onClose: onBack) }
        else {
            VStack(alignment: .leading, spacing: 14) {
                ClTopBar(title: "Scan QR code", onBack: onBack) { EmptyView() }
                VStack(alignment: .leading, spacing: 14) {
                    ClText("Point the camera at a Cipherline code: a friend’s profile code, or a new device’s sign-in code.", Cl.Roles.body, tone: .secondary)
                    if let note { ClText(note, Cl.Roles.bodySm, tone: .careful) }
                    QrScannerView { text in
                        let t = text.trimmingCharacters(in: .whitespaces)
                        if Near.enabled && classifyNearText(t) == .cipherline { routed = ("near", t) }   // a proximity sign-in code: straight to the check
                        else if t.hasPrefix("cipherline://link/1?") { routed = ("link", t) }
                        else if t.hasPrefix("cipherline://xfer/1?") { note = retiredXferCode }   // the retired server-relayed history sync
                        else if t.hasPrefix("cipherline://invite/1?") { note = "That code signs in a new phone, and this phone is already signed in. Scan it from the new phone’s sign-in screen instead (Sign in with a QR code → Scan a code from your computer)." }
                        else if let code = FriendLink.codeOf(t) { Task { if await FriendLink.openProfile(code: code) { note = nil; onBack() } else { note = FriendLinkOutcome.noMatchLine } } }   // a friend's profile-share QR: their profile
                        else { note = "That isn’t a Cipherline code this phone can use." }
                    }.frame(height: 300)
                }.padding(.horizontal, 20)
                Spacer()
            }
            .background(Cl.Colors.abyss.ignoresSafeArea())
        }
    }
}

// ── A3: the #number ─────────────────────────────────────────────────────────────────────────

/// Pro members change their #number (`POST /auth/discriminator`); free / trial see it locked and a tap explains.
struct TagFieldView: View {
    let current: UInt32?
    let pendingRename: Bool
    let onSaved: () -> Void
    @State private var draft = ""
    @State private var error: String?
    @State private var saving = false
    @State private var missing = false
    @State private var saved = false
    @ObservedObject private var billing = Billing.shared
    var body: some View {
        let st = billing.statusJson.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
        let can = tagCanChange(effectiveStatus: st?["effective_status"] as? String, subscriptionStatus: st?["subscription_status"] as? String) && !missing
        let state = tagFieldState(draft: draft, current: current, canChange: can, isTrial: (st?["subscription_status"] as? String) == "trial")
        VStack(alignment: .leading, spacing: 6) {
            ClText("#number", Cl.Roles.fieldLabel, tone: .secondary)
            TextField("0000", text: Binding(get: { draft }, set: { draft = tagCleanDraft(raw: $0); error = nil; saved = false }))
                .keyboardType(.numberPad).font(.system(.body, design: .monospaced))
                .padding(.horizontal, 12).frame(height: 44)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 10))
                .disabled(state.kind == "locked" || pendingRename)
                .overlay(alignment: .trailing) { if state.kind == "locked" { Image(systemName: "lock.fill").foregroundStyle(Cl.Colors.faint).padding(.trailing, 10) } }
                .onTapGesture { if state.kind == "locked" { if missing { error = tagSaveError(status: 404, serverMessage: nil) } else { Billing.shared.promptUpgrade("tag") } } }
            if state.kind == "locked" { ClText(missing ? "Coming soon" : "Pro", Cl.Roles.fieldNote, tone: .tertiary) }
            else if pendingRename { ClText("Save the new name first", Cl.Roles.fieldNote, tone: .tertiary) }
            else if state.kind == "invalid" { ClText(state.message, Cl.Roles.fieldNote, tone: .careful) }
            else if state.kind == "ok" { ClButton(saving ? "Saving…" : "Use #\(String(format: "%04d", state.value))", size: .sm, loading: saving) { save(state.value) } }
            else if saved { ClText("Saved", Cl.Roles.fieldNote, tone: .ok) }
            if let error { ClText(error, Cl.Roles.fieldNote, tone: .careful) }
        }
        .frame(width: 108)
        .onAppear { draft = current.map { String(format: "%04d", $0) } ?? "" }
        .task { if billing.statusJson == nil { await billing.refresh() } }
    }
    private func save(_ v: UInt32) {
        saving = true; error = nil
        Task {
            do { _ = try await apiObj("POST", "/auth/discriminator", ["discriminator": String(format: "%04d", v)]); saved = true; onSaved() }
            catch {
                let m = errorText(error)
                // The core passes the server's words, not its status: recognise each refusal by them.
                let l = m.lowercased()
                let code: UInt16 = l.contains("cannot post") || l.contains("not found") ? 404 : l.contains("pro feature") || l.contains("paid pro") ? 403
                    : l.contains("is taken") ? 409 : l.contains("too many") ? 429 : l.contains("0000") || l.contains("digits") ? 400 : 0
                if code == 404 { missing = true }
                self.error = tagSaveError(status: code, serverMessage: m.components(separatedBy: " (HTTP").first)
            }
            saving = false
        }
    }
}

// ── profile-preview lane: ONE gradient for every themed profile surface ─────────────────────

/// The profile gradient (desktop CSS 165deg, first colour on top) for a box of any size: the line comes
/// from the core (`profileGradientLine`) so iOS, Android and desktop paint the same direction. iOS: written blind.
struct ProfileGradient: View {
    let top: Color
    let bottom: Color
    var body: some View {
        GeometryReader { g in
            let w = max(g.size.width, 1), h = max(g.size.height, 1)
            let l = profileGradientLine(w: Double(w), h: Double(h), offsetY: 0)
            LinearGradient(colors: [top, bottom], startPoint: UnitPoint(x: l[0] / Double(w), y: l[1] / Double(h)), endPoint: UnitPoint(x: l[2] / Double(w), y: l[3] / Double(h)))
        }
    }
}
