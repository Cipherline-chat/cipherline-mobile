import UIKit

/// Shared bits of the "pick a picture, then position it" flows (onboarding, Settings → Profile, group photo,
/// role icon, server icon). Pure UIKit, no app dependencies: compiled into CipherlineLogicTests too.

/// What `.fullScreenCover(item:)` is keyed on while a picked picture is being positioned.
///
/// The `id` MUST be stable for the same picture. This struct is rebuilt on every read of the cover's
/// `Binding` (`crop.map { CropItem(image: $0) }`), and it used to take `id = UUID()`, i.e. a NEW identity
/// per read. SwiftUI reads that binding on every body pass, and a text field with the keyboard up makes a
/// body pass at every keyboard / focus change, so the cover saw "a different item" over and over:
/// dismiss, re-present, dismiss... (owner 2026-11-28: "a loop if you have the keyboard open when you go to
/// upload"). The image instance is the identity: the same picture is the same item however often it is read.
struct CropItem: Identifiable {
    let image: UIImage
    var data: Data? = nil
    var id: ObjectIdentifier { ObjectIdentifier(image) }
    init(image: UIImage, data: Data? = nil) { self.image = image; self.data = data }
}

enum KeyboardFocus {
    /// Takes the keyboard (and any focused field's caret) away BEFORE a picker / cover is presented, so the
    /// presentation does not race the keyboard's hide animation and the field does not grab focus back when
    /// the picker closes. A no-op when nothing has focus.
    static func resign() {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }
}
