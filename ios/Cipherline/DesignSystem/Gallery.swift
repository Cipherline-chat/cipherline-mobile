import SwiftUI

/// The design kit — a page-for-page mirror of the RN app's dev gallery (and the Compose one).
struct GalleryView: View {
    @State var page: String
    let onSelfTest: () -> Void

    init(initialPage: String, onSelfTest: @escaping () -> Void) {
        _page = State(initialValue: initialPage)
        self.onSelfTest = onSelfTest
    }

    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Design kit", subtitle: "v1.0 · every primitive, every state") { EmptyView() }
            ScrollView(.horizontal, showsIndicators: false) {
                ClSegmented(value: $page, options: [.init(value: "foundations", label: "Foundations"), .init(value: "buttons", label: "Buttons"), .init(value: "controls", label: "Controls"), .init(value: "content", label: "Content")])
                    .padding(.horizontal, Cl.Spacing.md).padding(.vertical, Cl.Spacing.sm)
            }
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
            ScrollView {
                VStack(alignment: .leading, spacing: Cl.Spacing.xxl) {
                    switch page {
                    case "buttons": ButtonsPage()
                    case "controls": ControlsPage()
                    case "content": ContentPage()
                    default: FoundationsPage(onSelfTest: onSelfTest)
                    }
                }
                .padding(Cl.Spacing.lg).padding(.bottom, 96)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .id(page)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
    }
}

private struct Section<C: View>: View {
    let title: String
    var note: String? = nil
    @ViewBuilder var content: () -> C
    var body: some View {
        VStack(alignment: .leading, spacing: Cl.Spacing.sm) {
            ClSectionLabel(text: title, tone: .accent, padded: false)
            if let note { ClText(note, Cl.Roles.caption, tone: .tertiary) }
            VStack(alignment: .leading, spacing: Cl.Spacing.md) { content() }
        }
    }
}

/// Wrapping row (FlowRow) — SwiftUI `Layout`, iOS 16.
private struct Flow: Layout {
    var spacing: CGFloat = Cl.Spacing.md
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0, maxX: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > 0 && x + sz.width > w { x = 0; y += line + spacing; line = 0 }
            x += sz.width + spacing; line = max(line, sz.height); maxX = max(maxX, x - spacing)
        }
        // Report the proposed width when one is given, so placement gets those bounds back.
        return CGSize(width: proposal.width.map { min($0, maxX) } ?? maxX, height: y + line)
    }
    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = b.minX, y = b.minY, line: CGFloat = 0
        var rows: [[(LayoutSubview, CGSize)]] = [[]]
        // Wrap at the SAME width the size pass used, or the two passes disagree on line count.
        let limit = b.minX + (proposal.width ?? b.width)
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > b.minX && x + sz.width > limit { rows.append([]); x = b.minX }
            rows[rows.count - 1].append((s, sz)); x += sz.width + spacing
        }
        for row in rows {
            line = row.map(\.1.height).max() ?? 0
            x = b.minX
            for (s, sz) in row {
                s.place(at: CGPoint(x: x, y: y + (line - sz.height) / 2), proposal: ProposedViewSize(sz))
                x += sz.width + spacing
            }
            y += line + spacing
        }
    }
}

private struct Cell<C: View>: View {
    let label: String
    @ViewBuilder var content: () -> C
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            content()
            ClText(label, Cl.Roles.monoSm, tone: .tertiary, lines: 1)
        }
    }
}

private struct Swatch: View {
    let name: String
    let color: Color
    let hex: String
    var dark = false
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            RoundedRectangle(cornerRadius: Cl.Radii.md, style: .continuous).fill(color).frame(width: 96, height: 40)
                .overlay(RoundedRectangle(cornerRadius: Cl.Radii.md, style: .continuous).strokeBorder(dark ? Cl.Colors.border : .clear, lineWidth: 1))
            ClText(name, Cl.Roles.monoSm, tone: .secondary, lines: 1)
            ClText(hex, Cl.Roles.monoSm, tone: .tertiary, lines: 1)
        }
        .frame(width: 96, alignment: .leading)
    }
}

