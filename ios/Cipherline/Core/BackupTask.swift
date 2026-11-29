import BackgroundTasks
import Foundation
import Security

/// Encrypted backups, iOS side (mirror of Android `core/BackupWorker.kt`).
///
/// The user picks a folder with the Files picker (an iCloud Drive folder works the same — that is the
/// "iCloud Drive" destination); we keep a security-scoped bookmark to it. The core only ever sees a
/// LOCAL staging file: a run copies `<name>.enc` out of the folder, lets the core skip / update it in
/// place, and swaps the result back in with `replaceItemAt` (atomic). The passphrase lives in the
/// Keychain (this device only) and is never part of a backup.
enum BackupConfig {
    private static let d = UserDefaults.standard
    static var bookmark: Data? { get { d.data(forKey: "cl.backup.bookmark") } set { d.set(newValue, forKey: "cl.backup.bookmark") } }
    static var folderName: String? { get { d.string(forKey: "cl.backup.folderName") } set { d.set(newValue, forKey: "cl.backup.folderName") } }
    static var fileBase: String {
        get {
            if let s = d.string(forKey: "cl.backup.base") { return s }
            // security-3 L-19: the device's host name is usually the owner's name ("Dawsons-iPhone"), and this file name is visible to
            // whoever holds the backup folder (iCloud Drive, a cloud provider). A destination that was already set up under the old
            // default keeps its name (so it keeps finding its file); a new one gets a generic name with a random suffix. Persisted
            // either way, so the name never changes behind the person's back.
            let s = BackupNaming.base(stored: nil, destinationAlreadySetUp: bookmark != nil, hostSlug: UIDeviceName.slug, random: UUID().uuidString)
            d.set(s, forKey: "cl.backup.base")
            return s
        }
        set { d.set(newValue, forKey: "cl.backup.base") }
    }
    static var fileName: String { fileBase + ".enc" }
    /// Desktop `BackupCfg.includeAttachments` (default on) and `maxAttachmentBytes` (default 25 MiB, 0 = no limit).
    static var includeAttachments: Bool { get { d.object(forKey: "cl.backup.att") as? Bool ?? true } set { d.set(newValue, forKey: "cl.backup.att") } }
    static var maxAttachmentMB: Int { get { d.object(forKey: "cl.backup.attMax") as? Int ?? 25 } set { d.set(newValue, forKey: "cl.backup.attMax") } }
    static var enabled: Bool { get { d.bool(forKey: "cl.backup.enabled") } set { d.set(newValue, forKey: "cl.backup.enabled") } }
    static var lastOk: Date? { get { d.object(forKey: "cl.backup.lastOk") as? Date } set { d.set(newValue, forKey: "cl.backup.lastOk") } }
    static var lastError: String? { get { d.string(forKey: "cl.backup.lastError") } set { d.set(newValue, forKey: "cl.backup.lastError") } }
    static var lastBytes: Int64 { get { Int64(d.integer(forKey: "cl.backup.lastBytes")) } set { d.set(Int(newValue), forKey: "cl.backup.lastBytes") } }
    static var lastRecords: Int { get { d.integer(forKey: "cl.backup.lastRecords") } set { d.set(newValue, forKey: "cl.backup.lastRecords") } }
    static var lastSkipped: Bool { get { d.bool(forKey: "cl.backup.lastSkipped") } set { d.set(newValue, forKey: "cl.backup.lastSkipped") } }
    /// The rollback floor: the sealed (generation, createdAt) this device last wrote here.
    static var floor: (generation: UInt64, createdAt: String)? {
        guard let at = d.string(forKey: "cl.backup.floorAt") else { return nil }
        return (UInt64(d.integer(forKey: "cl.backup.floorGen")), at)
    }
    static func setFloor(_ g: UInt64, _ at: String) { d.set(Int(g), forKey: "cl.backup.floorGen"); d.set(at, forKey: "cl.backup.floorAt") }
}

private enum UIDeviceName {
    static var slug: String {
        let n = ProcessInfo.processInfo.hostName.lowercased().map { $0.isLetter || $0.isNumber ? $0 : "-" }
        let s = String(n).split(separator: "-").joined(separator: "-")
        return s.isEmpty ? "iphone" : s
    }
}

enum BackupPass {
    private static let service = "chat.cipherline.backup"
    private static let account = "passphrase-v1"
    private static var base: [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account] }
    static var has: Bool { load() != nil }
    static func load() -> String? {
        var q = base; q[kSecReturnData as String] = true
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }
    @discardableResult static func save(_ pass: String) -> Bool {
        forget()
        var q = base
        q[kSecValueData as String] = Data(pass.utf8)
        // After first unlock, this device only: a background run can read it, iCloud Keychain never does.
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }
    static func forget() { SecItemDelete(base as CFDictionary) }
}

struct BackupFailure: Error { let kind: String; let message: String }

