import SwiftUI

/// The desktop call look, shared by the channel list, the in-call page and the minimised bar.
/// Mirrors Android `calls/CallVisuals.kt` (desktop SpeakingRing, ParticipantStatusIcons, ControlBar
/// `.cl-console`, HuddleCallCard timer). Colours come from the design tokens.
enum CallLook {
    /// Desktop `border-white/[0.11]` / `[0.15]` hairlines and the `bg-white/[0.04]` wash.
    static let hairline = Color.white.opacity(0.11)
    static let hairlineLive = Color.white.opacity(0.15)
    static let wash = Color.white.opacity(0.04)
    /// Text on cards: desktop `text-white/80`–`/85`.
    static let cardText = Color.white.opacity(0.85)
    /// Server-moderation red (`red-500`) vs self mute / deafen red (`red-400` ≈ flash).
    static let serverRed = ClDark.Colors.danger
    static let selfRed = ClDark.Colors.flash
    static let timer = Cl.TypeRole(postScriptName: "JetBrainsMono-SemiBold", size: 12, lineHeight: 16, tracking: 0)
    static let joinPill = Cl.TypeRole(postScriptName: "Nunito-ExtraBold", size: 11, lineHeight: 13, tracking: 0.8)
}

/// Desktop formatDuration: M:SS, or H:MM:SS past an hour.
func callDuration(sinceMs: Int64, now: Date = Date()) -> String {
    let s = max(0, Int(now.timeIntervalSince1970) - Int(sinceMs / 1000))
    return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
}

/// A live call timer that ticks once a second.
struct CallTimerText: View {
    let sinceMs: Int64
    var prefix = ""
    var color: Color = ClDark.Colors.faint
    var role: Cl.TypeRole = CallLook.timer
    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { ctx in
            ClText(prefix + callDuration(sinceMs: sinceMs, now: ctx.date), role, color: color, lines: 1)
        }
    }
}

/// An avatar inside desktop's SpeakingRing: a 2 pt green ring + soft glow while they talk, a faint
/// white hairline when idle; `dimmed` (muted / deafened) drops it to 50 %.
struct SpeakingAvatar: View {
    let userId: String
    let name: String
    let size: CGFloat
    let speaking: Bool
    var dimmed = false
    var glow: CGFloat = 6
    @ObservedObject private var personal = CallPersonalization.shared
    var body: some View {
        let ringColor = personal.ring(userId)
        ClAvatar(id: userId, name: name, size: size)
            .opacity(dimmed ? 0.5 : 1)
            .overlay(Circle().strokeBorder(Color.white.opacity(speaking ? 0 : 0.10), lineWidth: 1).padding(-0.5))
            // calls-ux-2 (owner L1): a thin ring only — no glow.
            .overlay(Circle().stroke(ringColor, lineWidth: 2).padding(-1).opacity(speaking ? 0.85 : 0))
            .task(id: userId) { await personal.request([userId]) }
            .animation(.cl(Cl.Easings.standard, Cl.Timings.viewEnter), value: speaking)
    }
}

/// Desktop ParticipantStatusIcons, same order and colours.
struct MemberStatusGlyphs: View {
    let m: VoiceMemberFfi
    var size: CGFloat = 14
    var body: some View {
        HStack(spacing: 5) {
            if m.serverMuted { ClIconView(icon: .micOff, size: size, color: CallLook.serverRed) }
            if m.serverDeafened { ClIconView(icon: .headphonesOff, size: size, color: CallLook.serverRed) }
            if m.deafened && !m.serverDeafened { ClIconView(icon: .headphonesOff, size: size, color: CallLook.selfRed) }
            if m.muted && !m.serverMuted && !m.deafened { ClIconView(icon: .micOff, size: size, color: CallLook.selfRed) }
            if m.screenShare { ClIconView(icon: .screenShare, size: size, color: ClDark.Colors.muted) }
            if m.camera { ClIconView(icon: .video, size: size, color: ClDark.Colors.muted) }
        }
    }
}

/// Desktop `.cl-ctrlbtn` tones.
enum ConsoleTone { case neutral, off, live, danger }

/// One control of the call console (desktop ControlBar): a hairline circle (neutral), a red wash
/// (off), solid lume (live), solid red (Leave). `label` widens it into a pill.
struct ConsoleButton: View {
    let icon: ClIcon
    let label: String
    let tone: ConsoleTone
    var size: CGFloat = 52
    var title: String? = nil
    /// False = shown dimmed and inert (e.g. Mute while listen-only).
    var enabled = true
    /// calls-ux-2 L5: long-press (e.g. the audio button opens the output picker) and a small badge (the current route).
    var onLongPress: (() -> Void)? = nil
    var badge: ClIcon? = nil
    let action: () -> Void
    var body: some View {
        if let onLongPress {
            face.contentShape(Capsule())
                .onTapGesture { if enabled { action() } }
                .onLongPressGesture(minimumDuration: 0.35) { if enabled { UIImpactFeedbackGenerator(style: .medium).impactOccurred(); onLongPress() } }
                .opacity(enabled ? 1 : 0.4)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(label).accessibilityAddTraits(.isButton)
                .accessibilityAction { action() }
                .accessibilityAction(named: "Audio output") { onLongPress() }
        } else {
            Button(action: action) { face }
                .buttonStyle(.plain)
                .disabled(!enabled)
                .opacity(enabled ? 1 : 0.4)
                .accessibilityLabel(label)
        }
    }
    private var face: some View {
        let (bg, fg): (Color, Color) = {
            switch tone {
            case .neutral: return (.clear, Color.white.opacity(0.92))
            case .off: return (ClDark.Colors.flash.opacity(0.16), ClDark.Colors.flash)
            case .live: return (ClDark.Colors.lume, ClDark.Colors.onLume)
            case .danger: return (ClDark.Colors.flash, .white)
            }
        }()
        return HStack(spacing: 6) {
                ClIconView(icon: icon, size: size * 0.42, color: fg)
                if let title { ClText(title, Cl.Roles.label, color: fg, lines: 1) }
            }
            .padding(.horizontal, title == nil ? 0 : size * 0.36)
            .frame(minWidth: size, minHeight: size)
            .background(bg, in: Capsule())
            .overlay(Capsule().strokeBorder(Color.white.opacity(tone == .neutral ? 0.14 : tone == .off ? 0.06 : 0), lineWidth: 1))
            .overlay(alignment: .bottomTrailing) {
                if let badge { ClIconView(icon: badge, size: 9, color: ClDark.Colors.onLume).frame(width: 16, height: 16).background(ClDark.Colors.lume, in: Circle()).offset(x: 2, y: 2) }
            }
            .contentShape(Capsule())
    }
}

/// The hairline between console groups (audio | video | leave).
struct ConsoleSep: View {
    let controlSize: CGFloat
    var wide = false
    var vertical = false
    var body: some View {
        if vertical { RoundedRectangle(cornerRadius: 1).fill(Color.white.opacity(0.16)).frame(width: controlSize * 0.5, height: 1).padding(.vertical, wide ? 6 : 3) }
        else { RoundedRectangle(cornerRadius: 1).fill(Color.white.opacity(0.16)).frame(width: 1, height: controlSize * 0.5).padding(.horizontal, wide ? 6 : 3) }
    }
}
