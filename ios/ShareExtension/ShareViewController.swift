import Intents
import LocalAuthentication
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// share-redo: Cipherline's Share Extension. The whole share happens HERE, inside the app you share from (Photos, Safari, Files…):
/// pick any chats / channels, send, and the sheet closes back to that app. It opens the account database the app shares with it
/// (App Group container, like the Notification Service Extension) in the core's lean mode, queues through the normal E2EE send paths
/// with a hold for this process, and transmits from here (`shareTransmit`). What it cannot finish (big files, offline, time) is
/// released to the app's outbox. Before it ends it closes every database connection (ios-dead10cc).
final class ShareViewController: UIViewController {
    private let model = ShareModel(inExtension: true)
    private var host: UIHostingController<ShareSheetView>?
    private var engine: ClEngine?
    private var closing = false

    override func viewDidLoad() {
        super.viewDidLoad()
        Cl.registerFonts()
        let h = UIHostingController(rootView: ShareSheetView(m: model))
        addChild(h)
        h.view.frame = view.bounds
        h.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        h.view.backgroundColor = .clear
        view.addSubview(h.view)
        h.didMove(toParent: self)
        host = h
        applyAppearance()
        model.preselect = (extensionContext?.intent as? INSendMessageIntent)?.conversationIdentifier
        model.onFinish = { [weak self] in self?.close(open: nil) }
        model.onOpen = { [weak self] id in self?.close(open: id ?? "") }
        model.onUnlock = { [weak self] in self?.unlock() }
        ShareStore.sweepStale()
        let inputs = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        Task { await loadItems(inputs) }
        Task.detached(priority: .userInitiated) { [weak self] in
            let (gate, engine) = ShareViewController.openEngine()
            await MainActor.run { self?.opened(gate, engine) }
        }
    }

    private func applyAppearance() {
        let light = ClTheme.palette.lightAppearance
        overrideUserInterfaceStyle = light ? .light : .dark
        view.backgroundColor = ClTheme.palette.abyssUI
    }

    // MARK: what was shared

