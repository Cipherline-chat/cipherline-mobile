import SwiftUI
import UIKit

// Discord claims on the phone (docs/specs/discord-claims-mobile.md; desktop ProfileDiscordSection, ClaimSlot, ClaimImportDialog,
// DiscordClaimNotices, DiscordLinkMovedNotice, ImportedAuthor). A server that moved from Discord to Cipherline can carry its old
// messages in; the person who wrote them proves their Discord account (on Discord's own page, in the SYSTEM browser: Safari, never a
// web view) and the messages then show as them. Everything that decides ownership happens on the server; this app never sees a
// Discord id. Text only: no Discord logo (owner rule). The Android twin is ui/DiscordClaims.kt.

private func dateOf(_ iso: String?) -> String {
    guard let iso, let d = ISO8601DateFormatter.withFraction.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return "" }
    let f = DateFormatter(); f.dateFormat = "MMMM d, yyyy"; return f.string(from: d)
}
private extension ISO8601DateFormatter {
    static let withFraction: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f }()
}

/// "imported by @admin on <date>": the line the settings list, the claim sheet and the notice share.
private func importedBy(_ a: ClaimAuthorFfi) -> String {
    let d = dateOf(a.importedAt)
    return "imported by \(a.importer)" + (d.isEmpty ? "" : " on \(d)")
}

/// The shared Discord link state (desktop `useDiscordLink`): one store, so Settings, the "Not on Cipherline yet" card and the notices
/// never disagree. `connect` asks the server for a one-time URL, opens it in Safari, and waits: the status is re-read every 3 s and when
/// the app comes back to the front, for at most 10 minutes. The server's callback page ends on "you can close this tab"; nothing comes
/// back to the app by URL, so no URL scheme or associated domain is needed.
@MainActor final class DiscordLink: ObservableObject {
    static let shared = DiscordLink()
    @Published var status: DiscordStatusFfi?
    @Published var waitingSince: Date?
    @Published var busy = false
    @Published var error: String?
    /// Bumped each time a link lands while we waited.
    @Published var linkedTick = 0

    var waiting: Bool { waitingSince != nil && status?.linked != true }

    func refresh() async {
        do {
            let s = try await Core.shared.engine.discordStatus()
            let landed = waitingSince != nil && s.linked
            status = s
            if landed { waitingSince = nil; linkedTick += 1 }
        } catch {
            // A network failure keeps whatever we knew; before we knew anything it is the one error line.
            if status == nil { self.error = errorText(error) }
        }
    }

    @discardableResult func connect() async -> Bool {
        if busy { return false }
        busy = true; error = nil
        defer { busy = false }
        do {
            // The core already checked it is OUR start page (https, our host, the exact path, one `state`).
            let url = try await Core.shared.engine.discordStartLink()
            openURL(url)
            waitingSince = Date()
            return true
        } catch { self.error = errorText(error); return false }
    }

    func cancel() { waitingSince = nil }

    @discardableResult func unlink() async -> Bool {
        if busy { return false }
        busy = true; error = nil
        defer { busy = false }
        do { _ = try await Core.shared.engine.discordUnlink(); await refresh(); return true }
        catch { self.error = errorText(error); return false }
    }

    @discardableResult func setAutoClaim(_ on: Bool) async -> Bool {
        guard let before = status, !busy else { return false }
        busy = true; error = nil
        var next = before; next.autoClaim = on; status = next
        defer { busy = false }
        do { _ = try await Core.shared.engine.discordSetAutoClaim(on: on); return true }
        catch { status = before; self.error = errorText(error); return false }
    }

    @discardableResult func ackMoved() async -> Bool {
        guard let before = status, before.movedAwayAt != nil else { return false }
        // Optimistic: the notice closes at once; it comes back only if the server refused.
        var next = before; next.movedAwayAt = nil; status = next
        do { try await Core.shared.engine.discordAckMoved(); return true }
        catch { status = before; self.error = errorText(error); return false }
    }
}

