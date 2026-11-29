import SwiftUI
import UIKit

// Signup attribution (desktop utils/signupAttribution.ts; Android ui/onboarding/Attribution.kt):
// a referral link (cipherline.chat/ref/<code>, cipherline://ref/<code>) or a server invite
// (/invite/<code>) is carried in the core's encrypted settings until it is used (14-day TTL).
// iOS: written blind — it has not been built or run.

final class Attribution: ObservableObject {
    static let shared = Attribution()
    /// Bumped whenever a pending code changes, so open screens re-read it.
    @Published private(set) var version = 0

    var pendingReferral: String? { Core.shared.engine.pendingAttribution(kindName: "ref") }
    var pendingInvite: String? { Core.shared.engine.pendingAttribution(kindName: "invite") }

    @discardableResult func setReferral(_ code: String) -> Bool { bump(Core.shared.engine.setPendingAttribution(kindName: "ref", code: code)) }
    @discardableResult func setInvite(_ code: String) -> Bool { bump(Core.shared.engine.setPendingAttribution(kindName: "invite", code: code)) }
    func clearReferral() { Core.shared.engine.clearPendingAttribution(kindName: "ref"); version += 1 }
    func clearInvite() { Core.shared.engine.clearPendingAttribution(kindName: "invite"); version += 1 }
    private func bump(_ ok: Bool) -> Bool { if ok { version += 1 }; return ok }

    /// A URL the app was opened with. Referral → carried to sign-up; invite → the invite sheet when
    /// signed in, else carried until the account is ready. True when the link was ours.
    @discardableResult func fromLink(_ url: String, signedIn: Bool, showInvite: (String) -> Void) -> Bool {
        guard let a = parseAttribution(text: url) else { return false }
        // Desktop only reads a referral on the sign-up screen: signed in, there is nothing to apply it to (and a stored code would be used by surprise at the next sign-up).
        if a.kind == "ref" { if !signedIn { setReferral(a.code) } } else if signedIn { showInvite(a.code) } else { setInvite(a.code) }
        return true
    }

    /// The first-launch offer may show once per install, and only when the pasteboard says it
    /// has text — `hasStrings` does not read the content and shows no paste banner.
    func clipboardOfferEligible() -> Bool {
        guard UIPasteboard.general.hasStrings || UIPasteboard.general.hasURLs else { return false }
        return Core.shared.engine.takeClipboardCheck()
    }
}

func splitTag(_ tag: String) -> (String, Int?) {
    guard let i = tag.lastIndex(of: "#"), i != tag.startIndex else { return (tag, nil) }
    return (String(tag[..<i]), Int(tag[tag.index(after: i)...]))
}

func formatTag(_ name: String, _ d: Int?) -> String { d.map { String(format: "%@#%04d", name, $0) } ?? name }

/// "Came from a friend's link?" — the content is only read by the system PasteButton, which the
/// person taps (no paste prompt, nothing read silently).
struct ClipboardOfferCard: View {
    let onPasted: (String) -> Void
    let onDismiss: () -> Void
    let note: String?
    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ClIconView(icon: .link, size: 16, color: Cl.Colors.lume).padding(.top, 2)
            VStack(alignment: .leading, spacing: 4) {
                ClText("Came from a friend’s link?", Cl.Roles.bodyStrong)
                ClText("If you copied a Cipherline invite or referral link to get here, paste it and we’ll use it for you. We only look at your clipboard when you tap Paste.", Cl.Roles.caption, tone: .secondary)
                if let note { ClText(note, Cl.Roles.fieldNote, tone: .careful) }
                HStack(spacing: 8) {
                    PasteButton(payloadType: String.self) { strings in if let s = strings.first { onPasted(s) } }
                        .buttonBorderShape(.capsule).tint(Cl.Colors.lume).labelStyle(.titleAndIcon)
                    ClButton("No thanks", variant: .ghost, size: .sm, action: onDismiss)
                }.padding(.top, 6)
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .background(RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.lume.opacity(0.07)))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.lume.opacity(0.28), lineWidth: 1))
    }
}

/// Desktop ReferralAppliedCard: an initial (not a picture), and the plain consent line.
struct ReferralAppliedCard: View {
    let referrerTag: String
    var onRemove: (() -> Void)?
    var bonusDays = 7
    var body: some View {
        HStack(spacing: 12) {
            ZStack(alignment: .bottomTrailing) {
                RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.lume.opacity(0.16)).frame(width: 38, height: 38)
                    .overlay(ClText(String(splitTag(referrerTag).0.prefix(1)).uppercased(), Cl.Roles.title, tone: .accent))
                Circle().fill(Cl.Colors.lume).frame(width: 18, height: 18).overlay(ClIconView(icon: .check, size: 11, color: Cl.Colors.onLume, strokeWidth: 3.4))
                    .overlay(Circle().stroke(Cl.Colors.abyss, lineWidth: 2)).offset(x: 5, y: 5)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 0) { ClText("Invited by ", Cl.Roles.bodyStrong); ClText(referrerTag, Cl.Roles.bodyStrong, tone: .accent, lines: 1) }
                ClText("Referral applied: +\(bonusDays) free days for you both. They’ll see that you joined with their link.", Cl.Roles.caption, tone: .secondary)
            }
            Spacer(minLength: 0)
            if let onRemove { ClButton("Remove", variant: .link, size: .sm, action: onRemove) }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .background(RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.lume.opacity(0.08)))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.lume.opacity(0.32), lineWidth: 1))
        .accessibilityElement(children: .combine)
    }
}

struct InfoBanner: View {
    let text: String
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            ClIconView(icon: .info, size: 15, color: Cl.Colors.lume).padding(.top, 2)
            ClText(text, Cl.Roles.bodySm, tone: .secondary)
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.lume.opacity(0.07)))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.lume.opacity(0.22), lineWidth: 1))
    }
}

/// The kit's confetti burst: 22 particles, 850 ms; nothing under Reduce Motion.
struct ConfettiBurst: View {
    let trigger: Int
    var originY: CGFloat = 0.6
    @ClCelebrationReduced private var reduce
    @State private var start: Date?
    private let parts: [(Double, Double, Double)] = (0..<22).map { i in (Double.pi * 2 * Double(i) / 22 + Double.random(in: 0...0.4), Double.random(in: 60...155), Double.random(in: -300...300)) }
    var body: some View {
        TimelineView(.animation(paused: start == nil)) { tl in
            Canvas { ctx, size in
                guard let start else { return }
                let p = min(1, tl.date.timeIntervalSince(start) / 0.85)
                guard p < 1 else { return }
                let ease = 1 - pow(1 - p, 3)
                let colors = [Cl.Colors.lume, Cl.Colors.flash, Cl.Colors.glow, Cl.Colors.ok]
                for (i, (ang, dist, _)) in parts.enumerated() {
                    let x = size.width / 2 + cos(ang) * dist * ease
                    let y = size.height * originY + (sin(ang) * dist - 30) * ease + 60 * p * p
                    ctx.fill(Path(CGRect(x: x - 3, y: y - 4, width: 6, height: 8)), with: .color(colors[i % 4].opacity(1 - p * p)))
                }
            }
        }
        .allowsHitTesting(false)
        .onChange(of: trigger) { t in if t > 0 && !reduce { start = Date() } }
    }
}