    private func loadItems(_ inputs: [NSExtensionItem]) async {
        guard let batch = ShareStore.newBatch() else { model.setContent(items: [], text: nil); model.gate = .storage; return }
        model.batch = batch
        var items: [ShareItem] = []
        var texts: [String] = []
        var subject: String?
        for item in inputs {
            if subject == nil, let s = item.attributedContentText?.string, !s.isEmpty { subject = s }
            for p in item.attachments ?? [] {
                if p.hasItemConformingToTypeIdentifier(UTType.url.identifier) && !p.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                    if let u = try? await p.loadItem(forTypeIdentifier: UTType.url.identifier) as? URL { texts.append(u.absoluteString) }
                } else if p.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) && !p.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                    if let t = try? await p.loadItem(forTypeIdentifier: UTType.plainText.identifier) as? String { texts.append(t) }
                } else if let type = Self.fileType(p), let it = await Self.load(p, type, into: batch) {
                    items.append(it)
                }
            }
        }
        let text = ShareCopy.sharedText(texts.isEmpty ? nil : texts.joined(separator: "\n"), subject: items.isEmpty ? subject : nil)
        model.setContent(items: items, text: text)
        if items.isEmpty && (text ?? "").isEmpty { model.gate = .nothing }
        if engine != nil { model.recheckLimit(); model.reload() }
    }

    private static func fileType(_ p: NSItemProvider) -> String? {
        for t in [UTType.movie, .image] where p.hasItemConformingToTypeIdentifier(t.identifier) {
            return p.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: t) == true } ?? t.identifier
        }
        return p.registeredTypeIdentifiers.first { UTType($0)?.conforms(to: .data) == true } ?? (p.hasItemConformingToTypeIdentifier(UTType.data.identifier) ? UTType.data.identifier : nil)
    }

    /// The provider's file, copied into the App Group batch (the provider deletes its own copy when the callback returns).
    private static func load(_ p: NSItemProvider, _ type: String, into batch: URL) async -> ShareItem? {
        await withCheckedContinuation { k in
            p.loadFileRepresentation(forTypeIdentifier: type) { url, _ in
                guard let url else { return k.resume(returning: nil) }
                k.resume(returning: ShareItem.adopt(url, into: batch, move: false))
            }
        }
    }

    // MARK: the database

    nonisolated private static func openEngine() -> (ShareModel.Gate, ClEngine?) {
        guard SharedStore.sharedDatabaseExists(), let dir = SharedStore.sharedDir else { return (.signedOut, nil) }
        guard case .found(var key) = KeyVault.read() else { return (.storage, nil) }
        defer { key.resetBytes(in: 0..<key.count) }
        let media = FileManager.default.temporaryDirectory.appendingPathComponent("cl-share-media", isDirectory: true)
        try? FileManager.default.createDirectory(at: media, withIntermediateDirectories: true)
        guard let e = try? ClEngine.openLean(settings: EngineSettings(
            dbPath: dir.appendingPathComponent(SharedStore.dbName).path, dbKey: key,
            apiBaseUrl: ApiEnv.base, wsUrl: ApiEnv.ws, appVersion: ApiEnv.appVersion, platform: "ios",
            deviceName: "iPhone", attestSecret: ApiEnv.attestSecret, extraRootsPem: ApiEnv.devRoots,
            mediaDir: media.path, resolveOverrides: ApiEnv.devRoots == nil ? [] : ApiEnv.mediaOverrides)) else { return (.storage, nil) }
        guard e.isSignedIn() else { return (.signedOut, e) }
        if e.deviceAwaitsApproval() { return (.setup, e) }
        // The app's Screen Lock (UI/ScreenLock.swift): an unreadable lock state locks (fail closed, L-5).
        let raw: String?
        do { raw = try e.settingChecked(key: "screenlock.settings") } catch { return (.locked(biometric: false), e) }
        if let raw {
            guard let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] else { return (.locked(biometric: false), e) }
            if (j["enabled"] as? Bool ?? false) && j["verifier"] is [String: Any] {
                return (.locked(biometric: (j["biometric"] as? Bool ?? false) && biometricUsable(e)), e)
            }
        }
        return (.ready, e)
    }

    /// Face ID / Touch ID can unlock only when it is on in Cipherline AND the phone's enrolment is the one it was turned on with
    /// (the app turns the switch off when biometrics change; here it just falls back to "open Cipherline").
    nonisolated private static func biometricUsable(_ e: ClEngine) -> Bool {
        let ctx = LAContext()
        var err: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err) else { return false }
        guard let now = ctx.evaluatedPolicyDomainState?.base64EncodedString(), let saved = e.setting(key: "screenlock.biometric_domain") else { return false }
        return now == saved
    }

    private func opened(_ gate: ShareModel.Gate, _ e: ClEngine?) {
        engine = e
        if let e {
            ClTheme.show(ClTheme.resolve(e.themeActivePalette(systemDark: traitCollection.userInterfaceStyle != .light, systemMoreContrast: UIAccessibility.isDarkerSystemColorsEnabled)))
            applyAppearance()
            e.setListener(listener: ProgressListener(model: model))
        }
        // Nothing usable was shared, or its copy could not be made: that state stands.
        if model.gate == .nothing || model.gate == .storage { model.engine = e; return }
        switch gate {
        case .ready: if let e { model.ready(e) }
        case .locked(let bio): model.engine = e; model.gate = gate; if bio { unlock() }
        default: model.gate = gate
        }
    }

    private func unlock() {
        guard let e = engine else { return }
        let ctx = LAContext()
        ctx.localizedCancelTitle = "Cancel"
        ctx.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: "Unlock Cipherline to share") { ok, _ in
            DispatchQueue.main.async { if ok { self.model.ready(e) } }
        }
    }

    // MARK: closing

    /// `open`: nil = back to the app you shared from; "" = open Cipherline; an id = open Cipherline at that chat.
    private func close(open: String?) {
        guard !closing else { return }
        closing = true
        model.teardown()
        let url: URL? = open.map { id in id.isEmpty ? URL(string: "cipherline://open") : ShareStore.openURL(conversationId: id) } ?? nil
        let box = EngineBox(engine)
        engine = nil
        Task.detached(priority: .userInitiated) {
            if let e = box.engine {
                await e.nseFinish(maxMs: 1_500)
                CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(SharedStore.didWriteNote as CFString), nil, nil, true)
                _ = e.suspendDb(waitMs: 1_500)
            }
            box.engine = nil
            try? FileManager.default.removeItem(at: FileManager.default.temporaryDirectory.appendingPathComponent("cl-share-media", isDirectory: true))
            await MainActor.run {
                if let url { self.openHostApp(url) }
                self.extensionContext?.completeRequest(returningItems: nil)
            }
        }
    }

    /// An extension cannot call `UIApplication.open`; the responder chain reaches it. Only ever from an explicit button.
    private func openHostApp(_ url: URL) {
        var r: UIResponder? = self
        while let cur = r {
            if let app = cur as? UIApplication { app.open(url, options: [:], completionHandler: nil); return }
            r = cur.next
        }
    }
}

/// Holds the engine so it is released on a thread of our choosing (its drop stops the runtime and closes the database).
private final class EngineBox: @unchecked Sendable { var engine: ClEngine?; init(_ e: ClEngine?) { engine = e } }

/// Upload progress for the sending rows (the core's media events).
private final class ProgressListener: EngineListener {
    weak var model: ShareModel?
    init(model: ShareModel) { self.model = model }
    func onEvent(event: EngineEventFfi) {
        if case let .media(messageId, _, _, progress) = event {
            DispatchQueue.main.async { [weak model] in model?.progress(messageId: messageId, progress) }
        }
    }
}