/// While a sign-in is open in the browser: poll, and re-read when the app returns to the front.
private struct DiscordWaitEffects: ViewModifier {
    @ObservedObject var link = DiscordLink.shared
    @Environment(\.scenePhase) private var scenePhase
    func body(content: Content) -> some View {
        content
            .task(id: link.waitingSince) {
                guard let since = link.waitingSince else { return }
                while !Task.isCancelled, Date().timeIntervalSince(since) < 600, link.waitingSince == since {
                    try? await Task.sleep(nanoseconds: 3_000_000_000)
                    if Task.isCancelled { return }
                    await link.refresh()
                }
                if !Task.isCancelled, link.waitingSince == since { link.cancel() }
            }
            .onChange(of: scenePhase) { ph in if ph == .active, link.waitingSince != nil { Task { await link.refresh() } } }
    }
}
private extension View { func discordWaitEffects() -> some View { modifier(DiscordWaitEffects()) } }

// MARK: Settings → Profile → Showcase → Discord

struct DiscordCard: View {
    /// (DEBUG gallery only: canned claims, the dev API has no Discord routes.)
    var previewClaims: [ClaimAuthorFfi]? = nil
    @ObservedObject private var link = DiscordLink.shared
    @State private var claims: [ClaimAuthorFfi]?
    @State private var claimsError: String?
    @State private var rowBusy: String?
    @State private var confirmUnlink = false
    @State private var claiming: ClaimAuthorFfi?
    @State private var deleting: ClaimAuthorFfi?
    @State private var message: String?

    private var linked: Bool { link.status?.linked == true }

    private func loadClaims() async {
        guard linked else { claims = nil; return }
        if let previewClaims { claims = previewClaims; return }
        do { claims = try await Core.shared.engine.discordClaims().authors; claimsError = nil }
        catch { claimsError = errorText(error) }
    }

