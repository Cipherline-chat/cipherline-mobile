import SwiftUI
import PhotosUI

/// Desktop ServerSettingsModal as a full-screen page (see Android ServerSettings.kt): a tab list gated
/// like `serverSettingsTabVisibility`, plus a Channels page (desktop edits channels from the channel
/// list menus; no drag on a phone, so move up / down). UX mirror only — the server enforces.
/// Lane A owns this file; Members / Invites / Emojis / Bans / Audit Log are Lane B's `Server*Tab` views (ServerSettingsLaneB.swift).
struct ServerSettingsScreen: View {
    let server: ServerFfi
    let onDismiss: () -> Void
    @ObservedObject private var core = Core.shared
    @State private var page: String?
    @State private var access: SettingsAccessFfi

    init(server: ServerFfi, onDismiss: @escaping () -> Void) {
        self.server = server; self.onDismiss = onDismiss
        _access = State(initialValue: Core.shared.engine.serverSettingsAccess(serverId: server.serverId))
    }

    // srv-settings #160: Overview is the landing screen itself (ServerSettingsHome); every other section is a tile in its
    // menu and opens as a pushed page, gated exactly as before.
    private var tabs: [SettingsTabItem] {
        let violet = Color(red: 0x9D / 255, green: 0x8C / 255, blue: 1)
        return [
            SettingsTabItem(id: "storage", title: "Storage", icon: .storage, visible: access.storage, tint: Cl.Colors.lume),
            SettingsTabItem(id: "roles", title: "Roles", icon: .shield, visible: access.roles, tint: Cl.Colors.glow),
            SettingsTabItem(id: "channels", title: "Channels", icon: .hash, visible: access.canManageChannels, tint: Cl.Colors.lume),
            SettingsTabItem(id: "members", title: "Members", icon: .group, visible: access.members, tint: violet),
            SettingsTabItem(id: "invites", title: "Invites", icon: .link, visible: access.invites, tint: Cl.Colors.lume),
            SettingsTabItem(id: "emojis", title: "Emojis", icon: .emoji, visible: access.emojis, tint: Cl.Colors.glow),
            // Stickers: the same permission as emojis (desktop "Manage Emojis & Stickers").
            SettingsTabItem(id: "stickers", title: "Stickers", icon: .stickerGlyph, visible: access.emojis, tint: Cl.Colors.glow),
            SettingsTabItem(id: "bans", title: "Bans", icon: .ban, visible: access.bans, tint: Cl.Colors.flash),
            SettingsTabItem(id: "audit", title: "Audit Log", icon: .document, visible: access.audit, tint: violet),
        ].filter(\.visible)
    }

    var body: some View {
        ServerSettingsHome(server: server, access: access, tabs: tabs, onOpen: { page = $0 }, onDismiss: onDismiss)
            .id(access.overview)   // the landing re-seeds its form when Manage Server is granted / revoked live
        // Each settings page is pushed over the landing (slides in, swipes back).
        .clPush(item: Binding(get: { tabs.first { $0.id == page } }, set: { page = $0?.id })) { t in
            VStack(spacing: 0) {
                // role-perms-look: Roles draws its own top bar, so the role editor it pushes covers the whole page.
                if t.id != "roles" { ClTopBar(title: t.title, subtitle: server.name, onBack: { page = nil }) { EmptyView() } }
                Group {
                    switch t.id {
                    case "roles": RolesPage(server: server, title: t.title, onBack: { page = nil })
                    case "channels": ChannelsAdminPage(server: server)
                    case "members": ServerMembersTab(serverId: server.serverId)
                    case "invites": ServerInvitesTab(serverId: server.serverId)
                    case "storage": ServerStorageTab(server: server, onOpenEmojis: { page = "emojis" })
                    case "emojis": ServerEmojisTab(serverId: server.serverId)
                    case "stickers": ServerStickersTab(serverId: server.serverId)
                    case "bans": ServerBansTab(serverId: server.serverId)
                    case "audit": ServerAuditLogTab(serverId: server.serverId)
                    default: EmptyView()
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .background(Cl.Colors.abyss.ignoresSafeArea())
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: server.serverId) {
            _ = try? await core.engine.refreshServerPermissions(serverId: server.serverId)
            access = core.engine.serverSettingsAccess(serverId: server.serverId)
        }
        .onReceive(core.events) { e in
            if case .serversChanged = e { access = core.engine.serverSettingsAccess(serverId: server.serverId) }
        }
        .onChange(of: tabs.map(\.id)) { ids in if let p = page, !ids.contains(p) { page = nil } }
    }
}

/// A titled card, like the desktop settings cards.
struct AdminCard<Content: View>: View {
    var title: String? = nil
    /// settings-clean: the explanation lives behind an (i) beside the title, not as a paragraph.
    var info: String? = nil
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title {
                HStack(spacing: 0) {
                    ClText(title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                    if let info { SdInfoButton(about: title, text: info).padding(.leading, 4) }
                }
            }
            content()
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }
}

struct AdminPage<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        ScrollView { VStack(alignment: .leading, spacing: 12) { content() }.padding(.horizontal, 14).padding(.vertical, 10) }
            .scrollDismissesKeyboard(.interactively)
    }
}

/// Desktop `toPlainText`: only what a server / channel / role name may contain.
func plainText(_ s: String) -> String { plainName(s: s) }

/// Centre-crop to the target aspect, scale to the output size, JPEG q85 (desktop `imageCrop`).
func croppedJpeg(_ img: UIImage, to out: CGSize) -> Data? {
    let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1; fmt.opaque = true
    let target = out.width / out.height, src = img.size.width / img.size.height
    let crop = src > target ? CGSize(width: img.size.height * target, height: img.size.height) : CGSize(width: img.size.width, height: img.size.width / target)
    let scale = out.width / crop.width
    let r = UIGraphicsImageRenderer(size: out, format: fmt)
    return r.jpegData(withCompressionQuality: 0.85) { _ in
        img.draw(in: CGRect(x: -(img.size.width - crop.width) / 2 * scale, y: -(img.size.height - crop.height) / 2 * scale, width: img.size.width * scale, height: img.size.height * scale))
    }
}


/// profile-polish A2, shared by the profile editor, Server Settings → Overview and the group photo: tapping the
/// picture offers "Upload new…" / "Remove …" (danger) in an anchored menu, or opens the picker directly when
/// nothing is set. Remove keeps the caller's own confirm.
struct PictureMenu<Label: View>: View {
    let has: Bool
    let what: String
    let onUpload: () -> Void
    let onRemove: () -> Void
    @ViewBuilder let label: () -> Label
    var body: some View {
        if has {
            Menu {
                Button { onUpload() } label: { SwiftUI.Label("Upload new…", systemImage: "square.and.arrow.up") }
                Button(role: .destructive) { onRemove() } label: { SwiftUI.Label("Remove \(what)", systemImage: "trash") }
            } label: { label() }
            .buttonStyle(.plain)
        } else {
            Button(action: onUpload) { label() }.buttonStyle(.plain)
        }
    }
}
