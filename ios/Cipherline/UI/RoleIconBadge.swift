import SwiftUI
import PhotosUI

/// Role icons (desktop `RoleIconBadge`, `utils/roleStyle.ts`). The core decides WHICH icon a member / role shows
/// (`SrvMemberFfi.icon`, `SrvRoleFfi.icon`, `AdminRoleFfi.icon`); this draws it and loads an image icon through the core (server-emoji
/// route, encrypted on-disk cache). Desktop (owner decision 2026-11-22): member list, profile / member-card role chips, role list and
/// editor; never next to message author names. Twin of Android `RoleIconBadge.kt`.
final class RoleIcons: ObservableObject {
    static let shared = RoleIcons()
    /// Bumped when a requested image arrives, so a badge holding a placeholder re-draws.
    @Published var version = 0
    private let cache = NSCache<NSString, NSData>()
    private var inflight = Set<String>()
    private var retries: [String: Int] = [:]
    private let retryDelays: [UInt64] = [2, 8, 20]

    init() { cache.totalCostLimit = DeviceClass.cacheBytes(2 * 1024 * 1024) }

    /// The image id is the attachment id: it changes when the icon changes, so a cached image is never stale.
    private func key(_ serverId: String, _ roleId: String, _ imageId: String) -> String { "\(serverId)/\(roleId)/\(imageId)" }
    func bytes(_ serverId: String, _ roleId: String, _ imageId: String) -> Data? { cache.object(forKey: key(serverId, roleId, imageId) as NSString) as Data? }
    /// DEBUG gallery only: put an image in the cache so a fixture icon draws without the core.
    func seed(_ serverId: String, _ roleId: String, _ imageId: String, _ data: Data) { cache.setObject(data as NSData, forKey: key(serverId, roleId, imageId) as NSString, cost: data.count) }

    func request(_ serverId: String, _ roleId: String, _ imageId: String) {
        let k = key(serverId, roleId, imageId)
        guard cache.object(forKey: k as NSString) == nil, !inflight.contains(k) else { return }
        inflight.insert(k)
        Task.detached { [self] in
            let img = await Core.shared.engine.roleIconImage(serverId: serverId, roleId: roleId)
            await MainActor.run {
                inflight.remove(k)
                if let img { cache.setObject(img.bytes as NSData, forKey: k as NSString, cost: img.bytes.count); version += 1 }
                else if (retries[k] ?? 0) < retryDelays.count {
                    let n = retries[k] ?? 0; retries[k] = n + 1
                    Task { try? await Task.sleep(nanoseconds: retryDelays[n] * 1_000_000_000); self.request(serverId, roleId, imageId) }
                }
            }
        }
    }
}

/// One role icon at a square `size` that SCALES WITH DYNAMIC TYPE (like the name beside it; capped at 2x). Emoji: the glyph. Image: a
/// same-size neutral placeholder until it loads, then the picture (animated ones freeze under Reduce Motion). `decorative` where the role
/// name is right next to it (the label is then not announced twice).
struct RoleIconBadge: View {
    let serverId: String
    let icon: RoleIconFfi
    @ScaledMetric private var box: CGFloat
    private let cap: CGFloat
    var decorative = false
    @ObservedObject private var store = RoleIcons.shared
    @ClReduceMotion private var reduce

    init(serverId: String, icon: RoleIconFfi, size: CGFloat, decorative: Bool = false) {
        self.serverId = serverId; self.icon = icon; self.decorative = decorative
        _box = ScaledMetric(wrappedValue: size, relativeTo: .body); cap = size * 2
    }

