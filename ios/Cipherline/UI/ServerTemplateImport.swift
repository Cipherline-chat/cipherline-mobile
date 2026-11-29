import SwiftUI
import PhotosUI

/// "Import from a Discord template" in the create-server flow (desktop DiscordTemplateImport; see
/// Android ServerTemplateImport.kt). Core: `cl-sync/src/server_template.rs`. The API fetches the
/// template — this device never talks to Discord — and builds the whole server.
struct DiscordTemplateImportSheet: View {
    let onBack: () -> Void
    let onCreated: (String) -> Void
    @State private var link = ""
    @State private var busy = false
    @State private var error: String?
    @State private var preview: TemplatePreviewFfi?
    @State private var name = ""
    @State private var showSkipped = false
    @State private var iconItem: PhotosPickerItem?
    @State private var iconImage: UIImage?

    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Import a Discord template", subtitle: preview == nil ? "Channels, roles and permissions, ready to go" : "Review it, then create your server", onBack: { if preview != nil && !busy { preview = nil; error = nil } else if !busy { onBack() } }) { EmptyView() }
            if let p = preview { previewStep(p) } else { linkStep }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
    }

    private var linkStep: some View {
        AdminPage {
            ClInput(text: $link, label: "Discord template link", placeholder: "https://discord.new/…", error: error)
                .onChange(of: link) { v in if v.count > 200 { link = String(v.prefix(200)) }; error = nil }
                .disabled(busy)
            ClText("We build the channels, categories, roles and permissions for you. Cipherline fetches the template itself, so your device never connects to Discord. Messages are never part of a template.", Cl.Roles.caption, tone: .tertiary)
            HStack(spacing: 10) {
                ClButton("Back", variant: .ghost, size: .sm, enabled: !busy) { onBack() }
                ClButton(busy ? "Fetching the template…" : "Preview template", size: .sm, enabled: !link.trimmingCharacters(in: .whitespaces).isEmpty && !busy, loading: busy) {
                    if !looksLikeTemplateLink(input: link) { error = "Paste a Discord template link, like discord.new/abc123."; return }
                    Task {
                        busy = true; error = nil
                        do { let p = try await Core.shared.engine.previewDiscordTemplate(link: link.trimmingCharacters(in: .whitespaces)); preview = p; name = p.serverName }
                        catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
        }
    }

    private func previewStep(_ p: TemplatePreviewFfi) -> some View {
        AdminPage {
            HStack(spacing: 12) {
                PhotosPicker(selection: $iconItem, matching: .images) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 16).fill(Cl.Colors.surface)
                        if let iconImage { Image(uiImage: iconImage).resizable().scaledToFill() } else { ClIconView(icon: .image, size: 22, color: Cl.Colors.faint) }
                    }.frame(width: 56, height: 56).clipShape(RoundedRectangle(cornerRadius: 16))
                }.disabled(busy).accessibilityLabel("Add a server icon (optional)")
                ClInput(text: $name, label: "Server name", helper: "\(name.count)/50", error: nil)
                    .onChange(of: name) { v in let f = Core.shared.engine.filterServerName(raw: v); if f != v { name = f }; error = nil }
                    .disabled(busy)
            }
            if iconImage != nil { ClButton("Remove icon", variant: .link, size: .sm) { iconImage = nil; iconItem = nil } }
            else { ClText("Tap the square to add an icon (optional).", Cl.Roles.caption, tone: .tertiary) }
            ClText("From Discord template \(p.templateName) · \(p.channelCount) channel\(p.channelCount == 1 ? "" : "s") · \(p.roleCount) role\(p.roleCount == 1 ? "" : "s")", Cl.Roles.caption, tone: .secondary)
            if !p.text.isEmpty || !p.calls.isEmpty {
                AdminCard(title: "Channels") { tree("Text channels", p.text, calls: false); tree("Calls", p.calls, calls: true) }
            }
            AdminCard(title: "Roles") {
                ForEach(Array(p.roles.enumerated()), id: \.offset) { _, r in
                    HStack(spacing: 8) { Circle().fill(Color(hex: r.color) ?? .clear).frame(width: 10, height: 10); ClText(r.name, Cl.Roles.bodySm, color: Color(hex: r.color)) }
                }
                HStack(spacing: 8) { Circle().fill(Cl.Colors.faint).frame(width: 10, height: 10); ClText("@everyone", Cl.Roles.bodySm, tone: .secondary) }
                ClText("You’re the owner, above every role.", Cl.Roles.caption, tone: .tertiary)
            }
            ForEach(p.warnings, id: \.self) { w in
                HStack(alignment: .top, spacing: 8) { ClIconView(icon: .warning, size: 16, color: Cl.Colors.glow); ClText(w, Cl.Roles.caption, tone: .secondary) }
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Cl.Colors.glow.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
            }
            if !p.skipped.isEmpty {
                ClButton("What won’t be imported (\(p.skipped.count))", variant: .link, size: .sm) { showSkipped.toggle() }
                if showSkipped { ForEach(Array(p.skipped.enumerated()), id: \.offset) { _, s in VStack(alignment: .leading) { ClText(s.item, Cl.Roles.bodyStrong); ClText(s.reason, Cl.Roles.caption, tone: .tertiary) } } }
            }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
            HStack(spacing: 10) {
                ClButton("Use a different link", variant: .ghost, size: .sm, enabled: !busy) { preview = nil; error = nil }
                ClButton(busy ? "Creating your server…" : "Create server", size: .sm, enabled: name.trimmingCharacters(in: .whitespaces).count >= 2 && !busy, loading: busy) {
                    Task {
                        busy = true; error = nil
                        do {
                            let id = try await Core.shared.engine.importDiscordTemplate(code: p.code, name: name)
                            // The icon is a separate encrypted upload; the server exists either way.
                            if let img = iconImage, let jpeg = croppedJpeg(img, to: CGSize(width: 512, height: 512)) {
                                do { try await Core.shared.engine.setServerImage(serverId: id, kind: "icon", bytes: jpeg, mime: "image/jpeg") }
                                // Explicit images: a refused icon is said (desktop toast "Picture not used"); the server exists either way.
                                catch { let t = errorText(error); if t == ExplicitStore.shared.copy.identityRefusal { InAppBanner.shared.show(key: "explicit-picture", title: ExplicitStore.shared.copy.pictureNotUsedTitle, body: t, openId: nil) } }
                            }
                            onCreated(id)
                        } catch { self.error = errorText(error) }
                        busy = false
                    }
                }
            }
        }
        .onChange(of: iconItem) { item in
            guard let item else { return }
            Task { if let d = try? await item.loadTransferable(type: Data.self) { iconImage = UIImage(data: d) } }
        }
    }

    @ViewBuilder private func tree(_ title: String, _ groups: [TemplateGroupFfi], calls: Bool) -> some View {
        if !groups.isEmpty {
            ClText(title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
            ForEach(Array(groups.enumerated()), id: \.offset) { _, g in
                if !g.category.isEmpty {
                    HStack(spacing: 4) { ClText(g.category.uppercased(), Cl.Roles.caption, tone: .secondary).lineLimit(1); if g.private { ClIconView(icon: .lock, size: 11, color: Cl.Colors.faint) } }.padding(.top, 4)
                }
                ForEach(Array(g.channels.enumerated()), id: \.offset) { _, c in
                    HStack(spacing: 6) {
                        ClIconView(icon: calls ? .volume : .hash, size: 13, color: Cl.Colors.faint)
                        ClText(c.name, Cl.Roles.bodySm).lineLimit(1)
                        if c.private { ClIconView(icon: .lock, size: 11, color: Cl.Colors.faint) }
                        if c.system { ClText("· system", Cl.Roles.caption, tone: .tertiary) }
                    }.padding(.leading, 6)
                }
                if g.channels.isEmpty { ClText("(empty)", Cl.Roles.caption, tone: .tertiary).padding(.leading, 6) }
            }
        }
    }
}
