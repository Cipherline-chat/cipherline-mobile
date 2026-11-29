import Foundation
import Security
import SwiftUI
import UIKit

// ACC-042 — desktop `StorageLockedScreen` / `StorageCorruptedScreen` / `StorageReadFailedScreen`, for the PHONE's
// keystore model (Android twin: `ui/StorageLocked.kt`). The database key lives in the Keychain, this device only.
// There is NO recovery key to enter (owner decision: no exportable recovery key on mobile). What replaces it:
// "Try again" (a Keychain that is merely not ready yet) and "Start fresh" behind a confirm, which erases this
// phone's local store and signs in again. Nothing is ever erased, and no new key is ever minted over an existing
// database, silently. (This replaces `fatalError` on a Keychain failure.)

enum StorageProblem: Equatable {
    /// The Keychain key that opens the database is gone or unusable (new phone via a restore, a reset).
    case locked
    /// The key is fine but the database file can't be read as a database (an interrupted write, disk trouble).
    case corrupted
    /// A read hiccup that retrying usually fixes (e.g. the phone has not been unlocked since it restarted).
    case readFailed(String)
}

enum StorageGuard {
    private static let lock = NSLock()
    private(set) static var problem: StorageProblem?
    private(set) static var engine: ClEngine?
    private static var settled = false

    static var supportDir: URL {
        let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }
    static var dbName: String { Core.demo ? "demo.db" : "core.db" }
    /// ios-nse: where the database was opened (the App Group container after the one-time move, else Application Support).
    private(set) static var dbDir: URL?
    /// The database is in the App Group container, so the Notification Service Extension can open it: only then may this phone ask the
    /// server for visible `mutable-content` message alerts (`Push.didRegister`).
    static var sharedStoreInUse: Bool { if let d = dbDir, let s = SharedStore.sharedDir { return d.standardizedFileURL == s.standardizedFileURL }; return false }
    /// Why the database stayed in (or went back to) Application Support, for diagnostics.
    private(set) static var sharedStoreNote: String?

    /// Open the engine once, or say why it can't be. Idempotent; `retry()` runs it again.
    @discardableResult
    static func openIfNeeded() -> StorageProblem? {
        lock.lock(); defer { lock.unlock() }
        if settled { return problem }
        problem = attempt()
        settled = true
        return problem
    }

    static func retry() -> StorageProblem? {
        lock.lock(); defer { lock.unlock() }
        engine = nil
        problem = attempt()
        settled = true
        return problem
    }

    /// "Start fresh": erase this phone's local encrypted store and its Keychain key. Local only.
    static func startFresh() {
        let fm = FileManager.default
        let dir = supportDir
        for n in ["core.db", "core.db-wal", "core.db-shm", "core.db-journal", "demo.db", "demo.db-wal", "demo.db-shm"] { try? fm.removeItem(at: dir.appendingPathComponent(n)) }
        // ios-nse: the database may live in the App Group container (and a half-finished move in cl-move).
        if let shared = SharedStore.sharedDir { for n in SharedStore.dbFiles { try? fm.removeItem(at: shared.appendingPathComponent(n)) } }
        try? fm.removeItem(at: dir.appendingPathComponent(SharedStore.stagingName))
        try? fm.removeItem(at: dir.appendingPathComponent("media"))
        try? fm.removeItem(at: dir.appendingPathComponent("crash"))
        KeyVault.deleteKey()
    }

    private static func attempt() -> StorageProblem? {
        let support = supportDir
        Core.protectDatabaseFiles(in: support)
        if let forced = devForced() { return forced }
        // ios-nse: the one-time move into the App Group container (SharedStore.resolve: roll-forward, opens nothing). The demo database
        // stays where it is. A split set (a move that could not be finished OR undone) opens nothing: "Try again" runs this again.
        let dir: URL
        if Core.demo {
            dir = support
        } else {
            switch SharedStore.resolve(legacy: support, shared: SharedStore.sharedDir) {
            case .shared(let d): dir = d; sharedStoreNote = nil
            case .legacy(let d, let why): dir = d; sharedStoreNote = why; NSLog("SharedStore: staying in Application Support (%@)", why)
            case .retryLater(let why): sharedStoreNote = why; NSLog("SharedStore: move not finished (%@)", why); return .readFailed("Storage move")
            }
            Core.protectDatabaseFiles(in: dir)
        }
        dbDir = dir
        let dbExists = FileManager.default.fileExists(atPath: dir.appendingPathComponent(dbName).path)
        var key: Data
        switch KeyVault.read() {
        case .found(let k): key = k
        case .missing:
            // A database with no key to open it: the key is lost. Do NOT generate a new one.
            if dbExists { return .locked }
            guard let k = KeyVault.create() else { return .readFailed("Keychain") }
            key = k
        case .wrongSize: return .locked
        case .failed(let status):
            // Not-yet-readable (before first unlock / Keychain not answering) is transient; anything else says the item is unusable.
            return Self.transient(status) ? .readFailed("Keychain \(status)") : .locked
        }
        defer { key.resetBytes(in: 0..<key.count) }
        // Phase 6: take over the React Native app's account/history BEFORE the engine opens the database.
        if !Core.demo { RnMigration.runIfNeeded(dbPath: dir.appendingPathComponent("core.db").path, dbKey: key) }
        do {
            // The attachment cache stays in Application Support (queued uploads name their staged file there by absolute path).
            engine = try Core.makeEngine(dir: dir, dbName: dbName, key: key, mediaDir: support.appendingPathComponent("media"))
            Core.excludeFromBackup(in: support)
            return nil
        } catch {
            let m = errorText(error).lowercased()
            // The core words a wrong key AND a damaged file the same way ("could not be opened with this key"); the key itself
            // was read fine above, so it is the file.
            if m.contains("could not be opened") || m.contains("not a database") || m.contains("malformed") || m.contains("corrupt") || m.contains("file is") { return .corrupted }
            return .readFailed(String(describing: type(of: error)))
        }
    }

