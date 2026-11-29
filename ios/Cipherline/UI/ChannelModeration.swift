import SwiftUI

// SLOWMODE + AGE-RESTRICTED channels and GRADIENT role names (lane desktop-gaps; desktop 0fdb6d9cc / 717ce4925).
// Twin of Android `ui/ChannelModeration.kt`. The server enforces slowmode and the 18+ gate; everything here is
// presentation. Logic + wording live in core `channel_moderation.rs` / `role_gradient.rs`.

// MARK: - Gradient role names

/// The two readable stops of a gradient name on the theme on screen, or nil for a solid name.
func roleNameStops(_ primary: String?, _ secondary: String?, island: Bool = false) -> [Color]? {
    let p = ClTheme.here(island: island)
    guard RoleGradientRule.usesGradient(highContrast: p.highContrast, nameMinContrast: p.nameMinContrast, primary: primary, secondary: secondary),
          let a = ClTheme.nameColor(primary, island: island), let b = ClTheme.nameColor(secondary, island: island), a != b else { return nil }
    return [a, b]
}

/// A role-coloured name: solid as before, or a left-to-right gradient (primary → secondary). VoiceOver reads the base text.
struct RoleNameText: View {
    let text: String
    var role: Cl.TypeRole = Cl.Roles.rowTitle
    let solid: Color?
    let primary: String?
    let secondary: String?
    var lines: Int? = 1
    @Environment(\.clIsland) private var island
    var body: some View {
        if let stops = roleNameStops(primary, secondary, island: island) {
            ClText(text, role, color: stops[0], lines: lines)
                .overlay {
                    LinearGradient(colors: stops, startPoint: .leading, endPoint: .trailing)
                        .mask(ClText(text, role, color: .white, lines: lines))
                        .accessibilityHidden(true)
                }
        } else {
            ClText(text, role, color: solid, lines: lines)
        }
    }
}

/// Desktop `roleSwatchBackground`: a role's dot / chip swatch — the 135° gradient when it has one, else solid.
func roleSwatch(_ primary: Color?, _ secondaryHex: String?, fallback: Color) -> AnyShapeStyle {
    guard let primary else { return AnyShapeStyle(fallback) }
    if let s = secondaryHex.flatMap(colorFromHex) { return AnyShapeStyle(LinearGradient(colors: [primary, s], startPoint: .topLeading, endPoint: .bottomTrailing)) }
    return AnyShapeStyle(primary)
}

// MARK: - Thread: header chips, strip, countdown

/// "18+" and a clock with the slowmode ("30s") after the channel name.
struct ModerationChips: View {
    let m: ChannelModerationFfi
    var body: some View {
        HStack(spacing: 4) {
            if m.ageRestricted { chip("18+", icon: nil, label: "Age-restricted channel (18+)") }
            if m.slowmodeSeconds > 0 { chip(m.chip, icon: .clock, label: m.chipTitle) }
        }
        .fixedSize()
    }
    private func chip(_ t: String, icon: ClIcon?, label: String) -> some View {
        HStack(spacing: 3) {
            if let icon { ClIconView(icon: icon, size: 10, color: Cl.Colors.glowText) }
            ClText(t, Cl.Roles.monoSm, color: Cl.Colors.glowText, lines: 1)
        }
        .padding(.horizontal, 5).padding(.vertical, 1)
        .background(Cl.Colors.glow.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Cl.Colors.glow.opacity(0.28), lineWidth: 1))
        .accessibilityElement(children: .ignore).accessibilityLabel(label)
    }
}

