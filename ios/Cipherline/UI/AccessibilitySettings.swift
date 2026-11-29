import SwiftUI

/// Settings → Accessibility (desktop staging `panes/AccessibilityPane.tsx` + `ReadabilityCards.tsx` + `MotionEffectsCard.tsx`;
/// Android twin `ui/AccessibilitySettings.kt`): the same cards in the same order with desktop's labels, choices, defaults and
/// stored values (spec `docs/specs/accessibility.md`). Phone differences: the interface size is held to what the screen can lay
/// out, "Only on hover or focus" is "Only when tapped", and iOS Reduce Motion always keeps motion reduced. Everything applies at
/// once (DesignSystem/A11y.swift).
struct AccessibilityPaneView: View {
    var body: some View {
        A11ySizeCard()
        A11yMessagesCard()
        A11yTextCard()
        A11yFocusLinksCard()
        A11yPopUpCard()
        A11yMotionCard()
    }
}

/// Opens a settings pane from inside another one (Appearance's Motion pointer → Accessibility).
final class SettingsPaneNav: ObservableObject {
    static let shared = SettingsPaneNav()
    @Published var open: SettingsPane?
}

private enum Key {
    static let density = "cipherline_a11y_density", font = "cipherline_a11y_font", leading = "cipherline_a11y_leading"
    static let tracking = "cipherline_a11y_tracking", focus = "cipherline_a11y_focus", links = "cipherline_a11y_links"
    static let time = "cipherline_a11y_time", toast = "cipherline_a11y_toast", text = "cipherline_msg_text_px", gap = "cipherline_a11y_group_gap"
}

/// A one-of-few choice as desktop's `A11yChoice` (radiogroup): two options are a segmented track; three are a radio list, which
/// never clips at a large text size.
private struct A11yChoice: View {
    let label: String
    let options: [(String, String)]
    let value: String
    let onPick: (String) -> Void
    var body: some View {
        if options.count > 2 {
            ClRadioGroup(value: Binding(get: { value }, set: { onPick($0) }), options: options.map { ClOption(value: $0.0, label: $0.1) })
        } else {
            SdSegmented(options: options.map(\.1), selected: max(0, options.firstIndex { $0.0 == value } ?? 0), label: label) { onPick(options[$0].0) }
        }
    }
}

/// Value + Reset under a slider (desktop `.a11y-foot`).
private struct SliderFoot: View {
    var note: String? = nil
    let canReset: Bool
    let resetLabel: String
    let onReset: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            if let note { ClText(note, Cl.Roles.caption, tone: .secondary) }
            Spacer(minLength: 0)
            if canReset { ClButton("Reset", variant: .ghost, size: .sm, icon: .refresh, accessibilityLabel: resetLabel, action: onReset) }
        }
        .frame(minHeight: canReset || note != nil ? 44 : 0)
    }
}

