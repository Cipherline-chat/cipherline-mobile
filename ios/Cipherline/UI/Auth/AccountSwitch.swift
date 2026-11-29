import BackgroundTasks
import Foundation
import SwiftUI

/// A DIFFERENT account is signing in or signing up on a phone that still holds another account's
/// data. Core reports it as the typed `ClError.AccountSwitchRequired` (sign-in: at the earliest
/// point the server names the account, after the password and BEFORE any 2FA code) or the UI asks
/// first via `previousAccount()` (sign-up: a new account is always a different one). Mirror of
/// Android `ui/auth/AccountSwitch.kt`.
func isAccountSwitch(_ e: Error) -> Bool {
    if let c = e as? ClError, case .AccountSwitchRequired = c { return true }
    return false
}

/// Confirm: core erases the old account's store, then the held-back sign-in continues.
func confirmAccountSwitch() async throws -> SignInOutcome {
    let out = try await Core.shared.engine.confirmAccountSwitch()
    AccountSwitchLocal.wipe()
    return out
}

/// Sign-up over another account's data, confirmed.
func wipePreviousAccount() async throws {
    try await Core.shared.engine.wipePreviousAccount()
    AccountSwitchLocal.wipe()
}

/// What lives outside the core's database and belongs to the previous account.
enum AccountSwitchLocal {
    static func wipe() {
        // Banners of the old account's conversations.
        let c = UNUserNotificationCenter.current()
        c.removeAllDeliveredNotifications()
        c.removePendingNotificationRequests(withIdentifiers: [])
        // The backup schedule, its folder bookmark + floor, and the Keychain backup passphrase.
        BackupPass.forget()
        let d = UserDefaults.standard
        for k in d.dictionaryRepresentation().keys where k.hasPrefix("cl.backup.") { d.removeObject(forKey: k) }
        BGTaskScheduler.shared.cancelAllTaskRequests()
        // Decrypted copies made for sharing / preview / export.
        let fm = FileManager.default
        for f in (try? fm.contentsOfDirectory(at: fm.temporaryDirectory, includingPropertiesForKeys: nil)) ?? [] { try? fm.removeItem(at: f) }
        // A13: the Share Extension's plaintext copies of what the old account shared in (the core wipe removes them too; this covers a partial wipe).
        ShareStore.removeAll()
        // B6: the system's share suggestions name the old account's chats.
        ShareSuggestions.clear()
        // security-3 L-9: a pending crash note belongs to the account that crashed.
        try? fm.removeItem(at: StorageGuard.supportDir.appendingPathComponent("crash"))
    }
}

extension View {
    /// The confirmation. A title that names the decision, whose data, what is removed, what is NOT
    /// removed and how to keep it; a destructive confirm and Cancel.
    func accountSwitchAlert(isPresented: Binding<Bool>, onConfirm: @escaping () -> Void, onCancel: @escaping () -> Void) -> some View {
        // usability2: with no stored name the copy read "another account’s account itself…".
        let named = Core.shared.engine.previousAccount()?.username.flatMap { $0.isEmpty ? nil : "@\($0)" }
        let whose = named.map { "\($0)\u{2019}s" } ?? "another account\u{2019}s"
        let acct = named.map { "\($0)\u{2019}s account" } ?? "That account"
        let target = named ?? "that account"
        return alert("Switch accounts on this phone?", isPresented: isPresented) {
            Button("Remove and continue", role: .destructive, action: onConfirm)
            Button("Cancel", role: .cancel, action: onCancel)
        } message: {
            Text("This phone still has \(whose) data. To continue as a different account, it will be removed from this phone: their messages that are kept only here, their keys and their settings.\n\n\(acct) itself is not deleted. You can sign in to it again later, but messages live only on devices: the old chats come back on this phone only from a backup or another signed-in device.\n\nWant to keep a copy first? Cancel, sign in to \(target) again and make a backup.")
        }
    }
}