private struct FoundationsPage: View {
    let onSelfTest: () -> Void
    var body: some View {
        Section(title: "On-device self-tests") { ClButton("Crypto self-test", size: .sm, action: onSelfTest) }
        Section(title: "Colour — the deep", note: "Dark → light. Depth comes from these steps and hairline sheets, not drop shadows.") {
            Flow {
                Swatch(name: "abyss", color: Cl.Colors.abyss, hex: "#0B0F1E", dark: true); Swatch(name: "sink", color: Cl.Colors.sink, hex: "#0A1120", dark: true); Swatch(name: "deep", color: Cl.Colors.deep, hex: "#131A30", dark: true)
                Swatch(name: "surface", color: Cl.Colors.surface, hex: "#1C2542"); Swatch(name: "raise", color: Cl.Colors.raise, hex: "#243056"); Swatch(name: "border", color: Cl.Colors.border, hex: "#2A3558")
            }
        }
        Section(title: "Colour — meaning", note: "Lume = you & secure. Flash = others & careful. Never swapped.") {
            Flow {
                Swatch(name: "lume", color: Cl.Colors.lume, hex: "#25E0C8"); Swatch(name: "lume-press", color: Cl.Colors.lumePress, hex: "#12B79F"); Swatch(name: "lume-deep", color: Cl.Colors.lumeDeep, hex: "#0E8F7C")
                Swatch(name: "flash", color: Cl.Colors.flash, hex: "#FF6B5E"); Swatch(name: "flash-press", color: Cl.Colors.flashPress, hex: "#D14A3F"); Swatch(name: "flash-deep", color: Cl.Colors.flashDeep, hex: "#B23A30")
                Swatch(name: "glow", color: Cl.Colors.glow, hex: "#FFC94D"); Swatch(name: "ok", color: Cl.Colors.ok, hex: "#4ADE80"); Swatch(name: "text", color: Cl.Colors.text, hex: "#F4F7FF")
            }
        }
        Section(title: "Type") {
            ClText("Display — Fredoka 24", Cl.Roles.display)
            ClText("Title — Fredoka 21", Cl.Roles.title)
            ClText("Body — Nunito 15. Every message is end-to-end encrypted.", Cl.Roles.body)
            ClText("Label — Nunito 800", Cl.Roles.label)
            ClText("Caption — Nunito 12.5", Cl.Roles.caption, tone: .tertiary)
            ClText("mono — 0x25E0C8 · 12:04", Cl.Roles.mono, tone: .secondary)
        }
    }
}

private struct ButtonsPage: View {
    @State private var agree = false
    @State private var muted = false
    @State private var loading = false
    var body: some View {
        Section(title: "Variants", note: "Only primaries get the sheet stack. Press: seat −2 + bulge; release: crush & bloom.") {
            ForEach([("primary", ClButtonVariant.primary), ("danger", .danger), ("ok", .ok), ("ghost", .ghost), ("link", .link)], id: \.0) { name, v in
                Flow { ClButton(name, variant: v) {}; ClButton("disabled", variant: v, enabled: false) {} }
            }
        }
        Section(title: "Hero — ceremony only", note: "Shine sweeps every 6.5 s; each press throws more confetti (10 → 26), then settles.") {
            ClButton("Create server", variant: .hero) {}.frame(maxWidth: .infinity).padding(.top, 70)
        }
        Section(title: "Sizes") {
            Flow { ForEach(ClButtonSize.allCases, id: \.self) { s in ClButton("\(s)", size: s) {} } }
            Flow { ForEach(ClButtonSize.allCases, id: \.self) { s in ClButton("ghost \(s)", variant: .ghost, size: s) {} } }
            ClButton("Full width", fullWidth: true) {}
        }
        Section(title: "Icons & meaning-animations", note: "Press: the plane flies, the handset hangs up, the can shakes, the star twists. Spam never restarts them.") {
            Flow {
                Cell(label: "send") { ClButton(icon: .send, iconOnly: true, accessibilityLabel: "Send") {} }
                Cell(label: "leave") { ClButton(variant: .danger, icon: .phoneHangUp, iconOnly: true, accessibilityLabel: "Leave call") {} }
                Cell(label: "trash") { ClButton(variant: .ghost, icon: .trash, iconOnly: true, accessibilityLabel: "Delete") {} }
                Cell(label: "star") { ClButton(icon: .star, iconOnly: true, accessibilityLabel: "Favourite") {} }
                Cell(label: "sm") { ClButton(size: .sm, icon: .plus, iconOnly: true, accessibilityLabel: "Add") {} }
            }
            Flow { ClButton("Send", icon: .send) {}; ClButton("Archive", variant: .ghost, icon: .archive) {} }
        }
        Section(title: "Mute toggles", note: "The slash draws itself. Flip mute 5× in 2.5 s: the mic gets dizzy (once per session).") {
            Cell(label: muted ? "muted" : "live") { ClButton(variant: muted ? .danger : .ghost, icon: muted ? .micOff : .mic, iconOnly: true, accessibilityLabel: muted ? "Unmute" : "Mute") { muted.toggle() } }
        }
        Section(title: "Disabled → wake pop", note: "Sea glass, smashed in. Tick the box: it pops awake while the colour floods back. Poke it disabled 3×.") {
            ClCheckbox(checked: $agree, label: "I understand my recovery key is the only way back in")
            Flow { ClButton("Continue", enabled: agree) {}; ClButton("Delete account", variant: .danger, enabled: agree) {} }
        }
        Section(title: "Loading", note: "Typing dots; the sheets breathe.") {
            Flow { ClButton("Encrypt", loading: loading) { loading = true }; ClButton("Stop", variant: .ghost, size: .sm) { loading = false }; ClButton("x", loading: true) {} }
        }
        Section(title: "Icon buttons (IconBtn)", note: "44 × 44, scale .9 on the spring.") {
            Flow {
                ClIconButton(icon: .back, label: "Back") {}
                ClIconButton(icon: .search, label: "Search") {}
                ClIconButton(icon: .plus, label: "New message", tone: Cl.Colors.lume, strokeWidth: 2.4) {}
                ClIconButton(icon: .calls, label: "Call") {}
                ClIconButton(icon: .moreVertical, label: "More") {}
                ClIconButton(icon: .mic, label: "Mic on", active: true) {}
                ClIconButton(icon: .phoneHangUp, label: "Hang up", variant: .danger, active: true) {}
                ClIconButton(icon: .settings, label: "Settings", enabled: false) {}
            }
            ClText("plain · tone · active · danger · disabled", Cl.Roles.caption, tone: .tertiary)
        }
    }
}

