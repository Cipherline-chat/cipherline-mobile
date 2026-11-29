import SwiftUI
import UIKit

/// Desktop "You're leaving Cipherline" (external-link-warning, LeavingCipherlineDialog.tsx): the one sheet every untrusted
/// CONTENT link goes through (message text, masked links, embeds, profiles, presence). The model comes from the core
/// (`leaveLinkCheck`: the desktop logic, checked against vectors from its own TypeScript): the full destination with the
/// registrable domain in bold, an international address shown raw when it could imitate another site, a masked link's mismatch
/// in words, and "Always trust links to <site>" (per account; Settings → Privacy → Trusted websites).
/// Visit opens ONLY the request this sheet shows (its validated `href`), on the person's own press of it.
enum LeavingCipherline {
    static func present(_ m: LeaveLinkFfi) {
        DispatchQueue.main.async {
            guard let root = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap({ $0.windows }).first(where: { $0.isKeyWindow })?.rootViewController else { return }
            var top = root; while let p = top.presentedViewController { top = p }
            var host: UIHostingController<LeavingCipherlineSheet>!
            host = UIHostingController(rootView: LeavingCipherlineSheet(m: m, onVisit: { trust in
                host.dismiss(animated: true) {
                    if trust, let d = m.trustDomain { _ = Core.shared.engine.trustLinkDomain(domain: d) }
                    sendToShell(m.href)
                }
            }, onCancel: { host.dismiss(animated: true) }))
            host.view.backgroundColor = UIColor(Cl.Colors.deep)
            if let sh = host.sheetPresentationController { sh.detents = [.medium(), .large()]; sh.prefersGrabberVisible = true; sh.preferredCornerRadius = 24 }
            top.present(host, animated: true)
        }
    }
}

/// Hand the validated `href` to the system: Safari for https, Mail for mailto.
func sendToShell(_ href: String) {
    guard let u = URL(string: href), let s = u.scheme?.lowercased(), s == "https" || s == "mailto" else { return }
    UIApplication.shared.open(u)
}

struct LeavingCipherlineSheet: View {
    let m: LeaveLinkFfi
    let onVisit: (Bool) -> Void
    let onCancel: () -> Void
    @State private var trust = false

    private var warn: Bool { m.mismatchSays != nil || m.spoof != nil }
    private var mail: Bool { m.kind == "mailto" }
    private let mono = Font.custom("JetBrainsMono-Regular", size: 12.5)

    private func callout(_ t: Text) -> some View {
        HStack(alignment: .top, spacing: 8) {
            ClIconView(icon: .warning, size: 14, color: Cl.Semantic.careful).padding(.top, 2)
            t.font(.custom("Nunito-Regular", size: 13)).foregroundColor(Cl.Colors.text).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .background(Cl.Semantic.careful.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
    }
    private func urlBox(_ t: Text, _ a11y: String) -> some View {
        t.font(mono).frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.vertical, 8)
            .background(Cl.Colors.sink, in: RoundedRectangle(cornerRadius: 9)).overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Cl.Colors.border))
            .accessibilityElement(children: .ignore).accessibilityLabel(a11y)
    }
    private func spoofText(_ v: String) -> String {
        v == "invalid" ? "This address is written in a form that can’t be read normally, so it is shown exactly as your browser will use it."
            : "This address uses international letters that can imitate another site’s name, so it is shown in its raw form, the way your browser will use it."
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    ClIconView(icon: warn ? .warning : .external, size: 18, color: warn ? Cl.Semantic.careful : Cl.Colors.muted)
                    ClText(mail ? "Open your email app?" : "You’re leaving Cipherline", Cl.Roles.modalTitle)
                }
                if let says = m.mismatchSays, let goes = m.mismatchGoesTo {
                    callout(Text("The link text says ") + Text(says).bold() + Text(" but it goes to ") + Text(goes).bold() + Text("."))
                }
                if !mail {
                    ClText("This link opens in your browser. Check it goes where you expect:", Cl.Roles.body, tone: .secondary)
                    // The destination: dim scheme, the user name in the warning colour, the host with the site in bold, dim rest.
                    urlBox(Text(m.scheme).foregroundColor(Cl.Colors.muted)
                           + Text(m.userinfo.isEmpty ? "" : m.userinfo + "@").foregroundColor(Cl.Semantic.careful)
                           + Text(m.subdomain).foregroundColor(Cl.Colors.text) + Text(m.site).bold().foregroundColor(Cl.Colors.text) + Text(m.port).foregroundColor(Cl.Colors.text)
                           + Text(m.rest).foregroundColor(Cl.Colors.muted), "Destination: \(m.href)")
                    if let raw = m.idnRaw { (Text("International address. Raw form: ") + Text(raw).font(mono)).font(.custom("Nunito-Regular", size: 13)).foregroundColor(Cl.Colors.muted) }
                    if let v = m.spoof { callout(Text(spoofText(v))) }
                    if !m.userinfo.isEmpty { callout(Text("The part before the @ is a user name, not the site. This link goes to ") + Text(m.site).bold() + Text(".")) }
                } else {
                    Group {
                        if m.recipients.isEmpty { Text("Open your email app with a new message? It doesn’t say who it’s to.") }
                        else { m.recipients.enumerated().reduce(Text("Open your email app to write to ")) { acc, r in acc + Text(r.offset > 0 ? ", " : "") + Text(r.element).bold() } + Text("?") }
                    }.font(.custom("Nunito-Regular", size: 15)).foregroundColor(Cl.Colors.muted)
                    urlBox(Text(m.href).foregroundColor(Cl.Colors.muted), "Link: \(m.href)")
                    if m.prefills { ClText("It also fills in a subject or message. Read it before you send.", Cl.Roles.caption, tone: .secondary) }
                    if let v = m.spoof { callout(Text(spoofText(v))) }
                }
                if let shown = m.trustDomainShown, m.trustDomain != nil {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            ClCheckbox(checked: $trust)
                            (Text(mail ? "Always trust email links to " : "Always trust links to ") + Text(shown).bold())
                                .font(.custom("Nunito-Regular", size: 15)).foregroundColor(Cl.Colors.text)
                                .onTapGesture { trust.toggle() }
                        }
                        ClText((m.trustExactOnly ? "Only this exact address. " : mail ? "Includes its subdomains. " : "Includes its subdomains, like www.\(shown). ") + "Remove it any time in Settings → Privacy.", Cl.Roles.caption, tone: .secondary)
                    }
                }
                HStack(spacing: 8) {
                    ClButton("Cancel", variant: .ghost, fullWidth: true, action: onCancel)
                    ClButton(mail ? "Open email app" : warn ? "Visit anyway" : "Visit site", variant: warn ? .danger : .primary, fullWidth: true) { onVisit(trust) }
                }.padding(.top, 4)
            }
            .padding(20).frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

