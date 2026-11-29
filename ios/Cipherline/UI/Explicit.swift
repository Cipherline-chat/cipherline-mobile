import SwiftUI

/// Explicit images, the viewer's side (desktop components/explicit/, owner decision D3a). PRIVACY: nothing here classifies, decodes or
/// loads the model. A row reads the SENDER's label from its content (`explicitView` in the core, a pure function) and applies this viewer's
/// setting and the server's rule. Labelling and the refusal of explicit shared pictures happen inside the core's send / upload paths.
/// `ExplicitWiringTests` fails if a file outside the allow-list mentions the sender-side call.
final class ExplicitStore: ObservableObject {
    static let shared = ExplicitStore()
    let copy = explicitCopy()
    @Published private(set) var settings: ExplicitSettingsFfi = explicitDefaultSettings()
    /// Pictures this viewer tapped Show on, this session only (desktop verdictCache `reveal`).
    @Published private(set) var revealed: Set<String> = []

    /// The stored setting is read when the store is first used (the D3a baseline until the person changes something); never from a
    /// view update, so no SwiftUI "publishing changes from within view updates".
    private init() { settings = Core.shared.engine.explicitSettings() }

    /// Re-read after a sign-in / account switch (the setting is per account database).
    func reload() { settings = Core.shared.engine.explicitSettings() }

    func update(_ next: ExplicitSettingsFfi) {
        settings = next
        try? Core.shared.engine.setExplicitSettings(settings: next)
    }

    func reveal(_ key: String) { if !revealed.contains(key) { revealed.insert(key) } }

    /// How to draw a message's picture / sticker / GIF. An unlabelled row never crosses into the core: the label is a top-level
    /// `"explicit"` key.
    func view(contentJson: String, serverId: String?, channelId: String?) -> ExplicitViewFfi {
        guard contentJson.contains("\"explicit\"") else { return .show }
        let server = serverId.flatMap { Core.shared.engine.explicitServerAction(serverId: $0, channelId: channelId) }
        return explicitView(contentJson: contentJson, settings: settings, inServer: serverId != nil, serverAction: server)
    }

    /// The server's rule for this channel is Block: the sender's device refuses an explicit picture at send (desktop `sendIsBlocked`).
    func sendBlocks(serverId: String?, channelId: String?) -> Bool {
        guard let serverId else { return false }
        return Core.shared.engine.explicitServerAction(serverId: serverId, channelId: channelId) == .block
    }

    /// The members' "rules in this channel" line, or nil.
    func ruleLine(serverId: String?, channelId: String?) -> String? {
        guard let serverId else { return nil }
        return Core.shared.engine.explicitRuleLine(serverId: serverId, channelId: channelId)
    }
}

/// Desktop `ExplicitGuard`: wraps chat media. Show = the content as is. Blur = blurred and inert under a calm "Possibly explicit · Show"
/// pill; a tap reveals it for this session. Block = an opaque "Explicit image hidden" cover with no Show; the content underneath keeps
/// the box's size and is never visible. Neutral tone, never red.
struct ExplicitGuard<Content: View>: View {
    @ObservedObject private var store = ExplicitStore.shared
    let contentJson: String
    let serverId: String?
    let channelId: String?
    let key: String
    let noun: String
    /// The message's long-press menu still opens on a covered picture.
    var onLongPress: (() -> Void)? = nil
    @ViewBuilder var content: () -> Content

    var body: some View {
        let v = store.view(contentJson: contentJson, serverId: serverId, channelId: channelId)
        if v == .show || (v == .blur && store.revealed.contains(key)) {
            content()
        } else if v == .block {
            content()
                .opacity(0)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .overlay {
                    HStack(spacing: 6) {
                        ClIconView(icon: .hide, size: 14, color: Cl.Colors.muted)
                        ClText(store.copy.blockedLabel, Cl.Roles.caption, tone: .secondary)
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 12))
                    .contentShape(Rectangle())
                    .onTapGesture {}
                    .onLongPressGesture { onLongPress?() }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(store.copy.blockedLabel)
                    .accessibilityAddTraits(.isImage)
                }
                .clipped()
        } else {
            content()
                .blur(radius: 26, opaque: true)
                .scaleEffect(1.08)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .overlay {
                    Button { store.reveal(key) } label: {
                        HStack(spacing: 6) {
                            ClIconView(icon: .eye, size: 14, color: Cl.Colors.text)
                            ClText(store.copy.showLabel, Cl.Roles.caption, tone: .body)
                            ClText("·", Cl.Roles.caption, tone: .tertiary)
                            ClText(store.copy.show, Cl.Roles.caption, tone: .body)
                        }
                        .padding(.horizontal, 12).padding(.vertical, 7)
                        .background(Cl.Colors.raise, in: Capsule())
                        .overlay(Capsule().stroke(Cl.Colors.border, lineWidth: 1))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(Color.black.opacity(0.18))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .simultaneousGesture(LongPressGesture().onEnded { _ in onLongPress?() })
                    .accessibilityLabel("\(store.copy.showLabel) \(noun). \(store.copy.show)")
                }
                .clipped()
        }
    }
}

/// Settings > Privacy & Safety > "Explicit images" (desktop `ExplicitBlurSettings.tsx`, same rows, same words).
struct ExplicitImagesCard: View {
    @ObservedObject private var store = ExplicitStore.shared
    var body: some View {
        let c = store.copy, s = store.settings
        let on = s.mode != .off
        SdCard(title: c.settingsTitle, info: c.settingsIntro) {
            SdRow(title: c.whereTitle, info: c.whereDetail, icon: .hide, tone: on ? .lume : .dim, first: true, stacked: true) {
                ClSelect(value: s.mode, onChange: { m in var n = s; n.mode = m; store.update(n) },
                         options: [.init(value: .off, label: c.modeOff), .init(value: .servers, label: c.modeServers), .init(value: .everywhere, label: c.modeEverywhere)],
                         label: "Where to check for explicit images", fill: true)
            }
            SdRow(title: c.actionTitle, info: c.actionDetail, icon: .lock, tone: on ? .lume : .dim, enabled: on, stacked: true) {
                ClSelect(value: s.action, onChange: { a in var n = s; n.action = a; store.update(n) },
                         options: [.init(value: .blur, label: c.actionBlur), .init(value: .block, label: c.actionBlock)],
                         label: "What to do with explicit images", fill: true)
                    .disabled(!on)
            }
            SdRow(title: c.levelTitle, info: c.levelDetail, icon: .sliders, tone: on ? .lume : .dim, enabled: on, stacked: true) {
                ClSelect(value: s.level, onChange: { l in var n = s; n.level = l; store.update(n) },
                         options: [.init(value: .standard, label: c.levelStandard), .init(value: .strict, label: c.levelStrict)],
                         label: "Blur sensitivity", fill: true)
                    .disabled(!on)
            }
        }
        .onAppear { store.reload() }
    }
}