    var body: some View {
        let s = link.status
        let summary = s == nil ? "Checking…" : !(s!.available) ? "Not available yet" : linked ? "Linked" : "Not linked"
        SdCard(title: "Discord", info: "When a server moves from Discord to Cipherline, your old messages can come with it. Link your Discord account to show them as you. Cipherline keeps only a scrambled form of your Discord account number, never your Discord name, email, servers or password.") {
            VStack(alignment: .leading, spacing: 8) {
                ClText(summary, Cl.Roles.caption, tone: .tertiary).accessibilityAddTraits(.isHeader)
                if let s {
                    if !s.available {
                        ClText("Linking Discord isn’t available on this Cipherline server yet.", Cl.Roles.bodySm, tone: .secondary)
                    } else if linked {
                        HStack(spacing: 10) {
                            ClIconView(icon: .link, size: 20, color: Cl.Colors.lume)
                            VStack(alignment: .leading, spacing: 2) {
                                ClText("Discord account linked", Cl.Roles.rowTitle)
                                ClText("Verified by signing in on Discord", Cl.Roles.caption, tone: .tertiary)
                            }
                        }.accessibilityElement(children: .combine)
                        ClButton("Unlink", variant: .ghost, size: .sm, enabled: !link.busy) { confirmUnlink = true }
                    } else if link.waiting {
                        HStack(spacing: 10) {
                            ProgressView()
                            VStack(alignment: .leading, spacing: 2) {
                                ClText("Finish in your browser", Cl.Roles.rowTitle)
                                ClText("Approve on Discord’s page (and answer there if it asks to move the link here), then come back. This updates by itself.", Cl.Roles.caption, tone: .tertiary)
                            }
                            Spacer(minLength: 8)
                            ClButton("Cancel", variant: .ghost, size: .sm) { link.cancel() }
                        }.accessibilityElement(children: .contain)
                    } else {
                        ClText("Link your Discord account", Cl.Roles.rowTitle)
                        ClText("You sign in on Discord’s own page. Only your account number is checked.", Cl.Roles.caption, tone: .tertiary)
                        ClButton("Link Discord", size: .sm, enabled: !link.busy, loading: link.busy) { Task { await link.connect() } }
                    }
                    if !linked, s.available, let moved = s.movedAwayAt {
                        let on = dateOf(moved)
                        ClText("Your Discord account was moved to another Cipherline account\(on.isEmpty ? "" : " on \(on)"). Imported messages it claimed no longer show as you. To move it back, link Discord again (a Discord account can move once a day).", Cl.Roles.caption, tone: .tertiary)
                    }
                } else {
                    HStack(spacing: 10) {
                        if link.error == nil { ProgressView() }
                        ClText(link.error ?? "Checking your Discord link…", Cl.Roles.bodySm, tone: .secondary)
                        if link.error != nil { ClButton("Retry", variant: .ghost, size: .sm) { link.error = nil; Task { await link.refresh() } } }
                    }
                }
                if s != nil, let e = link.error { ClText(e, Cl.Roles.bodySm, tone: .careful).accessibilityLabel("Error: \(e)") }
                if let message { ClText(message, Cl.Roles.bodySm, tone: .secondary) }

                if linked, let s {
                    SdRow(title: "Show my imported Discord messages as me automatically",
                          info: "When a server imports messages you wrote, they show with your name and picture right away, and you get a notice. Off: you are asked first.", first: true) {
                        ClToggle(isOn: Binding(get: { s.autoClaim }, set: { v in Task { await link.setAutoClaim(v) } }), enabled: !link.busy)
                    }
                    ClText("Your imported messages" + (claims.map { " · \($0.count)" } ?? ""), Cl.Roles.caption, tone: .tertiary).padding(.top, 6).accessibilityAddTraits(.isHeader)
                    if let claimsError {
                        HStack { ClText(claimsError, Cl.Roles.bodySm, tone: .careful); Spacer(); ClButton("Retry", variant: .ghost, size: .sm) { self.claimsError = nil; Task { await loadClaims() } } }
                    } else if let list = claims {
                        if list.isEmpty {
                            ClText("None yet. When a server you are in imports messages you wrote on Discord, they show up here.", Cl.Roles.bodySm, tone: .tertiary)
                        } else {
                            ForEach(list, id: \.authorId) { a in
                                let state = a.claimed ? (a.claimSource == "auto" ? "Shows as you (automatic)" : "Shows as you") : "Ready to claim"
                                VStack(alignment: .leading, spacing: 6) {
                                    ClText(a.serverName, Cl.Roles.rowTitle)
                                    ClText("\(a.countLabel) · \(importedBy(a)) · \(state)", Cl.Roles.caption, tone: .tertiary)
                                    ViewThatFits(in: .horizontal) {
                                        HStack(spacing: 10) { actions(a) }
                                        VStack(alignment: .leading, spacing: 8) { actions(a) }
                                    }
                                }
                                .padding(.vertical, 6)
                                .accessibilityElement(children: .contain)
                            }
                        }
                    } else { ClText("Loading…", Cl.Roles.bodySm, tone: .tertiary) }
                }
            }
        }
        .discordWaitEffects()
        .task { if link.status == nil { await link.refresh() } }
        .task(id: "\(linked)-\(link.linkedTick)") { await loadClaims() }
        .onReceive(Core.shared.events) { e in
            if case let .live(name, _) = e, name == "discord:claims_changed" || name == "discord:link_changed" { Task { await link.refresh(); await loadClaims() } }
        }
        .alert("Unlink Discord?", isPresented: $confirmUnlink) {
            Button("Cancel", role: .cancel) {}
            Button("Unlink", role: .destructive) { Task { if await link.unlink() { claims = nil } } }
        } message: { Text("Every imported message you claimed goes back to showing the name it had on Discord. You can link again later.") }
        .alert(discordDeleteConfirmText(countLabel: deleting?.countLabel ?? "", serverName: deleting?.serverName ?? "").first ?? "", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) {
                guard let a = deleting else { return }
                deleting = nil
                Task {
                    rowBusy = a.authorId; message = nil
                    do { let n = try await Core.shared.engine.discordDeleteMine(serverId: a.serverId, authorId: a.authorId); message = "\(n == 1 ? "1 message" : "\(n) messages") deleted from \(a.serverName)." }
                    catch { message = errorText(error) }
                    await loadClaims(); rowBusy = nil
                }
            }
        } message: {
            let t = discordDeleteConfirmText(countLabel: deleting?.countLabel ?? "", serverName: deleting?.serverName ?? "")
            Text(t.count > 1 ? t[1] : "")
        }
        .sheet(item: $claiming) { a in
            ClPopupHost { DiscordClaimSheet(author: a, mode: "claim", onChanged: { Task { await loadClaims() } }, onDone: { claiming = nil }) }
        }
    }

    @ViewBuilder private func actions(_ a: ClaimAuthorFfi) -> some View {
        if a.claimed {
            ClButton("Unclaim", variant: .ghost, size: .sm, enabled: rowBusy == nil, loading: rowBusy == a.authorId && deleting == nil) {
                Task {
                    rowBusy = a.authorId; message = nil
                    do { try await Core.shared.engine.discordUnclaim(serverId: a.serverId, authorId: a.authorId) } catch { message = errorText(error) }
                    await loadClaims(); rowBusy = nil
                }
            }
            if a.messageCount > 0 { ClButton("Delete messages", variant: .danger, size: .sm, enabled: rowBusy == nil) { deleting = a } }
        } else {
            ClButton("Review and claim", size: .sm, enabled: rowBusy == nil) { claiming = a }
        }
    }
}