private struct ControlsPage: View {
    @State private var a = true
    @State private var b = false
    @State private var c1 = true
    @State private var c2 = false
    @State private var radio = "all"
    @State private var seg = "channels"
    @State private var seg2 = "online"
    @State private var name = ""
    @State private var code = "12"
    @State private var secret = "correct horse battery staple"
    @State private var query = ""
    var body: some View {
        Section(title: "Toggles", note: "Knob spring-slides; squishes ×.85 while held. Flip one 6× in 3 s.") {
            ClToggle(isOn: $a, label: "Read receipts", description: "Tell people when you've read their messages")
            ClToggle(isOn: $b, label: "Show message previews")
            ClToggle(isOn: .constant(true), label: "Disabled, on", enabled: false)
        }
        Section(title: "Checkboxes", note: "The button at 22 pt; the check draws itself.") {
            ClCheckbox(checked: $c1, label: "Back up attachments")
            ClCheckbox(checked: $c2, label: "Include call history")
            ClCheckbox(checked: .constant(false), label: "Some of these", indeterminate: true)
        }
        Section(title: "Radios", note: "The dot springs in.") {
            ClRadioGroup(value: $radio, options: [.init(value: "all", label: "All messages"), .init(value: "mentions", label: "@mentions only"), .init(value: "nothing", label: "Nothing", description: "You can still see the badge.")])
        }
        Section(title: "Segmented", note: "Lume indicator slides with a mild bounce. Re-measures snap; only a new selection animates.") {
            ClSegmented(value: $seg, options: [.init(value: "channels", label: "Channels"), .init(value: "calls", label: "Calls")])
            ClSegmented(value: $seg2, options: [.init(value: "all", label: "All"), .init(value: "online", label: "Online"), .init(value: "pending", label: "Pending", count: 2)])
        }
        Section(title: "Inputs", note: "Focus inhales a soft lume glow; errors shake; the lume note is the egg slot.") {
            ClInput(text: $name, label: "Display name", placeholder: "What should people call you?", helper: "Shown to everyone you talk to.")
            ClInput(text: $code, label: "Verification code", error: !code.isEmpty && code.count < 6 ? "Six digits." : nil, keyboard: .numberPad)
            ClInput(text: $secret, label: "Passphrase", secure: true)
            ClInput(text: .constant("read-only"), label: "Disabled", enabled: false)
        }
        Section(title: "Search", note: "Try \"password\", \"secrets\", \"keys\" — or \"cuttlefish\".") {
            ClSearchField(text: $query, placeholder: "Search people, groups, messages")
            ClSearchField(text: .constant(""), placeholder: "Read-only entry (opens search)", onTap: {})
        }
        Section(title: "Row of controls") {
            Flow { ClToggle(isOn: $a).fixedSize(); ClCheckbox(checked: $c1).fixedSize() }
        }
    }
}