/// Desktop's composer strip while the window runs: "Slowmode: 0:23 — you can send again then. Keep typing."
struct SlowmodeStrip: View {
    let leftMs: UInt64
    var body: some View {
        if leftMs > 0 {
            HStack(spacing: 6) {
                ClIconView(icon: .clock, size: 12, color: Cl.Colors.glowText)
                ClText("Slowmode: \(formatCountdown(ms: leftMs))", Cl.Roles.caption, color: Cl.Colors.glowText, lines: 1).monospacedDigit()
                ClText("— you can send again then. Keep typing.", Cl.Roles.caption, color: Cl.Colors.glowText.opacity(0.7), lines: 2)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(Cl.Colors.glow.opacity(0.10), in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.glow.opacity(0.2), lineWidth: 1))
            .padding(.horizontal, 10).padding(.vertical, 2)
            .accessibilityElement(children: .combine)
        }
    }
}

/// The countdown that replaces Send while the window runs (desktop `slowmode-chip`).
struct SlowmodeSendChip: View {
    let leftMs: UInt64
    var body: some View {
        let t = formatCountdown(ms: leftMs)
        ClText(t, Cl.Roles.monoSm, color: Cl.Colors.glowText, lines: 1).frame(minWidth: 48, minHeight: 44)
            .accessibilityLabel("Slowmode, \(SlowmodeSpeech.words(ms: leftMs)) left")
    }
}

// MARK: - The age gate

/// Shown INSTEAD of an age-restricted channel until this ACCOUNT confirmed 18+ (desktop `AgeGatePane`). A self-attestation
/// remembered on the account (every device agrees), never a date of birth; nothing of the channel is fetched meanwhile (core).
/// Buttons stack like desktop's narrow layout: confirm, then "Go back"; the back button / swipe = Go back.
struct AgeGateView: View {
    let channelName: String
    let onBack: () -> Void
    var confirm: () async throws -> Void = { try await Core.shared.engine.confirmAgeGate() }
    /// DEBUG gallery only: press confirm on appear (to show the error state without a tap).
    var autoConfirm = false
    @State private var busy = false
    @State private var error: String?
    private let copy = moderationCopy()
    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "# \(channelName)", onBack: { if !busy { onBack() } }) { EmptyView() }
            GeometryReader { g in ScrollView {
                VStack(spacing: 16) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 16).fill(Cl.Colors.glow.opacity(0.10))
                        RoundedRectangle(cornerRadius: 16).strokeBorder(Cl.Colors.glow.opacity(0.25), lineWidth: 1)
                        ClIconView(icon: .shieldAlert, size: 26, color: Cl.Colors.glowText)
                    }.frame(width: 56, height: 56).accessibilityHidden(true)
                    VStack(spacing: 4) {
                        ClText(copy.gateTitle, Cl.Roles.modalTitle, align: .center).accessibilityAddTraits(.isHeader)
                        ClText("#\(channelName)", Cl.Roles.caption, tone: .tertiary, align: .center, lines: 1)
                    }
                    ClText(copy.gateBody, Cl.Roles.bodySm, tone: .secondary, align: .center).frame(maxWidth: 440)
                    if let error {
                        ClText(error, Cl.Roles.caption, tone: .careful)
                            .padding(.horizontal, 12).padding(.vertical, 8).frame(maxWidth: 440, alignment: .leading)
                            .background(Cl.Colors.flash.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
                            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Cl.Colors.flash.opacity(0.3), lineWidth: 1))
                    }
                    VStack(spacing: 8) {
                        ClButton(busy ? "Saving…" : error != nil ? "Try again" : copy.gateConfirm, loading: busy, fullWidth: true) { press() }
                        ClButton("Go back", variant: .ghost, enabled: !busy, fullWidth: true) { onBack() }
                    }
                    .frame(maxWidth: 440).padding(.top, 4)
                }
                .padding(.horizontal, 24).padding(.vertical, 32)
                .frame(maxWidth: .infinity, minHeight: g.size.height)   // centred like desktop's pane
            } }
            .background(Cl.Colors.deep)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .onChange(of: error) { e in if let e { UIAccessibility.post(notification: .announcement, argument: e) } }
        .onAppear { if autoConfirm { press() } }
    }
    private func press() {
        guard !busy else { return }
        busy = true; error = nil
        Task { @MainActor in
            // Success flips every restricted channel to confirmed (serversChanged): the channel page swaps the gate for the thread.
            do { try await confirm() } catch { self.error = errorText(error); busy = false }
        }
    }
}