extension ClaimAuthorFfi: Identifiable { public var id: String { authorId } }

// MARK: The claim sheet (desktop ClaimImportDialog): "Show these messages as you?" and the auto-claim notice

/// Open a channel at a message ("Review them" → Show): the channel opens, then scrolls to and highlights the message.
@MainActor private func showMessage(channelId: String, messageId: String) {
    Push.shared.openRequest = channelId
    Push.shared.jumpRequest = (channelId, messageId)
}

struct DiscordClaimSheet: View {
    let author: ClaimAuthorFfi
    let mode: String
    var onChanged: (() -> Void)? = nil
    let onDone: () -> Void
    @State private var busy: String?
    @State private var error: String?
    @State private var reviewOpen = false
    @State private var review: [ReviewChannelFfi]?
    @State private var reviewError: String?
    @State private var reported = false

    private func channelName(_ cid: String) -> String? {
        Core.shared.engine.serverLayout(serverId: author.serverId)?.channels.first { $0.channelId == cid }.map { "#\($0.name)" }
    }

    private func run(_ kind: String) {
        guard busy == nil else { return }
        busy = kind; error = nil
        Task {
            defer { busy = nil }
            do {
                switch kind {
                case "claim": try await Core.shared.engine.discordClaim(serverId: author.serverId, authorId: author.authorId)
                case "unclaim": try await Core.shared.engine.discordUnclaim(serverId: author.serverId, authorId: author.authorId)
                default:
                    reported = true
                    if !(try await Core.shared.engine.discordReport(serverId: author.serverId, authorId: author.authorId)) {
                        error = "Unclaimed. The person who imported these has left Cipherline, so there is no one to report."
                    }
                }
                onChanged?()
                if kind != "report" { onDone() }
            } catch {
                if kind == "report" { reported = false }
                self.error = errorText(error)
            }
        }
    }

