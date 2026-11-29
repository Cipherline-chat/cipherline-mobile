import SwiftUI

/// Desktop SafetyNumberEmbed. The verdict is computed from this device's own fetch of the
/// SENDER's keys; a match is not a verification — only "I compared this elsewhere" is.
struct SafetyCard: View {
    let m: MessageFfi
    let senderName: String
    @State private var verdict: SafetyVerdictFfi?
    @State private var checking = false
    @State private var attested = false
    @State private var share = ""

    var body: some View {
        if let card = m.safety {
            VStack(alignment: .leading, spacing: 8) {
                ClText("Safety code", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                ClText(m.isMine ? "You shared your safety code" : "Compare safety codes", Cl.Roles.rowTitle)
                ClText(card.codeFormatted, Cl.Roles.monoStrong, tone: .accent)
                ClText(m.isMine
                       ? "Your identity fingerprint" + (card.deviceCount.flatMap { $0 > 0 ? " across \($0) device\($0 == 1 ? "" : "s")" : nil } ?? "") + ". They can check it against what their app shows for you, then share theirs back."
                       : "\(senderName) shared their safety code so you can compare. " + (verdict == nil ? "Check theirs, then share yours so they can check you too." : "Share yours so they can check you too."),
                       Cl.Roles.caption, tone: .secondary)
                if !m.isMine {
                    verdictView(card)
                    if share == "sent" {
                        line(.check, Cl.Colors.muted, "You shared yours, so \(senderName) can check it too.")
                    } else {
                        ClButton("Share mine back", variant: .ghost, size: .sm, loading: share == "sending", fullWidth: true, icon: .send) {
                            Task { share = "sending"; share = (try? await Core.shared.engine.shareSafetyCode(conversationId: m.conversationId)) != nil ? "sent" : "failed" }
                        }
                        if share == "failed" { ClText("Could not send. Check your connection and try again.", Cl.Roles.caption, tone: .careful) }
                    }
                }
            }
            .padding(14).frame(maxWidth: 360, alignment: .leading)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
        } else {
            ClText("This safety code couldn’t be shown.", Cl.Roles.body, tone: .tertiary)
        }
    }

    @ViewBuilder private func verdictView(_ card: SafetyCardFfi) -> some View {
        switch verdict {
        case nil:
            ClButton(checking ? "Checking" : "Check", size: .sm, loading: checking, fullWidth: true) {
                Task { checking = true; verdict = await Core.shared.engine.checkSafetyCode(senderUserId: m.authorUserId, claimedUserId: card.userId, code: card.code); checking = false }
            }
        case let .match(verified):
            line(.check, Cl.Colors.ok, "This code matches. The keys this device holds for \(senderName) are the keys they say are theirs.")
            if verified || attested {
                line(.shield, Cl.Colors.ok, attested ? "Marked verified. \(senderName)'s devices are now pinned." : "Already verified. You confirmed these keys with \(senderName) out of band, and they have not changed since.")
            } else {
                ClText("A matching code proves these two views agree — it cannot prove the code reached you untampered, because it travelled over Cipherline. Only confirm below if you also have it from \(senderName) somewhere else: in person, or a call you recognise their voice on.", Cl.Roles.caption, tone: .secondary)
                ClButton("I compared this elsewhere", variant: .ghost, size: .sm, fullWidth: true) {
                    Task { if (try? await Core.shared.engine.attestSafetyCode(userId: m.authorUserId ?? "", code: card.code)) != nil { attested = true } }
                }
            }
        case .mismatch:
            line(.warning, Cl.Colors.flash, "This code does not match. The keys this device holds for \(senderName) are not the keys this message commits to. That can mean they added or removed a device since sending — or that someone is intercepting your messages. Nothing has been marked verified. Reach them another way before sending anything sensitive.")
        case .senderMismatch:
            line(.warning, Cl.Colors.flash, "This code names a different account than the one that sent it. Nothing was compared. A genuine client never does this.")
        case let .malformed(reason), let .unavailable(reason):
            ClText(reason, Cl.Roles.caption, tone: .secondary)
        }
    }

    private func line(_ icon: ClIcon, _ tint: Color, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            ClIconView(icon: icon, size: 14, color: tint).padding(.top, 2)
            ClText(text, Cl.Roles.caption, tone: .secondary)
        }
    }
}