/// Step labels under a slider; steps the screen can't hold are dimmed (desktop StepTicks). Decorative: VoiceOver reads the
/// slider's value. Held to the third Dynamic Type step past the default so eight labels still fit the track.
private struct Ticks: View {
    let labels: [String]
    let active: Int
    var disabledFrom: Int? = nil
    var body: some View {
        HStack(spacing: 0) {
            ForEach(labels.indices, id: \.self) { i in
                let off = disabledFrom.map { i > $0 } ?? false
                Text(labels[i])
                    .clFont(Cl.TypeRole(postScriptName: i == active ? "Nunito-ExtraBold" : "Nunito-SemiBold", size: 10.5, lineHeight: 13, tracking: 0))
                    .foregroundStyle(i == active ? Cl.Colors.lumeText : off ? Cl.Colors.muted.opacity(0.55) : Cl.Colors.muted)
                    .lineLimit(1).minimumScaleFactor(0.7)
                if i < labels.count - 1 { Spacer(minLength: 2) }
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        .padding(.horizontal, 2)
        .accessibilityHidden(true)
    }
}

// ── Size ─────────────────────────────────────────────────────────────────────────────────────────

private struct A11ySizeCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    private let uiSteps = a11yUiScaleSteps().map { Int($0) }
    private let textSteps = a11yMessageTextSteps().map { Int($0) }
    var body: some View {
        let stored = a11y.uiScaleStored
        let max = a11y.uiScaleMax
        let px = Int(a11y.prefs.msgTextPx)
        SdCard(title: "Size") {
            SdRow(title: "Interface size", value: "\(a11y.uiScaleEffective)%", icon: .expand, first: true, stacked: true) {
                VStack(spacing: 4) {
                    ClSlider(value: Double(A11yMath.indexOf(uiSteps, stored, default: 100)), onChange: { a11y.setUiScale(A11yMath.stepAt(uiSteps, $0)) },
                             min: 0, max: Double(uiSteps.count - 1), step: 1, resetValue: Double(A11yMath.indexOf(uiSteps, 100, default: 100)),
                             label: "Interface size", valueText: { A11yMath.uiScaleValueText(A11yMath.stepAt(uiSteps, $0), max: max) })
                    Ticks(labels: uiSteps.map(String.init), active: A11yMath.indexOf(uiSteps, stored, default: 100), disabledFrom: uiSteps.firstIndex(of: max))
                    SliderFoot(note: stored > max ? "This screen fits up to \(max)%." : nil, canReset: stored != 100, resetLabel: "Reset interface size") { a11y.setUiScale(100) }
                }
            }
            SdRow(title: "Message text size", value: "\(px)px", icon: .fileText, stacked: true) {
                VStack(spacing: 4) {
                    ClSlider(value: Double(A11yMath.indexOf(textSteps, px, default: 15)), onChange: { a11y.set(Key.text, String(A11yMath.stepAt(textSteps, $0))) },
                             min: 0, max: Double(textSteps.count - 1), step: 1, resetValue: Double(A11yMath.indexOf(textSteps, 15, default: 15)),
                             label: "Message text size", valueText: { A11yMath.textSizeValueText(A11yMath.stepAt(textSteps, $0)) })
                    Ticks(labels: textSteps.map(String.init), active: A11yMath.indexOf(textSteps, px, default: 15))
                    SliderFoot(canReset: px != 15, resetLabel: "Reset message text size") { a11y.set(Key.text, nil) }
                }
            }
            A11ySample(withQuote: true)
        }
    }
}

// ── Messages ─────────────────────────────────────────────────────────────────────────────────────

private struct A11yMessagesCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    var body: some View {
        let p = a11y.prefs
        let gap = Int(p.groupGapEffective)
        SdCard(title: "Messages") {
            SdRow(title: "Message spacing", icon: .grid, first: true, stacked: true) {
                A11yChoice(label: "Message spacing", options: [("cozy", "Cozy"), ("compact", "Compact")], value: p.density) { a11y.set(Key.density, $0) }
            }
            SdRow(title: "Space between message groups", value: "\(gap)px", icon: .sliders, stacked: true) {
                VStack(spacing: 4) {
                    ClSlider(value: Double(gap), onChange: { a11y.set(Key.gap, String(Int($0))) }, min: 0, max: 24, step: 1,
                             resetValue: p.density == "compact" ? 4 : 12, label: "Space between message groups",
                             valueText: { A11yMath.gapValueText(Int($0), isDefault: p.groupGap == nil) })
                    SliderFoot(canReset: p.groupGap != nil, resetLabel: "Reset space between message groups") { a11y.set(Key.gap, nil) }
                }
            }
            SdRow(title: "Line spacing", icon: .document, stacked: true) {
                A11yChoice(label: "Line spacing", options: [("normal", "Normal"), ("relaxed", "Relaxed")], value: p.leading) { a11y.set(Key.leading, $0) }
            }
            SdRow(title: "Letter spacing", icon: .hash, stacked: true) {
                A11yChoice(label: "Letter spacing", options: [("normal", "Normal"), ("wide", "Wide")], value: p.tracking) { a11y.set(Key.tracking, $0) }
            }
            A11ySample(withQuote: false)
        }
    }
}

