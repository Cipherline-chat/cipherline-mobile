import Foundation

/// Two small pure rules from the security-3 pass, kept free of UIKit / the engine so the logic-test bundle can pin them.

/// The backup file's default base name (L-19). The device's host name is usually the owner's name ("Dawsons-iPhone") and the file name is
/// visible to whoever holds the backup folder, so a NEW destination gets a generic name plus a random suffix; a destination that was
/// already set up under the old default keeps its name (so it keeps finding its file).
enum BackupNaming {
    static func base(stored: String?, destinationAlreadySetUp: Bool, hostSlug: String, random: String) -> String {
        if let stored, !stored.isEmpty { return stored }
        return "cipherline-backup-" + (destinationAlreadySetUp ? hostSlug : "iphone-" + String(random.prefix(6)).lowercased())
    }
}

/// Which leftovers in the temporary directory the start-up sweep removes (L-11): the app's own decrypted `export-` / `play-` copies at
/// once, anything else once it is older than an hour (nothing is still in flight from a previous process by then).
enum TmpSweepRule {
    static let staleAfter: TimeInterval = 3600
    static func shouldRemove(name: String, modified: Date?, now: Date) -> Bool {
        if name.hasPrefix("export-") || name.hasPrefix("play-") { return true }
        guard let modified else { return false }   // unknown age: leave it
        return now.timeIntervalSince(modified) > staleAfter
    }
}