private struct ContentPage: View {
    @State private var badge = 3
    @State private var active = "worklt"
    private let dms: [(String, String, ClPresence, String, String, Int)] = [
        ("tatakai", "Tatakai", .offline, "got the alpha build", "7:47 PM", 0),
        ("worklt", "workLT", .online, "whats good", "5:31 PM", 2),
        ("zalais", "zalais", .online, "Sent an attachment", "4:02 PM", 0),
        ("jason", "Jason", .away, "reopening. it winked at me", "Tue", 0),
    ]
    var body: some View {
        Section(title: "Avatars", note: "Tones: lume = you; flash / raise / surface = others. Poke one: online bounces, dnd shakes no.") {
            Flow { ForEach(["lume", "flash", "raise", "surface"], id: \.self) { t in Cell(label: t) { ClAvatar(id: t, name: t == "lume" ? "dawson" : "Tatakai", size: 42) } } }
            Flow {
                ForEach([("online", ClPresence.online), ("idle", .away), ("dnd", .dnd), ("off", .offline)], id: \.0) { l, p in Cell(label: l) { ClAvatar(id: "p-\(l)", name: "workLT", size: 42, status: p) } }
                Cell(label: "you") { ClAvatar(id: "me", name: "dawson", size: 42, status: .online, isSelf: true) }
            }
            Flow { ForEach([24, 34, 36, 42, 58, 72], id: \.self) { s in Cell(label: "\(s)") { ClAvatar(id: "size", name: "Jason", size: CGFloat(s), status: .online) } } }
        }
        Section(title: "Badges, roles, chips", note: "Pops per update; crossing 99+ jiggles once.") {
            Flow {
                ClBadge(count: badge); ClBadge(count: badge, tone: .warm); ClBadge(count: badge, tone: .accent); ClBadge(count: 0, dot: true)
                ClButton("+1", variant: .ghost, size: .sm) { badge += 1 }
                ClButton("99+", variant: .ghost, size: .sm) { badge = 120 }
                ClButton("reset", variant: .ghost, size: .sm) { badge = 3 }
            }
            Flow { ClChip(label: "Encrypted", tone: .accent); ClChip(label: "Beta", tone: .warm) }
        }
        Section(title: "Typing") { ClTypingDots(color: Cl.Colors.lume) }
        Section(title: "Rows (the prototype Row)", note: "Press: surface wash + .985. Long-press = the desktop's right-click.") {
            VStack(alignment: .leading, spacing: 0) {
                ClSectionLabel(text: "Direct messages")
                ForEach(dms, id: \.0) { d in
                    ClListRow(title: d.1, subtitle: d.3, meta: d.4, badge: d.5, active: active == d.0, dim: d.2 == .offline && d.5 == 0, chevron: false, onTap: { active = d.0 }) {
                        ClAvatar(id: d.0, name: d.1, size: 42, status: d.2, surface: active == d.0 ? Cl.Colors.surface : Cl.Colors.deep)
                    }
                }
                ClSectionLabel(text: "Channels")
                ClListRow(title: "general", badge: 4, displayTitle: true, compact: true, chevron: false, onTap: {}) { ClIconView(icon: .channel, size: 18, color: Cl.Colors.faint) }
                ClListRow(title: "Bugs and Issues", displayTitle: true, compact: true, chevron: false, onTap: {}) { ClIconView(icon: .dsBug, size: 18, color: Cl.Colors.faint) }
                ClListRow(title: "Notifications", subtitle: "All messages", onTap: {})
                ClListRow(title: "Sign out of this device", destructive: true, onTap: {})
            }
            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: Cl.Radii.xl, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Cl.Radii.xl, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: Cl.Radii.xl, style: .continuous))
        }
        Section(title: "Dividers & labels") { ClDivider(label: "New messages"); ClDivider() }
        Section(title: "Empty state") {
            ClEmptyState(title: "Your circle is quiet for now", body_: "Add people you trust. Every message is end-to-end encrypted — just you and them.") { ClButton("Add a friend") {} }
        }
    }
}