/// The sample conversation (desktop `.a11y-preview` / `.a11y-chat-sample`): drawn with the same metrics the chat uses (message
/// role, Compact, the group gap, underlined links, the clock), so it changes exactly as a real thread does.
private struct A11ySample: View {
    let withQuote: Bool
    @ObservedObject private var a11y = A11yStore.shared
    @Environment(\.dynamicTypeSize) private var dts
    @Environment(\.legibilityWeight) private var weight
    private static let at: Date = { var c = DateComponents(); c.year = 2026; c.month = 11; c.day = 20; c.hour = 9; c.minute = 41; return Calendar.current.date(from: c) ?? Date() }()
    var body: some View {
        let compact = a11y.compact
        let role = a11y.messageRole(Cl.TypeRole(postScriptName: "Nunito-Regular", size: 15, lineHeight: 20.5, tracking: 0), dts: dts, bold: weight == .bold)
        VStack(alignment: .leading, spacing: 0) {
            head("Mara", time: A11yClock.time(Self.at), tint: Cl.Colors.lume, first: true) {
                if withQuote {
                    ClText("Replying to Theo: are we still on for tonight?", a11y.messageRole(Cl.TypeRole(postScriptName: "Nunito-Regular", size: 12, lineHeight: 16, tracking: 0), dts: dts, bold: false, sizeOnly: true), tone: .secondary)
                        .padding(.bottom, 2)
                }
                Self.bodyText({
                    var a = AttributedString("Are we still on for tonight? I put the plan in ")
                    var link = AttributedString("this doc")
                    link.foregroundColor = Cl.Colors.lumeText
                    if a11y.underlineLinks { link.underlineStyle = .single }
                    a += link; a += AttributedString(".")
                    return a
                }(), role)
            }
            HStack(alignment: .top, spacing: compact ? 8 : 12) {
                Color.clear.frame(width: compact ? 24 : 36, height: 1)
                Self.bodyText(AttributedString("Yes! Bring the notes, and a charger if you have a spare."), role)
            }
            .padding(.top, compact ? 1 : 2)
            head("Theo", time: A11yClock.time(Self.at.addingTimeInterval(180)), tint: Cl.Colors.glow, first: false) {
                Self.bodyText(AttributedString("On my way."), role)
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .padding(.top, 12)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Sample conversation")
    }

    private static func bodyText(_ a: AttributedString, _ role: Cl.TypeRole) -> some View {
        let ui = UIFont(name: role.postScriptName, size: role.size) ?? .systemFont(ofSize: role.size)
        let extra = max(0, role.lineHeight - ui.lineHeight)
        return Text(a).font(.custom(role.postScriptName, size: role.size, relativeTo: .body)).tracking(role.tracking).lineSpacing(extra)
            .foregroundStyle(Cl.Colors.text.opacity(0.9)).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func head<C: View>(_ who: String, time: String, tint: Color, first: Bool, @ViewBuilder content: () -> C) -> some View {
        let compact = a11y.compact
        let side: CGFloat = compact ? 24 : 36
        HStack(alignment: .top, spacing: compact ? 8 : 12) {
            Text(String(who.prefix(1))).font(.custom("Nunito-ExtraBold", fixedSize: side * 0.4)).foregroundStyle(Cl.Colors.onLume)
                .frame(width: side, height: side).background(tint, in: Circle())
            VStack(alignment: .leading, spacing: 2) {
                // The name and time wrap instead of eliding the name at a large text size (Android's header failure).
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { nameText(who); timeText(time) }
                    VStack(alignment: .leading, spacing: 0) { nameText(who); timeText(time) }
                }
                content()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.top, first ? 0 : a11y.groupGap)
    }
    private func nameText(_ s: String) -> some View { ClText(s, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 14, lineHeight: 17.5, tracking: 0), lines: 1).fixedSize() }
    private func timeText(_ t: String) -> some View { ClText("Today at \(t)", Cl.TypeRole(postScriptName: "Nunito-Regular", size: 11, lineHeight: 15, tracking: 0), tone: .tertiary, lines: 1).fixedSize() }
}

// ── Text ─────────────────────────────────────────────────────────────────────────────────────────

private struct A11yTextCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    private static let nineFortyOne: Date = { var c = DateComponents(); c.year = 2026; c.month = 11; c.day = 20; c.hour = 9; c.minute = 41; return Calendar.current.date(from: c) ?? Date() }()
    var body: some View {
        let p = a11y.prefs
        SdCard(title: "Text") {
            SdRow(title: "Font", icon: .fileText, first: true, stacked: true) {
                // Each option drawn in its own face (desktop A11yChoice per-option style).
                VStack(spacing: 6) {
                    ForEach([("default", "Default (Nunito)", "Nunito-Bold"), ("atkinson", "Atkinson Hyperlegible", "AtkinsonHyperlegible-Bold"),
                             ("lexend", "Lexend", "Lexend-Bold"), ("opendyslexic", "OpenDyslexic", "OpenDyslexic-Bold")], id: \.0) { o in
                        FontOption(label: o.1, face: o.2, scale: o.0 == "opendyslexic" ? 0.88 : 1, selected: p.font == o.0) { a11y.set(Key.font, o.0) }
                    }
                }
            }
            SdRow(title: "Time format", value: "Now: \(A11yClock.time(Self.nineFortyOne))", icon: .clock, stacked: true) {
                A11yChoice(label: "Time format", options: [("auto", "Automatic"), ("12h", "12-hour"), ("24h", "24-hour")], value: p.timeFormat) { a11y.set(Key.time, $0) }
            }
        }
    }
}

private struct FontOption: View {
    let label: String
    let face: String
    let scale: CGFloat
    let selected: Bool
    let onPick: () -> Void
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        Button(action: onPick) {
            HStack(spacing: 12) {
                Circle().strokeBorder(selected ? Cl.Colors.lume : Cl.Colors.faint, lineWidth: 2).frame(width: 20, height: 20)
                    .overlay { if selected { Circle().fill(Cl.Colors.lume).frame(width: 10, height: 10) } }
                // The sample is NOT swapped by the Font setting: it is a face's own name, never the app's Nunito / Fredoka role.
                Text(label).font(.custom(face, size: 15 * scale, relativeTo: .body)).foregroundStyle(selected ? Cl.Colors.text : Cl.Colors.muted)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(selected ? Cl.Colors.lume.opacity(0.12) : .clear, in: shape)
            .overlay(shape.strokeBorder(selected ? Cl.Colors.lume.opacity(0.5) : Cl.Colors.border, lineWidth: 1))
            .contentShape(shape)
            .clFocusRing(12)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Font: \(label)")
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }
}

// ── Focus and links ──────────────────────────────────────────────────────────────────────────────

private struct A11yFocusLinksCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    var body: some View {
        let p = a11y.prefs
        SdCard(title: "Focus and links") {
            SdRow(title: "Always show focus outline", info: "A strong ring around whatever has focus when you move with a keyboard or Switch Control.", icon: .scan, first: true) {
                ClToggle(isOn: Binding(get: { p.focusAlways }, set: { a11y.set(Key.focus, $0 ? "on" : "off") }))
            }
            SdRow(title: "Underline links", value: a11y.osDifferentiate && !p.underlineLinks ? "On while Differentiate Without Colour is on" : nil, icon: .link) {
                ClToggle(isOn: Binding(get: { p.underlineLinks }, set: { a11y.set(Key.links, $0 ? "on" : "off") }))
            }
        }
    }
}

// ── Notifications that stay ──────────────────────────────────────────────────────────────────────

private struct A11yPopUpCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    var body: some View {
        SdCard(title: "Notifications that stay") {
            SdRow(title: "Pop-up duration", info: "The small pop-ups inside the app. Normal is about 5 seconds, Long is twice that, and Until I close them stays until you swipe it away or close it.",
                  icon: .bell, first: true, stacked: true) {
                VStack(alignment: .trailing, spacing: 8) {
                    A11yChoice(label: "Pop-up duration", options: [("normal", "Normal"), ("long", "Long"), ("sticky", "Until I close them")], value: a11y.prefs.toast) { a11y.set(Key.toast, $0) }
                    ClButton("Show a sample", variant: .ghost, size: .sm) {
                        InAppBanner.shared.show(key: "a11y-sample", title: "Sample pop-up", body: "This is how long a pop-up stays with your setting.", openId: nil)
                    }
                }
            }
        }
    }
}

