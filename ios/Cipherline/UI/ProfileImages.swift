import SwiftUI
import PhotosUI
import UIKit

// Desktop ProfilePane avatar / banner (twin of Android ProfileEditor.kt BasicsTab): the banner and
// the avatar are shown and changed in place — tap either to pick a picture, position it with
// drag-and-pinch (desktop ImageCropper; avatar 512×512 round, banner 1200×480), then it is
// encrypted on the device (core `own_profile.rs`) and saved at once. A GIF / animated WebP is cropped frame by
// frame in the core and stays animated (desktop `allowAnimated`).

struct ProfileImagePickers: View {
    let userId: String
    let username: String
    let avatarId: String?
    let bannerId: String?
    let onDone: () -> Void
    @State private var pickAvatar = false
    @State private var pickBanner = false
    @State private var avatarItem: PhotosPickerItem?
    @State private var bannerItem: PhotosPickerItem?
    @State private var banner: UIImage?
    @State private var busy: String?
    @State private var note: (Bool, String)?
    @State private var confirmRemove: Bool?
    @State private var crop: (Bool, UIImage, Data)?
    @ObservedObject private var own = OwnStatus.shared

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ZStack(alignment: .bottomLeading) {
                Menu { Button { KeyboardFocus.resign(); pickBanner = true } label: { Label(bannerId != nil ? "Upload new…" : "Upload…", systemImage: "square.and.arrow.up") }
                       if bannerId != nil { Button(role: .destructive) { confirmRemove = true } label: { Label("Remove banner", systemImage: "trash") } } } label: {
                    Color.clear
                        .aspectRatio(1200.0 / 480.0, contentMode: .fit)
                        .frame(maxWidth: .infinity)
                        .background {
                            ZStack {
                                LinearGradient(colors: [Cl.Colors.raise, Cl.Colors.surface], startPoint: .topLeading, endPoint: .bottomTrailing)
                                if let banner { ClAnimatedPicture(key: bannerId.map { "pbanner:\($0)" }, still: banner, priority: true, maxPx: 1024) }
                            }
                        }
                        .overlay {
                            if busy == "banner" { ClText("Uploading…", Cl.Roles.label, tone: .secondary) }
                            else if bannerId == nil { HStack(spacing: 6) { ClIconView(icon: .image, size: 16, color: Cl.Colors.faint); ClText("Add a banner", Cl.Roles.label, tone: .tertiary) } }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: 14))
                        .overlay(alignment: .topTrailing) {
                            Circle().fill(Color.black.opacity(0.45)).frame(width: 36, height: 36).overlay(ClIconView(icon: .camera, size: 16, color: .white)).padding(8)
                        }
                }
                .buttonStyle(.plain).disabled(busy != nil)
                .accessibilityLabel(bannerId != nil ? "Change banner" : "Add a banner")
                .padding(.bottom, 40)

                Menu { Button { KeyboardFocus.resign(); pickAvatar = true } label: { Label(avatarId != nil ? "Upload new…" : "Upload…", systemImage: "square.and.arrow.up") }
                       if avatarId != nil { Button(role: .destructive) { confirmRemove = false } label: { Label("Remove picture", systemImage: "trash") } } } label: {
                    ClAvatar(id: userId, name: username, size: 72)
                        .padding(4).background(Circle().fill(Cl.Colors.deep))
                        .overlay(alignment: .bottomTrailing) {
                            Circle().fill(Cl.Colors.lume).frame(width: 26, height: 26).overlay(ClIconView(icon: .camera, size: 13, color: Cl.Colors.onLume))
                        }
                }
                .buttonStyle(.plain).disabled(busy != nil)
                .accessibilityLabel("Change avatar")
                .offset(x: 12)
            }
            // profile-polish A2: no separate Remove buttons — a tap on the banner / picture offers Upload new… / Remove.
            if let note { ClText(note.1, Cl.Roles.bodySm, tone: note.0 ? .careful : .ok) }
        }
        .photosPicker(isPresented: $pickAvatar, selection: $avatarItem, matching: .images)
        .photosPicker(isPresented: $pickBanner, selection: $bannerItem, matching: .images)
        .task(id: bannerId) {
            if let b = bannerId, let bytes = await Core.shared.engine.profileImage(attachmentId: b) { AnimatedMedia.offer("pbanner:\(b)", bytes); banner = ImageGuard.image(bytes) } else { banner = nil }
        }
        .onChange(of: avatarItem) { item in if let item { Task { await picked(item, banner: false) } } }
        .onChange(of: bannerItem) { item in if let item { Task { await picked(item, banner: true) } } }
        .fullScreenCover(item: Binding(get: { crop.map { CropItem(image: $0.1, data: $0.2) } }, set: { if $0 == nil { crop = nil } })) { ci in
            let isBanner = crop?.0 ?? false
            PanZoomCrop(image: ci.image, circle: !isBanner, outW: isBanner ? 1200 : 512, outH: isBanner ? 480 : 512, title: isBanner ? "Position your banner" : "Position your avatar", animatedSource: ci.data) { data in
                crop = nil
                Task { await upload(data, banner: isBanner) }
            } onCancel: { crop = nil }
        }
        .confirmationDialog(confirmRemove == true ? "Remove your banner?" : "Remove your avatar?", isPresented: Binding(get: { confirmRemove != nil }, set: { if !$0 { confirmRemove = nil } }), titleVisibility: .visible) {
            Button("Remove", role: .destructive) {
                let banner = confirmRemove == true
                confirmRemove = nil
                Task {
                    busy = banner ? "banner" : "avatar"
                    do { try await Core.shared.engine.removeProfileImage(banner: banner); note = (false, banner ? "Banner removed." : "Avatar removed."); onDone() } catch { note = (true, "Couldn’t remove it.") }
                    busy = nil
                }
            }
        } message: { Text(confirmRemove == true ? "Your profile goes back to its theme colours." : "People will see your initials instead.") }
    }

    /// Desktop validateImageUpload: type + 10 MB, then crop (a GIF / animated WebP stays animated).
    private func picked(_ item: PhotosPickerItem, banner isBanner: Bool) async {
        defer { avatarItem = nil; bannerItem = nil }
        note = nil
        guard let data = try? await item.loadTransferable(type: Data.self) else { note = (true, "That image couldn’t be read."); return }
        if data.count > 10 * 1024 * 1024 { note = (true, String(format: "File is %.1f MB. Maximum is 10 MB.", Double(data.count) / 1_048_576)); return }
        guard let img = UIImage(data: data) else { note = (true, "Unsupported file type. Use JPG, PNG, WEBP, or GIF."); return }
        crop = (isBanner, img, data)
    }

    private func upload(_ bytes: Data, banner isBanner: Bool) async {
        busy = isBanner ? "banner" : "avatar"; note = nil
        defer { busy = nil }
        do {
            let att = try await Core.shared.engine.setProfileImage(banner: isBanner, bytes: bytes)
            // SOC-004: the public copy the invite link shows (desktop `publishPublicAvatarInBackground`), fail-soft.
            if !isBanner { Task { await PublicAvatar.publish(attachmentId: att, bytes: bytes) } }
            note = (false, isBanner ? "Banner updated." : "Avatar updated.")
            if isBanner { banner = ImageGuard.image(bytes) }
            Avatars.shared.invalidate()
            onDone()
        } catch { note = (true, isBanner ? "Your banner could not be uploaded. Try again." : "Your avatar could not be uploaded. Try again.") }
    }
}