    private static func transient(_ s: OSStatus) -> Bool {
        s == errSecInteractionNotAllowed || s == errSecNotAvailable || s == errSecUserCanceled || s == errSecIO
    }

    /// DEV: `CL_DEV_STORAGE_PROBLEM=locked|corrupted|readfailed` forces a screen (once per launch — Try again then proceeds).
    private static var devForcedOnce = true
    private static func devForced() -> StorageProblem? {
        #if DEBUG
        guard devForcedOnce, !ApiEnv.isProd, let v = DevHooks.env["CL_DEV_STORAGE_PROBLEM"] else { return nil }
        devForcedOnce = false
        switch v { case "locked": return .locked; case "corrupted": return .corrupted; default: return .readFailed("dev") }
        #else
        return nil
        #endif
    }

    /// A throwaway, empty engine for the (rare) moments the real database cannot be opened, so code that touches `Core.shared`
    /// before the gate (push wake, background task) never crashes. It is signed out and never started; the UI shows the
    /// problem screen instead of the app until the real engine is adopted.
    static func placeholderEngine() -> ClEngine {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("cl-storage-problem-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        var key = Data(count: 32)
        _ = key.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }
        guard let e = try? Core.makeEngine(dir: tmp, dbName: "placeholder.db", key: key) else { fatalError("Cannot open even an empty database") }
        return e
    }
}

struct StorageProblemScreen: View {
    let problem: StorageProblem
    let onRetry: () -> Void
    let onFresh: () -> Void
    @State private var confirming = false

    private var copy: (title: String, body: String, danger: Bool) {
        switch problem {
        case .locked: return ("Storage couldn\u{2019}t be unlocked", "Your encrypted data is still on this phone, but this phone\u{2019}s secure storage couldn\u{2019}t open it \u{2014} this happens after a phone reset, a restore onto a new phone, or a Keychain reset. Cipherline keeps no recovery key on a phone.", true)
        case .corrupted: return ("Local storage looks corrupted", "This phone\u{2019}s encrypted data file couldn\u{2019}t be read \u{2014} usually caused by an interrupted write or a storage problem. Nothing has been deleted yet.", true)
        case .readFailed: return ("Couldn\u{2019}t read your data on this phone", "Nothing was deleted. If the phone just restarted, unlock it once and try again \u{2014} that is usually all it takes.", false)
        }
    }

    var body: some View {
        let c = copy
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 18) {
                    ClIconView(icon: problem == .locked ? .shieldAlert : .warning, size: 28, color: Cl.Colors.flash)
                        .padding(16)
                        .background(Cl.Colors.flash.opacity(0.12), in: RoundedRectangle(cornerRadius: 18))
                        .overlay(RoundedRectangle(cornerRadius: 18).stroke(Cl.Colors.flash.opacity(0.3), lineWidth: 1))
                        .accessibilityHidden(true)
                    ClText(c.title, Cl.Roles.modalTitle, align: .center).accessibilityAddTraits(.isHeader)
                    ClText(c.body, Cl.Roles.body, tone: .secondary, align: .center)
                    VStack(spacing: 12) {
                        ClButton("Try again", fullWidth: true, action: onRetry)
                        if c.danger {
                            Rectangle().fill(Cl.Colors.border).frame(height: 1)
                            if !confirming {
                                ClText(problem == .locked
                                       ? "Can\u{2019}t unlock it? You can start fresh \u{2014} this phone\u{2019}s local data is erased and you sign in again (restore a backup afterward if you have one)."
                                       : "If trying again doesn\u{2019}t help you can start fresh \u{2014} this phone\u{2019}s local data is erased and you sign in again (restore a backup afterward if you have one).",
                                       Cl.Roles.caption, tone: .tertiary)
                                ClButton("Start fresh", variant: .ghost, fullWidth: true) { confirming = true }
                            } else {
                                ClText("This permanently erases the encrypted data on this phone. It can\u{2019}t be undone. Your other devices and your contacts are unaffected.", Cl.Roles.bodySm, tone: .careful)
                                ClButton("Erase & start fresh", variant: .danger, fullWidth: true, action: onFresh)
                                ClButton("Cancel", variant: .ghost, fullWidth: true) { confirming = false }
                            }
                        } else {
                            ClText("This phone can\u{2019}t continue without its data, so there is nothing to \u{201C}continue anyway\u{201D} into. Your stored data stays exactly as it is for next time.", Cl.Roles.caption, tone: .tertiary)
                        }
                    }
                    .padding(20)
                    .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: Cl.Radii.xl))
                    .overlay(RoundedRectangle(cornerRadius: Cl.Radii.xl).stroke(Cl.Colors.border, lineWidth: 1))
                }
                .padding(24)
                .frame(maxWidth: .infinity)
            }
        }
    }
}