/// A server text channel: the gate while it is age-gated for this account, else the thread. Re-checks on serversChanged.
struct ChannelPage<Thread: View>: View {
    let channel: ChannelFfi
    let onBack: () -> Void
    @ViewBuilder var thread: () -> Thread
    @State private var gated: Bool? = nil
    var body: some View {
        Group {
            if gated ?? channel.ageGated { AgeGateView(channelName: channel.name, onBack: onBack) }
            else { thread() }
        }
        // smooth-ios: the confirmation re-check runs on a worker. As a plain `.task` it was a synchronous core read on the main thread in the
        // first frames of the push slide. Until it answers, the row's own `ageGated` decides (as it did for the first body before).
        .task(id: channel.channelId) {
            let id = channel.channelId, fallback = channel.ageGated
            let g = await engineIO { Core.shared.engine.channelModeration(channelId: id)?.ageGated ?? fallback }
            if !Task.isCancelled { gated = g }
        }
        .onReceive(Core.shared.events) { e in
            guard case .serversChanged = e else { return }
            let id = channel.channelId
            Task { @MainActor in gated = await engineIO { Core.shared.engine.channelModeration(channelId: id)?.ageGated ?? false } }
        }
    }
}

// MARK: - Channel settings / create: "Moderation"

/// Desktop `ChannelModerationSection`: Slowmode (pushes the ladder) and Age-restricted (a toggle), each with desktop's hint.
struct ChannelModerationSection: View {
    let slowmode: UInt32
    @Binding var ageRestricted: Bool
    var enabled = true
    let onPick: (UInt32) -> Void
    private let copy = moderationCopy()
    var body: some View {
        FlowSection(title: "Moderation") {
            NavigationLink { SlowmodePickerList(current: slowmode, onPick: onPick) } label: {
                // The hint spans the row's width under title + value (as a `sub` it was squeezed beside the value).
                VStack(alignment: .leading, spacing: 0) {
                    FlowValueRow(title: "Slowmode", value: slowmodeLabel(seconds: slowmode), icon: .clock).linked()
                    ClText(copy.slowmodeHint, Cl.Roles.rowSub, tone: .tertiary).padding(.leading, 32).padding(.bottom, 4)
                }
                .accessibilityElement(children: .combine)
            }
            .disabled(!enabled)
            HStack(spacing: 12) {
                ClIconView(icon: .shieldAlert, size: 20, color: enabled ? Cl.Colors.muted : Cl.Colors.faint)
                VStack(alignment: .leading, spacing: 2) {
                    ClText("Age-restricted", Cl.Roles.rowTitle)
                    ClText(copy.ageRestrictedHint, Cl.Roles.rowSub, tone: .tertiary)
                }.frame(maxWidth: .infinity, alignment: .leading)
                ClToggle(isOn: $ageRestricted).environment(\.clRowLabel, "Age-restricted").disabled(!enabled)
            }
        }
    }
}

/// The slowmode ladder as a single-select page (desktop's select). Applies on tap and goes back.
struct SlowmodePickerList: View {
    let current: UInt32
    let onPick: (UInt32) -> Void
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        FlowForm {
            ClText(moderationCopy().slowmodeHint, Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 6)
            FlowSection {
                ForEach(slowmodeOptions(), id: \.seconds) { o in
                    FlowChoiceRow(title: o.label, selected: o.seconds == current) { onPick(o.seconds); dismiss() }
                }
            }
        }
        .flowTitle("Slowmode")
    }
}

// MARK: - Role editor: "Gradient"