// MARK: Settings → Privacy: "Opening links" + "Trusted websites"

/// Desktop TrustedWebsitesSettings: the warning toggles, and the trusted websites with a search (Unicode or punycode), a count,
/// a bounded list that scrolls, Remove per site and "Remove all" behind an in-place confirm. Per account, encrypted database.
struct LinkWarningCards: View {
    @State private var warn = true
    @State private var sus = true
    @State private var version = 0
    @State private var query = ""
    @State private var confirmAll = false
    private func plural(_ n: Int) -> String { "\(n) trusted website\(n == 1 ? "" : "s")" }
    var body: some View {
        let total = Int(Core.shared.engine.trustedLinkDomainCount())
        let shown = Core.shared.engine.trustedLinkDomains(query: query)
        let _ = version
        VStack(spacing: 16) {
            SdCard(title: "Opening links") {
                SdRow(title: "Warn before opening links", info: "Ask “You’re leaving Cipherline?” before a link to a site you haven’t trusted opens in your browser.",
                      icon: .external, tone: warn ? .lume : .dim, first: true) {
                    ClToggle(isOn: Binding(get: { warn }, set: { warn = $0; Core.shared.engine.setLinkWarningPrefs(warn: $0, warnSuspicious: sus) }))
                }
                SdRow(title: "Still warn about suspicious links", info: "Link text naming a different site, look-alike addresses and a user name before the @ are how phishing links hide where they really go.",
                      note: warn ? "Only applies when “Warn before opening links” is off." : "Recommended", noteTone: warn ? .dim : .lume,
                      icon: .shieldAlert, tone: !warn && sus ? .lume : .dim, enabled: !warn) {
                    ClToggle(isOn: Binding(get: { sus }, set: { sus = $0; Core.shared.engine.setLinkWarningPrefs(warn: warn, warnSuspicious: $0) })).disabled(warn)
                }
            }
            SdCard(title: "Trusted websites", info: "Links to these sites open without the “You’re leaving Cipherline” check. Each one includes its subdomains. cipherline.chat is always trusted. A link whose text names a different site still asks first.") {
                VStack(alignment: .leading, spacing: 10) {
                    if total == 0 {
                        ClText("No trusted websites yet. Tick “Always trust links to …” when you open a link to add one.", Cl.Roles.caption, tone: .secondary)
                    } else {
                        ClSearchField(text: $query, placeholder: "Search trusted websites", clearable: true)
                        HStack {
                            ClText(query.trimmingCharacters(in: .whitespaces).isEmpty ? plural(total) : "\(shown.count) of \(plural(total))", Cl.Roles.caption, tone: .tertiary)
                            Spacer()
                            if !confirmAll { ClButton("Remove all", variant: .ghost, size: .sm, accessibilityLabel: "Remove all trusted websites") { confirmAll = true } }
                        }
                        if confirmAll {
                            VStack(alignment: .leading, spacing: 8) {
                                ClText("Remove all \(plural(total))? Links to them will ask before opening again.", Cl.Roles.body, tone: .body)
                                HStack(spacing: 8) {
                                    ClButton("Cancel", variant: .ghost, size: .sm) { confirmAll = false }
                                    ClButton("Remove all", variant: .danger, size: .sm) { _ = Core.shared.engine.untrustAllLinkDomains(); confirmAll = false; query = ""; version += 1 }
                                }
                            }
                            .padding(10).background(Cl.Colors.sink, in: RoundedRectangle(cornerRadius: 10))
                        }
                        // A long list scrolls inside a bounded height (the settings page keeps its own scroll).
                        ScrollView {
                            VStack(spacing: 0) {
                                if shown.isEmpty { ClText("No trusted websites match “\(query.trimmingCharacters(in: .whitespaces))”.", Cl.Roles.caption, tone: .secondary) }
                                ForEach(Array(shown.enumerated()), id: \.element.domain) { i, d in
                                    SdRow(title: d.shown, value: (d.exactOnly ? "This exact address" : "And its subdomains") + (d.raw.map { " · \($0)" } ?? ""), icon: .link, first: i == 0) {
                                        ClButton("Remove", variant: .ghost, size: .sm, icon: .close, accessibilityLabel: "Remove \(d.shown) from trusted websites") {
                                            _ = Core.shared.engine.untrustLinkDomain(domain: d.domain); version += 1
                                        }
                                    }
                                }
                            }
                        }
                        .frame(maxHeight: 360)
                    }
                }
                .padding(.vertical, 10)
            }
        }
        .onAppear {
            let p = Core.shared.engine.linkWarningPrefs()
            if p.count == 2 { warn = p[0]; sus = p[1] }
        }
    }
}