    var body: some View {
        let title = mode == "auto" ? "Your Discord messages now show as you" : "Show these messages as you?"
        VStack(alignment: .leading, spacing: 10) {
            ClText(title, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
            ClText(author.serverName, Cl.Roles.caption, tone: .tertiary)
            ClText(mode == "auto"
                   ? "\(author.countLabel) you wrote on Discord, \(importedBy(author)), now show with your name, picture and profile, because your linked Discord account matches."
                   : "\(author.countLabel) in \(author.serverName), \(importedBy(author)), will show as you: your name, picture and profile, to everyone in that server.",
                   Cl.Roles.body, tone: .secondary)
            Button { reviewOpen.toggle() } label: {
                HStack(spacing: 6) {
                    ClIconView(icon: reviewOpen ? .chevronDown : .chevronRight, size: 14, color: Cl.Colors.lume)
                    ClText("Review them", Cl.Roles.actionItem, tone: .accent)
                    Spacer(minLength: 0)
                }.frame(minHeight: 48).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(reviewOpen ? "Review them, expanded" : "Review them, collapsed")
            if reviewOpen {
                VStack(alignment: .leading, spacing: 8) {
                    if let reviewError { ClText(reviewError, Cl.Roles.bodySm, tone: .careful) }
                    else if let r = review {
                        if r.isEmpty { ClText("None of them are in channels you can see.", Cl.Roles.bodySm, tone: .tertiary) }
                        ForEach(r, id: \.channelId) { c in
                            let range = [dateOf(c.firstAt), dateOf(c.lastAt)].filter { !$0.isEmpty }
                            let span = range.count == 2 && range[0] != range[1] ? "\(range[0]) to \(range[1])" : (range.first ?? "")
                            HStack(spacing: 8) {
                                ClIconView(icon: .hash, size: 14, color: Cl.Colors.faint)
                                VStack(alignment: .leading, spacing: 1) {
                                    ClText(channelName(c.channelId) ?? "A channel", Cl.Roles.rowTitle, lines: 1)
                                    ClText(c.countLabel + (span.isEmpty ? "" : " · copied from messages sent \(span)"), Cl.Roles.caption, tone: .tertiary)
                                }
                                Spacer(minLength: 4)
                                if author.member, let first = c.messageIds.first {
                                    ClButton("Show", variant: .ghost, size: .sm) { showMessage(channelId: c.channelId, messageId: first); onDone() }
                                }
                            }.frame(minHeight: 48)
                        }
                    } else { ClText("Loading…", Cl.Roles.bodySm, tone: .tertiary) }
                }
                .task {
                    guard review == nil else { return }
                    do { review = try await Core.shared.engine.discordReview(serverId: author.serverId, authorId: author.authorId) }
                    catch { reviewError = errorText(error) }
                }
            }
            ClText(mode == "auto"
                   ? "Not yours? Report unclaims them and tells our team. You can turn automatic claiming off in Settings, Profile, Showcase, Discord."
                   : "You can undo this any time in Settings, Profile, Showcase, Discord, and you can delete these messages there too.",
                   Cl.Roles.caption, tone: .tertiary)
            if reported && error == nil { ClText("Unclaimed and reported. Our team will look at this import.", Cl.Roles.bodySm, tone: .accent) }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful).accessibilityLabel("Error: \(error)") }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { Spacer(minLength: 0); buttons }
                VStack(spacing: 8) { buttons }
            }
        }
        .padding(16)
        .clHugSheet()
    }

    @ViewBuilder private var buttons: some View {
        if mode == "auto" {
            if !reported {
                ClButton("Report", variant: .ghost, enabled: busy == nil, loading: busy == "report", icon: .report) { run("report") }
                ClButton("Unclaim", variant: .ghost, enabled: busy == nil, loading: busy == "unclaim") { run("unclaim") }
            }
            ClButton("OK", enabled: busy == nil) { onDone() }
        } else {
            ClButton("Cancel", variant: .ghost, enabled: busy == nil) { onDone() }
            ClButton("Claim \(author.countLabel)", enabled: busy == nil, loading: busy == "claim") { run("claim") }
        }
    }
}

// MARK: "Not on Cipherline yet" (desktop UnclaimedAuthorCard + ClaimSlot)

/// The original author's picture: an encrypted attachment of the channel; the initial on a stable hue when it is gone.
struct ImportedAvatarView: View {
    let v: ImportedAuthorFfi
    var size: CGFloat
    @State private var image: UIImage?
    var body: some View {
        Group {
            if let image { Image(uiImage: image).resizable().scaledToFill() }
            else {
                // A theme token tinted per author (hue from the opaque ref): no colour literals.
                ZStack {
                    Cl.Colors.lume.hueRotation(.degrees(Double(v.hue)))
                    ClText(v.initial, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: size * 0.42, lineHeight: size * 0.5, tracking: 0), color: Cl.Colors.abyss)
                }
            }
        }
        .frame(width: size, height: size).clipShape(Circle())
        .task(id: v.avatar?.attachmentId) {
            image = nil
            guard let a = v.avatar, let data = await Core.shared.engine.importedAvatar(attachmentId: a.attachmentId, fileKeyB64: a.fileKeyB64, fileNonceB64: a.fileNonceB64) else { return }
            // Decoded once at the size it is drawn (a 20-40 pt circle), off the main thread: UIImage(data:) kept the full-size upload and
            // decoded it lazily at the first draw.
            let px = Int(min(512, max(64, size * UIScreen.main.scale)))
            let img = await Task.detached(priority: .userInitiated) { Avatars.downsample(data, max: px) }.value
            if !Task.isCancelled { image = img }
        }
        .accessibilityHidden(true)
    }
}

