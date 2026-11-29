import Foundation
import Security
import SwiftUI

/// Phase 6: the native app replaces the React Native app under the same bundle id, so on first
/// launch it takes over RN's account (docs/MIGRATION.md). This file only LOCATES the RN files and
/// reads RN's Keychain items; parsing and the database work are in the Rust core (`rnImport*`).
/// RN's files are read, never modified. Nothing here logs a value.
enum RnMigration {
    private static let flagKey = "cl.rnmigration.done"
    private static let importedAtKey = "cl.rnmigration.importedAtMs"
    private static let cleanupAfterMs: Double = 7 * 24 * 3600 * 1000

    // expo-secure-store (SecureStoreModule.swift): generic password, service "app",
    // kSecAttrAccount = kSecAttrGeneric = Data(key.utf8), value = UTF-8 string.
    private static func secure(_ key: String) -> Data? {
        let enc = Data(key.utf8)
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "app", kSecAttrGeneric as String: enc, kSecAttrAccount as String: enc, kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess else { return nil }
        return out as? Data
    }

    private static func secureString(_ key: String) -> String? {
        secure(key).flatMap { String(data: $0, encoding: .utf8) }
    }

    private static func deleteSecure(_ key: String) {
        let enc = Data(key.utf8)
        SecItemDelete([kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "app", kSecAttrGeneric as String: enc, kSecAttrAccount as String: enc] as CFDictionary)
    }

    private static var paths: RnPathsFfi {
        let fm = FileManager.default
        let docs = fm.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let lib = fm.urls(for: .libraryDirectory, in: .userDomainMask)[0]
        return RnPathsFfi(mmkvDir: docs.appendingPathComponent("mmkv").path, dbDir: lib.path)
    }

    /// True when RN data may still need importing (cheap: flag + file checks, no keys).
    static func pending() -> Bool {
        if UserDefaults.standard.bool(forKey: flagKey) { return false }
        guard let uid = secureString("cl.session.userId") else { return false }
        return rnImportDetect(rnPaths: paths, userId: uid) != nil
    }

    /// Run (or resume) the import into the native database. Call BEFORE the engine opens it.
    /// `dbKey` is the native KeyVault key — never the RN key.
    static func runIfNeeded(dbPath: String, dbKey: Data) {
        let ud = UserDefaults.standard
        if ud.bool(forKey: flagKey) { maybeCleanup(dbPath: dbPath, dbKey: dbKey); return }
        guard let uid = secureString("cl.session.userId"), rnImportDetect(rnPaths: paths, userId: uid) != nil else { return }
        guard var masterB64 = secure("cl.master.v1"), let master = Data(base64Encoded: String(data: masterB64, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") else {
            ud.set(true, forKey: flagKey); return
        }
        masterB64.resetBytes(in: 0..<masterB64.count)
        let report = rnImportRun(
            masterKey: master,
            session: RnSessionFfi(userId: uid, deviceId: secureString("cl.session.deviceId"), accessToken: secureString("cl.session.accessToken") ?? "", refreshToken: secureString("cl.session.refreshToken") ?? ""),
            rnPaths: paths, nativeDbPath: dbPath, nativeDbKey: dbKey
        )
        NSLog("rn import: %@ identity=%d messages=%u channel=%u skipped=%u", report.outcome, report.identityImported ? 1 : 0, report.messages, report.channelMessages, report.skippedMessages)
        if report.outcome != "history_partial" {   // partial: retried on the next launch (the core gives up after three)
            ud.set(true, forKey: flagKey)
            if report.outcome == "imported" { ud.set(Date().timeIntervalSince1970 * 1000, forKey: importedAtKey) }
        }
    }

    /// A week after a finished import: RN's files (the core checks its own `done` marker and the
    /// user), then its Keychain items.
    private static func maybeCleanup(dbPath: String, dbKey: Data) {
        let ud = UserDefaults.standard
        let at = ud.double(forKey: importedAtKey)
        guard at > 0, Date().timeIntervalSince1970 * 1000 - at >= cleanupAfterMs else { return }
        defer { ud.removeObject(forKey: importedAtKey) }
        guard let uid = secureString("cl.session.userId") else { return }
        if rnImportCleanup(rnPaths: paths, userId: uid, nativeDbPath: dbPath, nativeDbKey: dbKey) > 0 {
            for k in ["cl.master.v1", "cl.session.accessToken", "cl.session.refreshToken", "cl.session.userId", "cl.session.deviceId"] { deleteSecure(k) }
        }
    }
}

/// Shown while the first-launch React Native import runs.
struct UpdatingView: View {
    // SOC-104 (blind): a plain or dry line every 3 s, from desktop's list minus the keyboard/mouse tips.
    private static let tips = ["Messages are encrypted before they leave this device.", "Type @ to mention someone.", "Safety numbers let you check you are talking to who you think you are.", "The Screen Lock hides everything until you enter your PIN.", "Encrypted backups can go to any folder you choose.", "You can message yourself. Search your own name.", "A reaction that did not go through turns red, with Retry and Remove.", "The padlock in a call tells you if anyone in it is not encrypted.", "We cannot read your messages. It saves us a lot of time.", "The bar below has no percentage. We would be guessing.", "We did consider a progress bar that lies. We did not.", "No ads were loaded during this wait.", "If this takes long enough, you can read all of these.", "The next line is not better.", "A watched app loads at exactly the same speed.", "Status: loading. Mood: professional.", "Still here. So are you.", "Fun fact: this is not a fun fact.", "Somewhere, a server is relaying something it cannot read.", "Nobody has ever been faster by refreshing."]
    @State private var tip = Int.random(in: 0..<20)
    private let tick = Timer.publish(every: 3, on: .main, in: .common).autoconnect()
    var body: some View {
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            VStack(spacing: 10) {
                ProgressView().tint(Cl.Colors.muted).padding(.bottom, 8)
                Text("Updating Cipherline…").font(.system(size: 17, weight: .semibold)).foregroundStyle(Cl.Colors.text)
                Text("Moving your chats and keys over. This only happens once.").font(.system(size: 13)).foregroundStyle(Cl.Colors.muted).multilineTextAlignment(.center)
                Text(Self.tips[tip % Self.tips.count]).font(.system(size: 12)).foregroundStyle(Cl.Colors.faint).multilineTextAlignment(.center).padding(.top, 20)
            }.padding(32).onReceive(tick) { _ in tip += 1 }
        }
    }
}