enum BackupRunner {
    /// The folder, resolved from its bookmark. Caller must balance with `stopAccessing`.
    private static func folder() throws -> URL {
        guard let data = BackupConfig.bookmark else { throw BackupFailure(kind: "folder", message: "Choose a backup folder first.") }
        var stale = false
        let url = try URL(resolvingBookmarkData: data, options: [], relativeTo: nil, bookmarkDataIsStale: &stale)
        if stale, let fresh = try? url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil) { BackupConfig.bookmark = fresh }
        return url
    }

    static func saveFolder(_ url: URL) throws {
        let ok = url.startAccessingSecurityScopedResource()
        defer { if ok { url.stopAccessingSecurityScopedResource() } }
        BackupConfig.bookmark = try url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil)
        BackupConfig.folderName = url.lastPathComponent
    }

    static var staging: URL {
        let u = FileManager.default.temporaryDirectory.appendingPathComponent("backup", isDirectory: true)
        try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
        return u
    }

    static func cleanStaging() { try? FileManager.default.removeItem(at: staging) }

    /// Back up now. Records the outcome either way.
    @discardableResult static func run() async throws -> BackupRunFfi {
        do {
            guard let pass = BackupPass.load() else { throw BackupFailure(kind: "passphrase", message: "Set a backup passphrase first.") }
            let dir = try folder()
            guard dir.startAccessingSecurityScopedResource() else { throw BackupFailure(kind: "folder", message: "Cipherline can no longer reach the backup folder. Choose it again.") }
            defer { dir.stopAccessingSecurityScopedResource() }
            let fm = FileManager.default
            let target = dir.appendingPathComponent(BackupConfig.fileName)
            let stage = staging.appendingPathComponent("stage.enc")
            try? fm.removeItem(at: stage)
            defer { try? fm.removeItem(at: stage) }
            if fm.fileExists(atPath: target.path) {
                // Files in iCloud Drive may be placeholders: ask for the bytes first.
                try? fm.startDownloadingUbiquitousItem(at: target)
                var coordErr: NSError?
                var copyErr: Error?
                NSFileCoordinator().coordinate(readingItemAt: target, options: [], error: &coordErr) { url in
                    do { try fm.copyItem(at: url, to: stage) } catch { copyErr = error }
                }
                if let e = coordErr ?? copyErr { throw e }
            }
            let out: BackupRunFfi
            do { out = try await Core.shared.engine.backupRun(path: stage.path, passphrase: pass, includeAttachments: BackupConfig.includeAttachments, maxAttachmentBytes: UInt64(BackupConfig.maxAttachmentMB) * 1024 * 1024) }
            catch { let m = errorText(error); throw BackupFailure(kind: backupErrorKind(message: m), message: m) }
            if !out.skipped {
                let tmp = dir.appendingPathComponent(BackupConfig.fileName + ".new")
                try? fm.removeItem(at: tmp)
                try fm.copyItem(at: stage, to: tmp)
                let written = (try? fm.attributesOfItem(atPath: tmp.path)[.size] as? Int64) ?? -1
                let want = (try? fm.attributesOfItem(atPath: stage.path)[.size] as? Int64) ?? -2
                guard written == want else { try? fm.removeItem(at: tmp); throw BackupFailure(kind: "io", message: "The backup file did not finish writing. The previous backup is untouched.") }
                if fm.fileExists(atPath: target.path) { _ = try fm.replaceItemAt(target, withItemAt: tmp) } else { try fm.moveItem(at: tmp, to: target) }
            }
            let bytes = (try? fm.attributesOfItem(atPath: stage.path)[.size] as? Int64) ?? Int64(out.bytes)
            BackupConfig.lastOk = Date(); BackupConfig.lastError = nil
            BackupConfig.lastBytes = out.skipped ? Int64(out.bytes) : bytes
            BackupConfig.lastRecords = Int(out.records); BackupConfig.lastSkipped = out.skipped
            BackupConfig.setFloor(out.generation, out.createdAt)
            return out
        } catch let e as BackupFailure {
            BackupConfig.lastError = e.message; throw e
        } catch {
            BackupConfig.lastError = errorText(error); throw BackupFailure(kind: "io", message: errorText(error))
        }
    }
}

/// Best-effort schedule: iOS decides when a `BGProcessingTask` runs (typically overnight, charging, on
/// Wi-Fi) — the settings copy says so. Backup now is the sure way. Registered once at launch.
enum BackupTask {
    static let id = "chat.cipherline.backup.periodic"

    static func register() {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: id, using: nil) { task in
            guard let task = task as? BGProcessingTask else { return }
            schedule()
            let work = Task {
                // 0xdead10cc: the whole run is a database window; every connection is closed before the task completes.
                await DbSuspension.window("backup") {
                    if BackupConfig.enabled, Core.shared.engine.isSignedIn() { _ = try? await BackupRunner.run() }
                }
                task.setTaskCompleted(success: true)
            }
            task.expirationHandler = { work.cancel() }
        }
    }

    static func schedule() {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: id)
        guard BackupConfig.enabled, BackupConfig.bookmark != nil, BackupPass.has else { return }
        let req = BGProcessingTaskRequest(identifier: id)
        req.requiresNetworkConnectivity = false
        req.requiresExternalPower = false
        req.earliestBeginDate = Date(timeIntervalSinceNow: 24 * 3600)
        try? BGTaskScheduler.shared.submit(req)
    }
}