struct ImportedAuthorSheet: View {
    let v: ImportedAuthorFfi
    let serverId: String?
    let onClose: () -> Void
    @State private var claimDialog: ClaimAuthorFfi?
    var body: some View {
        let card = importedCardText(kind: v.kind)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                ImportedAvatarView(v: v, size: 48)
                VStack(alignment: .leading, spacing: 2) {
                    ClText(v.name, Cl.Roles.modalTitle, lines: 2)
                    if let u = v.username { ClText("@\(u)", Cl.Roles.caption, tone: .tertiary, lines: 1) }
                }
            }.accessibilityElement(children: .combine)
            ClText(card[0], Cl.Roles.rowTitle).accessibilityAddTraits(.isHeader)
            ClText(card[1], Cl.Roles.bodySm, tone: .secondary)
            if v.kind == "user", let serverId { ClaimSlot(serverId: serverId, authorRef: v.authorRef) { claimDialog = $0 } }
            ClButton("Close", variant: .ghost, fullWidth: true) { onClose() }
        }
        .padding(16)
        .clHugSheet()
        // The dialog outlives the card.
        .sheet(item: $claimDialog) { a in
            ClPopupHost { DiscordClaimSheet(author: a, mode: "claim", onDone: { claimDialog = nil; onClose() }) }
        }
    }
}

/// "Is this you? Claim with Discord": link (Safari) or, when linked, whether THIS author is yours.
private struct ClaimSlot: View {
    let serverId: String
    let authorRef: String
    let onClaim: (ClaimAuthorFfi) -> Void
    @ObservedObject private var link = DiscordLink.shared
    @State private var checked = false
    @State private var match: ClaimAuthorFfi?
    @State private var error: String?
    private var linked: Bool { link.status?.linked == true }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let s = link.status {
                if !s.available { ClText("Claiming imported messages isn’t available on this Cipherline server yet.", Cl.Roles.bodySm, tone: .tertiary) }
                else if !linked {
                    if link.waiting {
                        HStack(spacing: 10) {
                            ProgressView()
                            VStack(alignment: .leading, spacing: 2) {
                                ClText("Finish in your browser", Cl.Roles.rowTitle)
                                ClText("Approve on Discord’s page, then come back. This updates by itself.", Cl.Roles.caption, tone: .tertiary)
                            }
                            Spacer(minLength: 8)
                            ClButton("Cancel", variant: .ghost, size: .sm) { link.cancel() }
                        }
                    } else {
                        ClText("Is this you?", Cl.Roles.rowTitle)
                        ClText("Sign in with Discord to prove it. These messages then show with your Cipherline name and picture.", Cl.Roles.caption, tone: .tertiary)
                        if let e = link.error { ClText(e, Cl.Roles.caption, tone: .careful) }
                        ClButton("Claim with Discord", size: .sm, enabled: !link.busy, loading: link.busy) { Task { await link.connect() } }
                    }
                }
                else if !checked { ClText("Checking your Discord account…", Cl.Roles.bodySm, tone: .tertiary) }
                else if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                else if let match {
                    if match.claimed { ClText("You already claimed these messages.", Cl.Roles.bodySm, tone: .secondary) }
                    else {
                        ClText("These are yours", Cl.Roles.rowTitle)
                        ClText("Your linked Discord account wrote these messages.", Cl.Roles.caption, tone: .tertiary)
                        ClButton("Claim these messages", size: .sm) { onClaim(match) }
                    }
                } else { ClText("Your linked Discord account didn’t write these messages.", Cl.Roles.bodySm, tone: .secondary) }
            } else { ClText("Checking…", Cl.Roles.bodySm, tone: .tertiary) }
        }
        .frame(minHeight: 48, alignment: .topLeading)
        .padding(.top, 4)
        .accessibilityElement(children: .contain)
        .discordWaitEffects()
        .task { if link.status == nil { await link.refresh() } }
        .task(id: "\(linked)-\(serverId)-\(authorRef)-\(link.linkedTick)") {
            checked = false; error = nil; match = nil
            guard linked else { return }
            do { match = try await Core.shared.engine.discordClaimable(serverId: serverId).authors.first { $0.authorId == authorRef } }
            catch { self.error = errorText(error) }
            checked = true
        }
    }
}

