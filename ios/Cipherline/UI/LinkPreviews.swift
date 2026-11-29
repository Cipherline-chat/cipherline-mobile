import SwiftUI

// Link previews for the message being written (desktop `useComposerEmbeds` + `ComposerEmbedPreviews`; docs/handoff/embeds-send.md).
//
// While "Generate link previews" is on (Settings → Privacy), each previewable link in the draft (the core decides: the readers' own
// embed rules, https only, at most five) starts building a preview once typing pauses. The previews show above the composer with an ×
// each. At send the core waits at most 1.5 s for ones still building (a slow site is sent without its preview) and the preview rides
// inside the end-to-end encrypted message; the people you send it to never contact the site.
//
// BUILD GATE (`LinkPreviewsGate.available`): ON in every build (dev, staging, prod) since the owner approved it on 2026-11-27 ("Turn them
// on"); only a build made with Info.plist `CLLinkPreviews` = build setting `CL_LINK_PREVIEWS` = "0" leaves them out. While off nothing is
// built, the Settings row is hidden, and the core refuses to fetch or send (`linkPreviewsSetBuildEnabled`). The user's own switch is
// Settings > Privacy "Generate link previews" (default on, as on desktop).

/// One chip: a link of the draft and what has been built for it so far.
/// `failed`: nothing came because of a passing failure (a timeout, a reset, a 5xx, a verify page): "Preview didn’t load" with Retry (a link with NO
/// preview has no chip at all). `transient`: a card came but a passing failure spoiled it (no picture): "<site> · didn’t fully load" with Retry.
/// Desktop copy.
struct LinkChip: Identifiable {
    let url: String
    var loading: Bool
    var title: String?
    var site: String?
    var picture: UIImage?
    var snapshotting = false
    var failed = false
    var transient = false
    var id: String { url }
    var canRetry: Bool { LinkChipCopy.canRetry(loading: loading, snapshotting: snapshotting, failed: failed, transient: transient) }
}

/// Release gating (see above). Not actor-isolated: the engine is opened off the main actor.
enum LinkPreviewsGate {
    static let available: Bool = {
        let v = (Bundle.main.object(forInfoDictionaryKey: "CLLinkPreviews") as? String) ?? ""
        // On unless the build turned it off (owner, 2026-11-27).
        return v != "0"
    }()
}

@MainActor
final class LinkPreviewState: ObservableObject {

    /// The chips, in link order (a link whose site gave nothing has no chip).
    @Published var chips: [LinkChip] = []
    /// Links whose chip was removed with the × for the message being written.
    private(set) var dismissed: Set<String> = []
    /// A send is waiting for the previews; the send button must not fire a second one.
    var finalizing = false
    /// Links whose better preview was still coming when the message was sent (attach it after the send).
    var lateUrls: [String] = []
    func takeLate() -> [String] { let l = lateUrls; lateUrls = []; return l }

    func dismiss(_ url: String) { dismissed.insert(url); chips.removeAll { $0.url == url } }
    /// After a send or a cancel: the next message starts clean.
    func reset() { dismissed = []; chips = [] }

    private func put(_ c: LinkChip) {
        if let i = chips.firstIndex(where: { $0.url == c.url }) { chips[i] = c } else if !dismissed.contains(c.url) { chips.append(c) }
    }

    /// Reconcile the chips with the draft's links: new links start building, links that left the text lose their chip.
    func sync(links: [String], conversationId: String, engine: ClEngine) async {
        chips.removeAll { !links.contains($0.url) || dismissed.contains($0.url) }
        // The core learns what the draft still wants: a link that left it loses its snapshot.
        engine.linkPreviewsSetDraft(holder: conversationId, urls: links.filter { !dismissed.contains($0) })
        for u in links where !dismissed.contains(u) && !chips.contains(where: { $0.url == u }) { put(LinkChip(url: u, loading: true)) }
        // A new link builds; one a passing failure spoiled asks again (the core rebuilds it once 15 s have passed, else answers the same at once).
        let toBuild = links.filter { u in !dismissed.contains(u) && (chips.first(where: { $0.url == u }).map { $0.loading || $0.canRetry } ?? false) }
        await withTaskGroup(of: Void.self) { group in
            for u in toBuild {
                group.addTask { [weak self] in await self?.settle(u, engine: engine, retry: false) }
            }
        }
    }

    /// The chip's Retry: build this link's preview again now (what a passing failure left; a good preview is never thrown away by it).
    func retry(_ url: String, engine: ClEngine) async {
        guard chips.contains(where: { $0.url == url && $0.canRetry }) else { return }
        put(LinkChip(url: url, loading: true))
        await settle(url, engine: engine, retry: true)
    }

