import SwiftUI

/// Desktop's key-changed pill (`UnverifiedDeviceBanner`) and the one-time "make sure it's really
/// them" hint, as a strip UNDER the thread header (never over the composer). DM-only (owner
/// 2026-11-07): for a group or channel this renders nothing and asks the core nothing. The roster
/// is re-read when the thread opens and once a minute while it stays open.
struct TrustStrip: View {
    let conversation: ConversationFfi
    let name: String
    @State private var version = 0
    @State private var hintGone = false
    /// The one-time "make sure it's really them" hint, asked of the core off the main thread.
    @State private var hint: SafetyHintFfi?

    private var engine: ClEngine { Core.shared.engine }
    /// Re-read on every `version` bump (a warning raised or retired).
    @State private var warn: IdentityWarningFfi?
    private func warning(_ peer: String) -> IdentityWarningFfi? { warn }

    var body: some View {
        if conversation.kind == "dm", let peer = conversation.otherUserId {
            VStack(spacing: 0) {
                if let w = warning(peer) {
                    let tint = w.severe ? Cl.Colors.flash : Cl.Colors.glow
                    Button { SafetyNav.shared.open(peer, name: name) } label: {
                        HStack(spacing: 10) {
                            ClIconView(icon: .warning, size: 18, color: tint)
                            VStack(alignment: .leading, spacing: 2) {
                                ClText(w.label, Cl.Roles.rowTitle, tone: w.severe ? .careful : .warm)
                                ClText(w.message, Cl.Roles.caption, tone: .secondary, lines: 3)
                            }
                            Spacer(minLength: 0)
                            ClText("Verify", Cl.Roles.label, tone: .accent)
                        }
                        .padding(.leading, 12).padding(.trailing, 12).padding(.vertical, 8).frame(minHeight: 48)
                        .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).stroke(tint.opacity(0.45), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(w.label). Open verification for \(name).")
                    .padding(.horizontal, 12).padding(.vertical, 8)
                } else if !hintGone, let h = hint {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 8) { ClIconView(icon: .shield, size: 16, color: Cl.Colors.lume); ClText(h.title, Cl.Roles.rowTitle) }
                        ClText(h.body, Cl.Roles.caption, tone: .secondary)
                        HStack(spacing: 8) {
                            ClButton(h.primary, size: .sm) { engine.markSafetyHintDone(); hintGone = true; SafetyNav.shared.open(peer, name: name) }
                            ClButton(h.secondary, variant: .ghost, size: .sm) { engine.markSafetyHintDone(); hintGone = true }
                        }
                    }
                    .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .task { try? await Task.sleep(nanoseconds: 4_000_000_000); engine.markSafetyHintDone() }
                }
            }
            .task(id: version) {
                let (id, n, other) = (conversation.id, name, conversation.otherUserId)
                let (w, h) = await engineIO { () -> (IdentityWarningFfi?, SafetyHintFfi?) in
                    let e = Core.shared.engine
                    let w = other.flatMap { devIdentityWarning(e, userId: $0, displayName: n) }
                    return (w, w == nil ? e.safetyHint(conversationId: id, displayName: n, inCallHere: false) : nil)
                }
                warn = w; hint = h
            }
            .task(id: conversation.id) {
                while !Task.isCancelled {
                    _ = await engine.identityWatch(conversationId: conversation.id)
                    version += 1
                    try? await Task.sleep(nanoseconds: 60_000_000_000)
                }
            }
            .onReceive(Core.shared.events) { e in if case let .ownDataChanged(slot) = e, slot == "identity_warning" { version += 1 } }
        }
    }
}

/// The header shield (desktop `TrustBadge`): the contact's trust level; tap opens verification.
struct TrustShield: View {
    let conversation: ConversationFfi
    let name: String
    @State private var version = 0

    var body: some View {
        if conversation.kind == "dm", let peer = conversation.otherUserId {
            let engine = Core.shared.engine
            let _ = version
            let trust = engine.contactTrust(userId: peer, displayName: name)
            let warning = devIdentityWarning(engine, userId: peer, displayName: name)
            let (icon, tint) = trustGlyph(trust.level, warning: warning != nil)
            ClIconButton(icon: icon, label: "\(warning?.label ?? trust.label). Verify \(name).", tone: tint) { SafetyNav.shared.open(peer, name: name) }
                .onReceive(Core.shared.events) { e in if case let .ownDataChanged(slot) = e, slot == "identity_warning" { version += 1 } }
        }
    }
}


// DEV ONLY (ios-round-3): `SIMCTL_CHILD_CL_DEV_FAKE_KEY_CHANGE=<userId>` shows the "Safety number changed" state for that contact
// (banner, header shield, Security alert page) without a hostile server, so the held-send UI can be checked on a simulator.
// Acknowledge / Dismiss clear it. The real path is the core's `identity_warning` (unit-tested in roster_send_tests.rs).
private var devFakeCleared = false
func devIdentityWarning(_ e: ClEngine, userId: String, displayName: String) -> IdentityWarningFfi? {
    #if DEBUG
    if !ApiEnv.isProd, !devFakeCleared, ProcessInfo.processInfo.environment["CL_DEV_FAKE_KEY_CHANGE"] == userId {
        return IdentityWarningFfi(verdict: "key_changed", label: "Safety number changed", message: "\(displayName)’s safety number changed. Messages to them are held until you check it.", severe: false, severeNote: "", deviceId: "dev-fake")
    }
    #endif
    return e.identityWarning(userId: userId, displayName: displayName)
}
func devResolveIdentityWarning(_ e: ClEngine, userId: String, action: String) {
    #if DEBUG
    if ProcessInfo.processInfo.environment["CL_DEV_FAKE_KEY_CHANGE"] == userId { devFakeCleared = true }
    #endif
    try? e.resolveIdentityWarning(userId: userId, action: action)
}
