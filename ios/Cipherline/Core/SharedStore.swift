import Foundation
import Security

/// ios-nse: where the account database lives, shared by the app and its Notification Service Extension (NSE).
///
/// Before this build the database (`core.db` + its `-wal` / `-shm`) lived in the app's own Application Support, where no extension can
/// reach it. The NSE has to open the SAME database (same identity keys, same read cursors, same "already announced" cursors), so it now
/// lives in the App Group container: `<group>/Library/Application Support/cl/`. The attachment cache (`media/`) and the crash note stay
/// where they were: queued uploads name their staged file by absolute path, and the NSE has its own small cache.
///
/// The one-time move (`resolve`) is ROLL-FORWARD and never opens anything:
/// 1. the database files are renamed into `<app support>/cl-move/` one by one (same volume: each rename is atomic, a file is always in
///    exactly one of the two places);
/// 2. `cl-move` is renamed to the shared `cl/` directory in ONE rename: the NSE (which only ever opens the shared path, and never creates
///    a database) sees either no database or the whole set, never half of it;
/// 3. a process killed between the steps finds `cl-move` at the next launch and finishes it; a rename that fails puts the files back.
/// The Keychain key is NOT moved or re-minted: it stays in the app's own access group (`<team>.chat.cipherline.app`), which the NSE is
/// given through `keychain-access-groups`.
enum SharedStore {
    static let appGroup = "group.chat.cipherline.app"
    /// Darwin notification the NSE posts after it wrote to the database (the app re-reads what changed).
    static let didWriteNote = "chat.cipherline.nse.did-write"
    static let dbName = "core.db"
    static let dbFiles = ["core.db", "core.db-wal", "core.db-shm", "core.db-journal"]
    static let stagingName = "cl-move"