    var body: some View {
        let side = min(box, cap)
        Group {
            if let emoji = icon.emoji {
                Text(emoji).font(.system(size: side * 0.8)).lineLimit(1).minimumScaleFactor(0.5).frame(width: side, height: side)
            } else if let imageId = icon.imageId {
                if let d = store.bytes(serverId, icon.roleId, imageId), let image = PersonalEmojis.animated(d) ?? ImageGuard.image(d) {
                    if reduce || image.images == nil { Image(uiImage: image.images?.first ?? image).resizable().scaledToFit().frame(width: side, height: side) }
                    else { AnimatedImage(image: image).frame(width: side, height: side) }
                } else {
                    RoundedRectangle(cornerRadius: 4).fill(Cl.Colors.bright.opacity(0.08)).frame(width: side, height: side)
                        .task(id: imageId) { store.request(serverId, icon.roleId, imageId) }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityHidden(decorative)
        .accessibilityLabel(icon.label)
        .accessibilityAddTraits(.isImage)
    }
}

/// Pure wording for the editor: the same strings on both phones (desktop `RoleIconPicker`).
enum RoleIconText {
    static let help = "Shown next to member names in the member list and on profiles. Members show the icon of their highest role that has one."
    static let footer = "PNG, JPEG, WebP or GIF up to 5 MB, cropped to a square. Free on every server."
    static let customEmoji = "Pick a standard emoji, or upload an image for a custom icon."
}

/// Server settings > Roles > a role: "Role icon" (desktop `RoleIconPicker`): a preview well, Upload image (the app's image positioning
/// step, then the core encrypts + uploads), Choose emoji (the emoji picker; standard emoji only), Remove (only with an icon). The
/// server enforces MANAGE_ROLES and the role hierarchy; `enabled` only mirrors it. A failure shows the core's own wording (never the
/// server's text), also on a server that has no role icons yet.
struct RoleIconSection: View {
    let serverId: String
    let role: AdminRoleFfi
    let enabled: Bool
    @State private var busy: String?
    @State private var error: String?
    @State private var pickItem: PhotosPickerItem?
    @State private var picking = false
    @State private var crop: (UIImage, Data)?
    @State private var emojiPicker = false
    @State private var confirmRemove = false

    private func run(_ what: String, _ work: @escaping () async throws -> Void) {
        Task {
            error = nil; busy = what
            do { try await work() } catch { self.error = errorText(error) }
            busy = nil
        }
    }

    var body: some View {
        let can = enabled && busy == nil
        FlowSection(title: "Role icon", footer: RoleIconText.footer) {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 14) {
                    Group {
                        if busy == "upload" { ClText("Uploading…", Cl.Roles.caption, tone: .tertiary) }
                        else if let icon = role.icon { RoleIconBadge(serverId: serverId, icon: icon, size: 32) }
                        else { ClText("None", Cl.Roles.caption, tone: .tertiary).accessibilityLabel("No role icon") }
                    }
                    .frame(width: 56, height: 56)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                    ClText(RoleIconText.help, Cl.Roles.caption, tone: .tertiary)
                }
                SrvFlow {
                    ClButton("Upload image", variant: .ghost, size: .sm, enabled: can, loading: busy == "upload", icon: .upload) { KeyboardFocus.resign(); picking = true }
                    ClButton("Choose emoji", variant: .ghost, size: .sm, enabled: can, loading: busy == "emoji", icon: .smile) { emojiPicker = true }
                    if role.icon != nil { ClButton("Remove", variant: .ghost, size: .sm, enabled: can, loading: busy == "remove", icon: .close) { confirmRemove = true } }
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful).accessibilityLabel("Role icon error: \(error)") }
            }.padding(.vertical, 8)
        }
        .photosPicker(isPresented: $picking, selection: $pickItem, matching: .images)
        .onChange(of: pickItem) { it in if let it { Task { await picked(it) } } }
        .fullScreenCover(item: Binding(get: { crop.map { CropItem(image: $0.0, data: $0.1) } }, set: { if $0 == nil { crop = nil } })) { ci in
            PanZoomCrop(image: ci.image, circle: false, outW: 256, outH: 256, title: "Position the role icon", animatedSource: ci.data) { data in
                crop = nil
                let mime = data.count > 12 && data.prefix(4) == Data("RIFF".utf8) && data.dropFirst(8).prefix(4) == Data("WEBP".utf8) ? "image/webp" : "image/jpeg"
                run("upload") { try await Core.shared.engine.setRoleIconImage(serverId: serverId, roleId: role.roleId, bytes: data, mime: mime) }
            } onCancel: { crop = nil }
        }
        .sheet(isPresented: $emojiPicker) { ClPopupHost {
            EmojiPickerSheet(onPick: { _, v in
                emojiPicker = false
                // Unicode only: a custom / personal emoji is not a role icon (desktop: "upload the image instead").
                if v.hasPrefix("<:") { error = RoleIconText.customEmoji }
                else { run("emoji") { try await Core.shared.engine.setRoleIconEmoji(serverId: serverId, roleId: role.roleId, emoji: v) } }
            }).presentationDetents([.large])
        } }
        .confirmationDialog("Remove the role icon?", isPresented: $confirmRemove, titleVisibility: .visible) {
            Button("Remove", role: .destructive) { run("remove") { try await Core.shared.engine.clearRoleIcon(serverId: serverId, roleId: role.roleId) } }
        } message: { Text("Members show the icon of their next role that has one, or none.") }
    }

    /// Desktop `validateImageUpload`: JPG / PNG / WEBP / GIF, at most 10 MiB; then the position step.
    private func picked(_ it: PhotosPickerItem) async {
        defer { pickItem = nil }
        error = nil
        guard let data = try? await it.loadTransferable(type: Data.self), let img = UIImage(data: data) else { error = "Unsupported file type. Use JPG, PNG, WEBP, or GIF."; return }
        if data.count > 10 * 1024 * 1024 { error = String(format: "File is %.1f MB. Maximum is 10 MB.", Double(data.count) / 1_048_576); return }
        crop = (img, data)
    }
}

/// Desktop `MemberRoleChipRow` (Server settings > Members): up to 3 small chips, each the role's colour dot, its OWN icon (11 px, decorative: the
/// name is beside it) and its name; "+N" for the rest.
struct MemberRoleChips: View {
    let serverId: String
    let roles: [SrvRoleFfi]
    let roleIds: [String]
    var max = 3
    var body: some View {
        let set = RoleChipsRule.chips(roles, roleIds: roleIds, max: max, id: { $0.roleId }, position: { $0.position })
        if !set.shown.isEmpty {
            SrvFlow {
                ForEach(set.shown, id: \.roleId) { r in
                    HStack(spacing: 4) {
                        Circle().fill(roleSwatch(Color(hex: r.color ?? ""), r.secondaryColor, fallback: Cl.Colors.faint)).frame(width: 8, height: 8)
                        if let ic = r.icon { RoleIconBadge(serverId: serverId, icon: ic, size: 11, decorative: true) }
                        ClText(r.name, Cl.Roles.caption, tone: .secondary, lines: 1)
                    }
                    .padding(.horizontal, 7).padding(.vertical, 3)
                    .background(Cl.Colors.raise, in: Capsule())
                    .overlay(Capsule().strokeBorder(Cl.Colors.border, lineWidth: 1))
                    .frame(maxWidth: 160)
                }
                if set.more > 0 { ClText("+\(set.more)", Cl.Roles.caption, tone: .tertiary) }
            }.padding(.top, 4)
        }
    }
}
