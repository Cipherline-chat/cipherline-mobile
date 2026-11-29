import SwiftUI

// TIMED MUTE (desktop channelMute.ts + muteMenu.tsx; the rules, the record and the expiry live in the Rust core). This file only
// draws it: "Mute <noun>" -> the durations, "Unmute <noun>" + a disabled "Muted until 3:45 PM" when muted, and the dim + bell-off
// glyph on muted rows. A lapse is re-announced by the core as `serversChanged`, so what is on screen follows at once.
// Twin of Android `MuteUi.kt`.

/// Channels and categories of the open server that are muted (by themselves, their category chain or the server).
struct MutedSets: Equatable {
    var channels: Set<String> = []
    var categories: Set<String> = []
    init() {}
    init(_ v: MuteViewFfi) { channels = Set(v.mutedChannels); categories = Set(v.mutedCategories) }
}

private struct MutedSetsKey: EnvironmentKey { static let defaultValue = MutedSets() }
extension EnvironmentValues {
    var mutedSets: MutedSets { get { self[MutedSetsKey.self] } set { self[MutedSetsKey.self] = newValue } }
}

/// "Muted until 3:45 PM" (same day), "Muted until Sat 3:45 PM" (a later day), "Muted until you turn it back on" — desktop
/// `mutedHint`. The clock follows the Time format accessibility setting.
func muteHint(untilMs: Int64?, now: Date = Date()) -> String {
    let f = DateFormatter(); f.locale = .current; f.setLocalizedDateFormatFromTemplate("EEE")
    return muteHintText(untilMs: untilMs, now: now, clock: { A11yClock.time($0) }, day: { f.string(from: $0) })
}

/// The small bell-off glyph of a muted row (desktop `MutedGlyph`), labelled for VoiceOver.
struct MutedGlyph: View {
    var size: CGFloat = 13
    init(_ size: CGFloat = 13) { self.size = size }
    var body: some View {
        ClIconView(icon: .bellOff, size: size, color: Cl.Colors.faint).accessibilityLabel("muted")
    }
}

/// Context-menu items (desktop `buildMuteItems`). Not muted: a "Mute <noun>" submenu of the durations. Muted: "Unmute <noun>" and
/// a disabled "Muted until …" row. [noun] is desktop's: Channel, Category, Sub-category, Server.
@MainActor func muteMenuItems(id: String, noun: String, onChange: (() -> Void)? = nil) -> some View {
    MuteMenuItems(id: id, noun: noun, onChange: onChange)
}

/// smooth-ios: the menu items as their own view, so the core reads (`muteRec`, `muteDurations`) run when the MENU's content is resolved, not
/// in every body of every chat / channel row that carries the context menu (sampled: `muteRec` on the main thread for each visible row,
/// each time Home re-rendered its list, e.g. in the frames after a swipe-back marks a chat read).
struct MuteMenuItems: View {
    let id: String
    let noun: String
    var onChange: (() -> Void)? = nil
    var body: some View {
        if let rec = Core.shared.engine.muteRec(id: id) {
            Button { try? Core.shared.engine.unmute(id: id); onChange?() } label: { Label("Unmute \(noun)", systemImage: "bell") }
            Button {} label: { Label(muteHint(untilMs: rec.untilMs), systemImage: "bell.slash") }.disabled(true)
        } else {
            Menu {
                ForEach(Core.shared.engine.muteDurations(), id: \.id) { d in
                    Button(d.label) { _ = try? Core.shared.engine.muteSet(id: id, duration: d.id); onChange?() }
                }
            } label: { Label("Mute \(noun)", systemImage: "bell.slash") }
        }
    }
}

/// The same choices as rows of a page / sheet: a "Mute <noun>" row opening a menu of durations, or "Unmute <noun>" + the hint.
/// [row] draws one row in the host's own style (icon, title, enabled).
struct MuteRowsView<Row: View>: View {
    let id: String
    let noun: String
    @ViewBuilder let row: (ClIcon, String, Bool) -> Row
    @State private var tick = 0
    var body: some View {
        let _ = tick
        Group {
            if let rec = Core.shared.engine.muteRec(id: id) {
                Button { try? Core.shared.engine.unmute(id: id); tick += 1 } label: { row(.bell, "Unmute \(noun)", true) }.buttonStyle(.plain)
                row(.bellOff, muteHint(untilMs: rec.untilMs), false).accessibilityAddTraits(.isStaticText)
            } else {
                Menu {
                    ForEach(Core.shared.engine.muteDurations(), id: \.id) { d in
                        Button(d.label) { _ = try? Core.shared.engine.muteSet(id: id, duration: d.id); tick += 1 }
                    }
                } label: { row(.bellOff, "Mute \(noun)", true) }
            }
        }
        .onReceive(Core.shared.events) { e in if case .serversChanged = e { tick += 1 } }
    }
}