    static var groupRoot: URL? { FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup) }
    /// `<group>/Library/Application Support/cl` (not created here: only the migration's rename or a fresh install creates it).
    static var sharedDir: URL? { groupRoot?.appendingPathComponent("Library/Application Support/cl", isDirectory: true) }
    /// The NSE's own small ciphertext cache (avatars it had to fetch). A cache: the system may purge it.
    static var nseMediaDir: URL? { groupRoot?.appendingPathComponent("Library/Caches/cl-nse-media", isDirectory: true) }
    /// A file the app writes with `.complete` protection: unreadable while the phone is locked (the NSE's lock probe).
    static var lockProbe: URL? { groupRoot?.appendingPathComponent("Library/lock-probe") }

    /// The shared database exists (the NSE opens nothing otherwise: `ClEngine.open` would CREATE an empty one).
    static func sharedDatabaseExists() -> Bool {
        guard let d = sharedDir else { return false }
        return FileManager.default.fileExists(atPath: d.appendingPathComponent(dbName).path)
    }

    enum Resolution: Equatable {
        /// Open the database here (the shared directory).
        case shared(URL)
        /// Keep using the old location (no App Group container in this build, or the move failed and was rolled back).
        case legacy(URL, reason: String)
        /// The files are split between the old place and the staging directory and could not be reunited: open NOTHING now (opening the
        /// old path would create an empty database next to the real one). The storage screen's "Try again" runs this again.
        case retryLater(String)
    }

    /// Decide where the database is, moving it into `shared` once if needed. `legacy` is the app's Application Support. Pure file work,
    /// no database is opened; safe to run on every launch (a finished move is one `fileExists`). Logic tests drive it with temp dirs.
    static func resolve(legacy: URL, shared: URL?, fm: FileManager = .default) -> Resolution {
        guard let shared else { return .legacy(legacy, reason: "no app group container") }
        func exists(_ u: URL) -> Bool { fm.fileExists(atPath: u.path) }
        let staging = legacy.appendingPathComponent(stagingName, isDirectory: true)
        let sharedDb = shared.appendingPathComponent(dbName)
        if exists(sharedDb) {
            // Already moved. (A database at the old path as well = an older build opened there after a downgrade; it is left alone,
            // the shared one holds the history this build wrote.)
            return .shared(shared)
        }
        let legacyHasDb = dbFiles.contains { exists(legacy.appendingPathComponent($0)) }
        if !exists(staging) && !legacyHasDb {
            // Nothing to move (a fresh install, or signed out with no database yet): start in the shared place.
            do { try fm.createDirectory(at: shared, withIntermediateDirectories: true) } catch { return .legacy(legacy, reason: "create shared dir: \(error.localizedDescription)") }
            return .shared(shared)
        }
        // 1. Into the staging directory (also finishes a move a killed process left half done).
        do {
            try fm.createDirectory(at: staging, withIntermediateDirectories: true)
            for f in dbFiles where exists(legacy.appendingPathComponent(f)) {
                let dst = staging.appendingPathComponent(f)
                if exists(dst) {
                    // Both copies of one file can only mean an interrupted earlier run copied, not moved: never guess which is newer.
                    return .retryLater("both \(f) in the old place and in \(stagingName)")
                }
                try fm.moveItem(at: legacy.appendingPathComponent(f), to: dst)
            }
        } catch {
            return rollBack(staging: staging, legacy: legacy, fm: fm, why: "stage: \(error.localizedDescription)")
        }
        guard exists(staging.appendingPathComponent(dbName)) else {
            // A -wal / -shm without its database is nothing we can open; put it back and carry on where we were.
            return rollBack(staging: staging, legacy: legacy, fm: fm, why: "no core.db to move")
        }
        // 2. One rename makes the whole set appear at the shared path.
        do {
            try fm.createDirectory(at: shared.deletingLastPathComponent(), withIntermediateDirectories: true)
            if exists(shared) {
                // An empty / stray directory (no core.db, checked above): set it aside, never delete what we did not write.
                let aside = shared.deletingLastPathComponent().appendingPathComponent("cl-aside-\(Int(Date().timeIntervalSince1970))")
                try fm.moveItem(at: shared, to: aside)
            }
            try fm.moveItem(at: staging, to: shared)
        } catch {
            return rollBack(staging: staging, legacy: legacy, fm: fm, why: "publish: \(error.localizedDescription)")
        }
        return .shared(shared)
    }

    /// Put staged files back where they came from. If that fails too, the set is split: open nothing (`retryLater`).
    private static func rollBack(staging: URL, legacy: URL, fm: FileManager, why: String) -> Resolution {
        var ok = true
        for f in dbFiles {
            let src = staging.appendingPathComponent(f)
            guard fm.fileExists(atPath: src.path) else { continue }
            let dst = legacy.appendingPathComponent(f)
            if fm.fileExists(atPath: dst.path) { ok = false; continue }
            do { try fm.moveItem(at: src, to: dst) } catch { ok = false }
        }
        if ok { try? fm.removeItem(at: staging) }
        return ok ? .legacy(legacy, reason: why) : .retryLater(why)
    }

    /// Lock probe: the app (re)writes it with `.complete` protection; the NSE reads it to know whether the phone is locked right now
    /// (an extension has no `UIApplication.isProtectedDataAvailable`). The simulator never locks files, so it always reads "unlocked".
    static func writeLockProbe() {
        guard let u = lockProbe else { return }
        try? FileManager.default.createDirectory(at: u.deletingLastPathComponent(), withIntermediateDirectories: true)
        if FileManager.default.fileExists(atPath: u.path) { return }
        try? Data("1".utf8).write(to: u, options: [.atomic, .completeFileProtection])
    }

    /// True = the phone is locked (the probe exists and cannot be read). No probe yet = unknown = treated as unlocked.
    static func phoneLocked() -> Bool {
        guard let u = lockProbe, FileManager.default.fileExists(atPath: u.path) else { return false }
        return (try? Data(contentsOf: u)) == nil
    }
}

/// The SQLCipher key: 32 random bytes in the Keychain, this device only, readable after the
/// first unlock (so a background wake can open the database). Never synced, never backed up.
/// ios-nse: compiled into the app AND the Notification Service Extension. The item lives in the app's default access group
/// (`<team>.chat.cipherline.app`, its application identifier); the extension lists that group in `keychain-access-groups`, so a query
/// without an access group finds it from both. Only the app ever creates or deletes it.
enum KeyVault {
    private static let service = "chat.cipherline.db"
    private static let account = "db-key-v1"

    enum Read { case found(Data), missing, wrongSize, failed(OSStatus) }

    private static var base: [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account] }

    /// Reads the key and says WHY when it can't (ACC-042: no more `fatalError` — `StorageGuard` shows the storage screens).
    static func read() -> Read {
        var q = base; q[kSecReturnData as String] = true
        var out: CFTypeRef?
        let found = SecItemCopyMatching(q as CFDictionary, &out)
        if found == errSecSuccess { if let d = out as? Data, d.count == 32 { return .found(d) }; return .wrongSize }
        if found == errSecItemNotFound { return .missing }
        return .failed(found)
    }

    /// Mints the key. Only for a first run with NO database on disk (the caller checks). App only.
    static func create() -> Data? {
        var bytes = Data(count: 32)
        guard bytes.withUnsafeMutableBytes({ SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }) == errSecSuccess else { return nil }
        var add = base
        add[kSecValueData as String] = bytes
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemDelete(base as CFDictionary)
        return SecItemAdd(add as CFDictionary, nil) == errSecSuccess ? bytes : nil
    }

    static func deleteKey() { SecItemDelete(base as CFDictionary) }
}