/// Desktop "Gradient" card: a toggle (off without a role colour), then the end colour (presets + custom hex), the
/// `#primary → #secondary` line and the role name in the gradient; a note when this theme had to adjust a stop.
struct RoleGradientSection: View {
    let serverId: String
    let role: AdminRoleFfi
    let presets: [String]
    var enabled = true
    let patch: (@escaping () async throws -> Void) -> Void
    @State private var custom = ""
    private let copy = moderationCopy()
    var body: some View {
        let primary = role.colorHex
        let on = primary != nil && role.secondaryHex != nil
        FlowSection(title: "Gradient") {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    ClText("Gradient", Cl.Roles.rowTitle, tone: enabled && primary != nil ? .body : .tertiary)
                    ClText(primary != nil ? copy.gradientHintOn : copy.gradientHintNoPrimary, Cl.Roles.rowSub, tone: .tertiary)
                }.frame(maxWidth: .infinity, alignment: .leading)
                ClToggle(isOn: Binding(get: { on }, set: { v in
                    guard let p = primary else { return }
                    let end = v ? gradientStart(primaryHex: p, palette: presets) : nil
                    if v && end == nil { return }
                    custom = end ?? ""
                    patch { try await Core.shared.engine.setRoleSecondaryColor(serverId: serverId, roleId: role.roleId, hex: end) }
                })).environment(\.clRowLabel, "Gradient").disabled(!enabled || primary == nil)
            }
            if on, let p = primary, let s = role.secondaryHex {
                VStack(alignment: .leading, spacing: 10) {
                    ClText("Gradient end color", Cl.Roles.caption, tone: .tertiary)
                    SrvFlow {
                        ForEach(presets, id: \.self) { c in
                            let active = s.lowercased() == c.lowercased()
                            Button { custom = c.lowercased(); patch { try await Core.shared.engine.setRoleSecondaryColor(serverId: serverId, roleId: role.roleId, hex: c) } } label: {
                                Circle().fill(colorFromHex(c) ?? .gray).frame(width: 30, height: 30)
                                    .overlay(Circle().strokeBorder(active ? Cl.Colors.text : .clear, lineWidth: 2))
                                    .frame(width: 44, height: 44).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain).disabled(!enabled)
                            .accessibilityLabel("Gradient end color \(c)").accessibilityAddTraits(active ? [.isSelected, .isButton] : .isButton)
                        }
                    }
                    ClInput(text: $custom, label: "Custom end colour (#rrggbb)", placeholder: "#9b59b6", enabled: enabled, plain: true)
                    let trimmed = custom.trimmingCharacters(in: .whitespaces)
                    let valid = trimmed.range(of: "^#?[0-9a-fA-F]{6}$", options: .regularExpression) != nil
                    if enabled && !trimmed.isEmpty && trimmed.replacingOccurrences(of: "#", with: "").lowercased() != s.replacingOccurrences(of: "#", with: "").lowercased() {
                        ClButton("Use this colour", size: .sm, enabled: valid) { patch { try await Core.shared.engine.setRoleSecondaryColor(serverId: serverId, roleId: role.roleId, hex: "#" + trimmed.replacingOccurrences(of: "#", with: "")) } }
                    }
                    HStack(spacing: 10) {
                        ClText("\(p) → \(s)", Cl.Roles.monoSm, tone: .secondary, lines: 1)
                        RoleNameText(text: role.name, solid: Cl.Colors.text, primary: p, secondary: s)
                    }
                    if adjusted(p, s) { ClText("Shown slightly adjusted on this theme so names stay readable.", Cl.Roles.caption, tone: .tertiary) }
                }
                .padding(.vertical, 6)
            }
        }
        .onAppear { custom = role.secondaryHex ?? "" }
    }
    private func adjusted(_ p: String, _ s: String) -> Bool {
        guard ClTheme.palette.nameMinContrast > 1 else { return false }
        return ClTheme.nameColor(p) != colorFromHex(p) || ClTheme.nameColor(s) != colorFromHex(s)
    }
}