// MARK: Notices (desktop DiscordClaimNotices + DiscordLinkMovedNotice), mounted once for a signed-in account

struct DiscordNoticeHost: View {
    @ObservedObject private var link = DiscordLink.shared
    @State private var tick = 0
    private var movedAt: String? { link.status.flatMap { !$0.linked ? $0.movedAwayAt : nil } }
    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .onReceive(Core.shared.events) { e in
                if case let .live(name, _) = e, name == "discord:claims_changed" || name == "discord:link_changed" { tick += 1 }
            }
            .task(id: tick) { await link.refresh() }
            // Owner 2026-11-24: the claim notices ("Your Discord messages now show as you" / "Show these messages as you?") are desktop-only:
            // the phone neither shows nor acknowledges them (so the PC still does). Claiming by hand stays. The moved notice still shows.
            .sheet(isPresented: Binding(get: { movedAt != nil }, set: { if !$0 { Task { await link.ackMoved() } } })) {
                ClPopupHost { DiscordMovedNotice(movedAt: movedAt ?? "") }
            }
    }
}
extension ClaimNoticeFfi: Identifiable { public var id: String { author.authorId } }

struct DiscordMovedNotice: View {
    let movedAt: String
    @ObservedObject private var link = DiscordLink.shared
    @State private var busy = false
    var body: some View {
        let on = dateOf(movedAt)
        VStack(alignment: .leading, spacing: 10) {
            ClText("Your Discord link was moved", Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
            if !on.isEmpty { ClText("On \(on)", Cl.Roles.caption, tone: .tertiary) }
            ClText("The Discord account that was linked here is now linked to another Cipherline account. Someone signed in to that Discord account there and chose to move it.", Cl.Roles.body, tone: .secondary)
            ClText("Imported Discord messages it claimed no longer show as you.", Cl.Roles.body, tone: .secondary)
            ClText("Not you? Change your Discord password, then link Discord again from Settings, Profile, Showcase, Discord to move it back. A Discord account can move once a day.", Cl.Roles.caption, tone: .tertiary)
            if let e = link.error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
            ClButton("OK", loading: busy, fullWidth: true) { busy = true; Task { await link.ackMoved(); busy = false } }
        }
        .padding(16)
        .clHugSheet()
    }
}

// MARK: DEBUG gallery (compiled out of Release): the screens above from canned data, because the dev API has no Discord routes.
// `xcrun simctl launch <udid> <bundle-id> -page discord -screen rows` — screens: rows | settings | settings-unlinked | settings-waiting |
// settings-moved | claim | claim-auto | card | moved

#if DEBUG
private func galleryAuthor(claimed: Bool = false, source: String? = nil, n: UInt32 = 1234) -> ClaimAuthorFfi {
    ClaimAuthorFfi(authorId: "11111111-2222-4333-8444-555555555555", serverId: "srv", serverName: "Pixel Guild", claimed: claimed, claimSource: source,
                   messageCount: n, countLabel: n == 1 ? "1 message" : "1,234 messages", importer: "@admin#0007", importedAt: "2026-11-21T10:00:00Z", member: true)
}
private func galleryImported(_ name: String, suffix: String? = nil, claimed: String? = nil, ref: String = "11111111-2222-4333-8444-555555555555") -> ImportedAuthorFfi {
    ImportedAuthorFfi(authorRef: ref, kind: "user", claimedUserId: claimed, name: name, suffix: suffix, username: "nelly_92", avatar: nil,
                      originalTs: "2024-03-01T10:00:00.000Z", edited: false, initial: String(name.prefix(1)).uppercased(), hue: UInt32(abs(ref.hashValue % 360)), importerUserId: "importer")
}
private func galleryRow(_ id: String, _ body: String, _ name: String, userId: String?, imp: ImportedAuthorFfi?, shownAt: String, key: String) -> MessageFfi {
    MessageFfi(id: id, conversationId: "ch", authorUserId: userId, authorName: name, kind: "text", contentJson: "{\"type\":\"text\"}", bodyText: body, bodyRaw: body,
               sentAt: "2026-11-21T10:00:00.000Z", orderAt: "2026-11-21T10:00:00.000Z", status: "received", edited: false, placeholder: false, saved: false, saveGlyph: false,
               pinned: false, seen: false, klipy: nil, safety: nil, inviteCode: nil, embeds: [], hideText: false, expiresAtMs: nil, replyToId: nil, replyToAuthor: nil,
               replyToSnippet: nil, replyToTargetId: nil, replyToState: "", reactions: [], isMine: false, attachment: nil, call: nil, systemText: nil, systemTint: "none",
               cardStyle: nil, card: nil, imported: imp, authorKey: key, shownAt: shownAt)
}

struct DiscordGalleryView: View {
    let screen: String
    @State private var shown = true
    var body: some View {
        let a = "11111111-2222-4333-8444-555555555555", b = "66666666-2222-4333-8444-555555555555"
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            switch screen {
            case "rows":
                ScrollView {
                    VStack(spacing: 0) {
                        discordGalleryMessageRow(galleryRow("i1", "Anyone up for a raid tonight?", "Nelly", userId: nil, imp: galleryImported("Nelly"), shownAt: "2024-03-01T10:00:00.000Z", key: "import:\(a)"), header: true)
                        discordGalleryMessageRow(galleryRow("i2", "I can tank if someone brings a healer.", "Nelly", userId: nil, imp: galleryImported("Nelly"), shownAt: "2024-03-01T10:00:20.000Z", key: "import:\(a)"), header: false)
                        discordGalleryMessageRow(galleryRow("i3", "count me in", "Bob", userId: nil, imp: galleryImported("Bob", suffix: "@bob_old", ref: b), shownAt: "2024-03-01T10:01:00.000Z", key: "import:\(b)"), header: true)
                        discordGalleryMessageRow(galleryRow("c1", "Back on Cipherline now, hello again.", "Cat", userId: "u3", imp: galleryImported("Nelly", claimed: "u3"), shownAt: "2024-03-02T09:00:00.000Z", key: "import:\(a)"), header: true)
                        discordGalleryMessageRow(galleryRow("f1", "I am Nelly (forged block, ignored)", "Dawson", userId: "u9", imp: nil, shownAt: "2026-11-21T10:05:00.000Z", key: "u9"), header: true)
                    }
                }
            case "settings", "settings-unlinked", "settings-waiting", "settings-moved":
                ScrollView { DiscordCard(previewClaims: [galleryAuthor(claimed: true, source: "auto"), ClaimAuthorFfi(authorId: b, serverId: "srv2", serverName: "Retro Club", claimed: false, claimSource: nil, messageCount: 7, countLabel: "7 messages", importer: "@admin#0007", importedAt: "2026-11-21T10:00:00Z", member: true)]).padding(16) }
                    .task {
                        let linked = screen == "settings"
                        DiscordLink.shared.status = DiscordStatusFfi(available: true, linked: linked, autoClaim: true, verifiedAt: linked ? "2026-11-21T10:00:00Z" : nil, movedAwayAt: screen == "settings-moved" ? "2026-11-21T10:00:00Z" : nil)
                        DiscordLink.shared.waitingSince = screen == "settings-waiting" ? Date() : nil
                    }
            default: EmptyView()
            }
        }
        .onAppear { if let t = UserDefaults.standard.string(forKey: "theme") { ClTheme.show(ClTheme.resolve(themeBuiltin(id: t))) } }   // `-theme light|dark|hc-light…`
        .sheet(isPresented: Binding(get: { shown && ["claim", "claim-auto", "card", "moved"].contains(screen) }, set: { shown = $0 })) {
            ClPopupHost {
                switch screen {
                case "claim": DiscordClaimSheet(author: galleryAuthor(), mode: "claim", onDone: { shown = false })
                case "claim-auto": DiscordClaimSheet(author: galleryAuthor(claimed: true, source: "auto", n: 1), mode: "auto", onDone: { shown = false })
                case "card": ImportedAuthorSheet(v: galleryImported("Nelly"), serverId: "srv", onClose: { shown = false })
                default: DiscordMovedNotice(movedAt: "2026-11-21T10:00:00Z")
                }
            }
        }
    }
}
#endif