    /// Ask the core for the link's chip and show what came: a preview, a failed chip (Retry), or nothing (no chip).
    private func settle(_ u: String, engine: ClEngine, retry: Bool) async {
        let c = retry ? await engine.linkPreviewRetry(url: u) : await engine.linkPreviewChip(url: u)
        if c.status == "failed" {
            if !dismissed.contains(u), chips.contains(where: { $0.url == u }) { put(LinkChip(url: u, loading: false, failed: true)) }
            return
        }
        if c.status != "ready" { chips.removeAll { $0.url == u }; return }
        let img = c.picture.flatMap { UIImage(data: $0) }
        if !dismissed.contains(u), chips.contains(where: { $0.url == u }) {
            put(LinkChip(url: u, loading: false, title: c.title, site: c.site, picture: img, snapshotting: c.snapshotting, transient: c.transient))
        }
        // A page with no picture of its own: the hidden web view takes a snapshot; the chip gets it when it lands.
        guard c.snapshotting else { return }
        PageSnapshotWorker.shared.kick(engine: engine)
        let f = await engine.linkPreviewChipFinal(url: u)
        guard f.status == "ready", !dismissed.contains(u), chips.contains(where: { $0.url == u }) else { return }
        put(LinkChip(url: u, loading: false, title: f.title, site: f.site, picture: f.picture.flatMap { UIImage(data: $0) }, snapshotting: false, transient: f.transient))
    }

    /// Before a send / an edit: the core waits (at most 1.5 s) for previews still building, attaches pictures and stages the list.
    func finalize(engine: ClEngine, conversationId: String, text: String, editMessageId: String?) async {
        let r = await engine.linkPreviewsFinalize(conversationId: conversationId, text: text, dismissed: Array(dismissed), editMessageId: editMessageId)
        lateUrls = r.lateUrls
        // The snapshots of the late ones go on after the send: keep the worker running.
        if !r.lateUrls.isEmpty { PageSnapshotWorker.shared.kick(engine: engine) }
    }

    /// After the send: attach the better previews that were not ready (an embeds-only edit that readers do not mark "(edited)").
    nonisolated static func attachLate(engine: ClEngine, conversationId: String, messageId: String, text: String, late: [String]) {
        guard !late.isEmpty else { return }
        Task.detached { _ = await engine.linkPreviewsAttachLate(conversationId: conversationId, messageId: messageId, text: text, lateUrls: late) }
    }
}

/// The chips above the composer. Always in the hierarchy (a zero-height anchor while empty) so its `.task` follows the draft:
/// 450 ms after typing pauses a half-typed link is not fetched.
struct LinkPreviewStrip: View {
    @ObservedObject var state: LinkPreviewState
    let draft: String
    let canEmbed: Bool
    let engine: ClEngine
    let conversationId: String
    var body: some View {
        VStack(spacing: 6) {
            ForEach(state.chips) { c in LinkPreviewChipView(chip: c, onRemove: { state.dismiss(c.url) }, onRetry: { Task { await state.retry(c.url, engine: engine) } }) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Link previews for this message")
        .task(id: "\(canEmbed)|\(draft)") {
            guard LinkPreviewsGate.available, canEmbed, engine.linkPreviewsEnabled(), draft.range(of: "http", options: .caseInsensitive) != nil else { state.chips = []; return }
            try? await Task.sleep(nanoseconds: 450_000_000)
            guard !Task.isCancelled else { return }
            await state.sync(links: engine.previewableLinks(text: draft), conversationId: conversationId, engine: engine)
        }
    }
}

private struct LinkPreviewChipView: View {
    let chip: LinkChip
    let onRemove: () -> Void
    let onRetry: () -> Void
    var body: some View {
        let host = URL(string: chip.url)?.host.map { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 } ?? chip.url
        HStack(spacing: 10) {
            ZStack {
                Cl.Colors.abyss
                if chip.loading { ProgressView().progressViewStyle(.circular).tint(Cl.Colors.lume).scaleEffect(0.7) }
                else if let p = chip.picture { Image(uiImage: p).resizable().scaledToFill() }
                else { ClIconView(icon: .link, size: 16, color: Cl.Colors.faint) }
            }
            .frame(width: 40, height: 40).clipShape(RoundedRectangle(cornerRadius: 10)).clipped()
            VStack(alignment: .leading, spacing: 1) {
                ClText(LinkChipCopy.title(loading: chip.loading, failed: chip.failed, title: chip.title, host: host), Cl.Roles.label, lines: 1)
                ClText(LinkChipCopy.subtitle(loading: chip.loading, snapshotting: chip.snapshotting, transient: chip.transient, site: chip.site, host: host), Cl.Roles.caption, tone: .secondary, lines: 1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if chip.canRetry {
                Button(action: onRetry) {
                    ClIconView(icon: .refresh, size: 16, color: Cl.Colors.faint).frame(width: 48, height: 48).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(LinkChipCopy.retryDescription(host: host))
            }
            Button(action: onRemove) {
                ClIconView(icon: .close, size: 16, color: Cl.Colors.faint).frame(width: 48, height: 48).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Don’t include a preview of \(host)")
        }
        .padding(.leading, 8).padding(.vertical, 6).padding(.trailing, 2)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
    }
}