// ── Motion & effects ─────────────────────────────────────────────────────────────────────────────

private struct A11yMotionCard: View {
    @ObservedObject private var a11y = A11yStore.shared
    var body: some View {
        let p = a11y.prefs
        let shown = p.animatedImages ?? (a11y.legacyAutoplayGifs ? "always" : "hover")
        SdCard(title: "Motion & effects", footer: "Calls, screen sharing and video are never affected.") {
            // On a phone the iOS setting always wins (owner decision O1); the line says which applies right now.
            SdRow(title: "Reduce motion", value: a11y.osReduced ? "Reduced by your phone’s Reduce Motion setting." : a11y.reduced ? "Motion is reduced right now." : "Full motion right now.",
                  icon: .sliders, first: true, stacked: true) {
                ClRadioGroup(value: Binding(get: { p.reduceMotion }, set: { a11y.setMotion("reduce", $0) }), options: [
                    ClOption(value: "system", label: "Follow my phone"), ClOption(value: "on", label: "Always reduce"), ClOption(value: "off", label: "Allow full motion"),
                ])
            }
            SdRow(title: "Animated images",
                  info: "GIFs, animated emoji, and animated profile pictures, server icons and banners. A paused GIF shows its first frame and a play button. Some GIFs from other people flash; “Only when tapped” or “Never” keeps them still until you play one.",
                  icon: .image, tone: shown == "never" ? .dim : .lume, stacked: true) {
                ClRadioGroup(value: Binding(get: { shown }, set: { a11y.setMotion("images", $0) }), options: [
                    ClOption(value: "always", label: "Play automatically"), ClOption(value: "hover", label: "Only when tapped"), ClOption(value: "never", label: "Never"),
                ])
            }
            SdRow(title: "Celebrations and effects",
                  info: "Confetti, the Pro welcome card, gift unwrapping, high-fives, first-friend and level-up moments. When off, each one still happens, as a still picture with no movement.",
                  icon: .star, tone: p.effects ? .lume : .dim) {
                ClToggle(isOn: Binding(get: { p.effects }, set: { a11y.setMotion("effects", String($0)) }))
            }
            SdRow(title: "Home ambience", icon: .eye, enabled: p.effects) {
                ClToggle(isOn: Binding(get: { a11y.ambience }, set: { a11y.setAmbience($0) }), enabled: p.effects)
            }
            SdRow(title: "Marine snow", value: "1 Dec – 6 Jan", icon: .calendar, enabled: p.effects) {
                ClToggle(isOn: Binding(get: { a11y.snow }, set: { a11y.setSnow($0) }), enabled: p.effects)
            }
        }
    }
}

extension ClIcon {
    /// Lucide-style "accessibility" glyph (a person, arms out) for the Settings row — Android `A11yIcon`.
    static let a11y = ClIcon(paths: [
        .init(d: "M13.8 4.5C13.8 5.494 12.994 6.3 12 6.3C11.006 6.3 10.2 5.494 10.2 4.5C10.2 3.506 11.006 2.7 12 2.7C12.994 2.7 13.8 3.506 13.8 4.5Z", fill: false, stroke: true),
        .init(d: "M5 9L12 10L19 9", fill: false, stroke: true),
        .init(d: "M12 10L12 14.5L8.5 21", fill: false, stroke: true),
        .init(d: "M12 14.5L15.5 21", fill: false, stroke: true),
    ])
}
