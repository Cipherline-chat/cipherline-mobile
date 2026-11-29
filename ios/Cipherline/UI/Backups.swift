import SwiftUI
import UniformTypeIdentifiers

/// Settings → Storage → Backups (desktop BackupSection, local-folder destination) — same copy and
/// flow as Android `ui/Backups.kt`. One encrypted `<name>.enc` in a folder picked in the Files app
/// (an iCloud Drive folder is the "iCloud Drive" destination); Back up now; a best-effort schedule;
/// restore from any backup file, including a desktop one saved to Google Drive (the Files picker opens
/// it straight from Drive).
struct BackupsCardView: View {
    @State private var tick = 0
    @State private var running = false
    @State private var pickFolder = false
    @State private var showPass = false
    @State private var showRestore = false
    @State private var confirmForget = false
    @State private var folderError: String?

    private func ago(_ d: Date) -> String { let now = Date(); return now.timeIntervalSince(d) < 5 ? "just now" : RelativeDateTimeFormatter().localizedString(for: min(d, now), relativeTo: now) }

    var body: some View {
        let _ = tick
        let hasFolder = BackupConfig.bookmark != nil
        let hasPass = BackupPass.has
        let ready = hasFolder && hasPass
        let lastErr = BackupConfig.lastError
        SdCard(title: "Backups", info: "One encrypted file, readable only with your backup passphrase. The desktop app can restore it too.") {
            SdRow(title: lastErr != nil ? "Last backup failed" : "Last backup",
                  value: lastErr != nil ? nil : BackupConfig.lastOk.map { "\(ago($0)) · \(ByteCountFormatter.string(fromByteCount: BackupConfig.lastBytes, countStyle: .file)) · \(BackupConfig.lastRecords) records" + (BackupConfig.lastSkipped ? " · nothing had changed" : "") } ?? "No backup yet.",
                  note: lastErr, noteTone: .flash,
                  icon: lastErr != nil ? .warning : .backup, tone: lastErr != nil ? .flash : .lume, first: true) { EmptyView() }
            SdRow(title: "Backup folder",
                  value: hasFolder ? "\(BackupConfig.folderName ?? "Chosen folder") · \(BackupConfig.fileName)" : "Not chosen",
                  icon: .folder) {
                ClButton(hasFolder ? "Change" : "Choose", variant: .ghost, size: .sm) { pickFolder = true }
            }
            SdRow(title: "Backup passphrase",
                  value: hasPass ? "Saved in this iPhone’s Keychain" : "Not set", info: "If you forget it, no one — including us — can open your backups. A few unrelated words work well.",
                  icon: .key) { ClButton(hasPass ? "Change" : "Set", variant: .ghost, size: .sm) { showPass = true } }
            SdRow(title: "Include attachments", icon: .attach) {
                ClToggle(isOn: Binding(get: { BackupConfig.includeAttachments }, set: { BackupConfig.includeAttachments = $0; tick += 1 }))
            }
            if BackupConfig.includeAttachments {
                SdRow(title: "Largest attachment", icon: .file) {
                    ClSelect(value: BackupConfig.maxAttachmentMB, onChange: { BackupConfig.maxAttachmentMB = $0; tick += 1 },
                             options: [5, 10, 25, 100, 0].map { SdOption(value: $0, label: $0 == 0 ? "No limit" : "\($0) MB") }, label: "Largest attachment")
                }
            }
            SdRow(title: "Back up now", note: ready ? nil : "Choose a folder and set a passphrase first.", icon: .upload, enabled: ready) {
                ClButton("Back up", size: .sm, enabled: ready && !running, loading: running) {
                    running = true
                    Task { _ = try? await BackupRunner.run(); running = false; tick += 1 }
                }
            }
            SdRow(title: "Back up automatically", value: "About once a day", info: "iOS decides when, usually overnight while charging. Back up now is the sure way.", icon: .clock, enabled: ready) {
                ClToggle(isOn: Binding(get: { BackupConfig.enabled && ready }, set: { BackupConfig.enabled = $0; BackupTask.schedule(); tick += 1 }), enabled: ready)
            }
            SdRow(title: "Restore from a backup file", info: "A .enc file from this phone or the desktop app (including its Google Drive copy). History is merged in; nothing is deleted.", icon: .download) {
                ClButton("Restore", variant: .ghost, size: .sm) { showRestore = true }
            }
            if hasPass {
                SdRow(title: "Forget passphrase", info: "Stops automatic backups on this phone. Existing backup files are kept.", icon: .trash, tone: .flash) {
                    ClButton("Forget", variant: .danger, size: .sm) { confirmForget = true }
                }
            }
        }
        .fileImporter(isPresented: $pickFolder, allowedContentTypes: [.folder]) { r in
            if case .success(let url) = r { do { try BackupRunner.saveFolder(url); BackupTask.schedule() } catch { BackupConfig.lastError = errorText(error) }; tick += 1 }
        }
        .sheet(isPresented: $showPass, onDismiss: { BackupTask.schedule(); tick += 1 }) { ClPopupHost { BackupPassphraseSheet { showPass = false }.presentationDetents([.large]) } }
        .sheet(isPresented: $showRestore, onDismiss: { tick += 1 }) { ClPopupHost { BackupRestoreSheet { showRestore = false }.presentationDetents([.large]) } }
        .confirmationDialog("Forget the backup passphrase?", isPresented: $confirmForget, titleVisibility: .visible) {
            Button("Forget passphrase", role: .destructive) { BackupPass.forget(); BackupConfig.enabled = false; BackupTask.schedule(); tick += 1 }
            Button("Cancel", role: .cancel) {}
        } message: { Text("This phone will stop backing up automatically until you set a passphrase again. Files already in your backup folder stay as they are, and still need this passphrase to open.") }
    }
}

struct BackupPassphraseSheet: View {
    let onDone: () -> Void
    @State private var pass = ""
    @State private var again = ""
    @State private var problem: String?
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ClText("Backup passphrase", Cl.Roles.modalTitle)
                ClText("This encrypts your backup file. Anyone who gets the file can try guesses offline, so use a few unrelated words. Cipherline can’t recover it — if you forget it, the backups can’t be opened.", Cl.Roles.body, tone: .secondary)
                ClInput(text: Binding(get: { pass }, set: { pass = $0; problem = nil }), label: "Passphrase", error: problem, secure: true)
                ClInput(text: $again, label: "Type it again", error: !again.isEmpty && again != pass ? "These don’t match." : nil, secure: true)
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, fullWidth: true, action: onDone)
                    ClButton("Save", enabled: !pass.isEmpty && pass == again, fullWidth: true) {
                        let words = [Core.shared.me].compactMap { $0 }
                        let msg = backupPassphraseProblem(passphrase: pass, saved: BackupPass.load(), accountWords: words)
                        if !msg.isEmpty { problem = msg } else if BackupPass.save(pass) { onDone() } else { problem = "Couldn’t save the passphrase in the Keychain." }
                    }
                }
            }.padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}

struct BackupRestoreSheet: View {
    let onDone: () -> Void
    private enum Step { case pick, passphrase, stale, working, done }
    @State private var step = Step.pick
    @State private var pickFile = false
    @State private var staged: URL?
    @State private var fileName: String?
    @State private var pass = ""
    @State private var error: String?
    @State private var info: BackupInfoFfi?
    @State private var result: BackupRestoredFfi?

    private func stage(_ url: URL) {
        let ok = url.startAccessingSecurityScopedResource()
        defer { if ok { url.stopAccessingSecurityScopedResource() } }
        do {
            let dest = BackupRunner.staging.appendingPathComponent("restore.enc")
            try? FileManager.default.removeItem(at: dest)
            try FileManager.default.copyItem(at: url, to: dest)
            staged = dest; fileName = url.lastPathComponent; step = .passphrase; error = nil
        } catch { self.error = "Couldn’t read that file." }
    }

    private func run(skipStale: Bool) {
        guard let f = staged else { return }
        error = nil; step = .working
        Task {
            do {
                let i = try await Core.shared.engine.backupOpen(path: f.path, passphrase: pass)
                info = i
                if !i.sameAccount { step = .passphrase; error = "This backup belongs to a different account — refusing to restore."; return }
                if !skipStale, let fl = BackupConfig.floor, !i.createdAt.isEmpty,
                   !backupStaleReason(floorGeneration: fl.generation, floorCreatedAt: fl.createdAt, generation: i.generation, createdAt: i.createdAt).isEmpty {
                    step = .stale; return
                }
                result = try await Core.shared.engine.backupRestore(path: f.path, passphrase: pass)
                step = .done
            } catch { step = .passphrase; self.error = errorText(error) }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                switch step {
                case .pick:
                    ClText("Restore from a backup", Cl.Roles.modalTitle)
                    ClText("Choose a Cipherline backup file (.enc) — one this phone made, or one from the desktop app. A copy the desktop saved to Google Drive shows up in the Files picker under Drive. Your history is merged into this phone; nothing here is deleted.", Cl.Roles.body, tone: .secondary)
                    if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                    HStack(spacing: 10) {
                        ClButton("Cancel", variant: .ghost, fullWidth: true, action: onDone)
                        ClButton("Choose file", fullWidth: true, icon: .folder) { pickFile = true }
                    }
                case .passphrase:
                    ClText("Enter the backup passphrase", Cl.Roles.modalTitle)
                    ClText(fileName ?? "Backup file", Cl.Roles.caption, tone: .tertiary, lines: 1)
                    ClInput(text: Binding(get: { pass }, set: { pass = $0; error = nil }), label: "Passphrase", error: error, secure: true)
                    HStack(spacing: 10) {
                        ClButton("Other file", variant: .ghost, fullWidth: true) { error = nil; pass = ""; step = .pick }
                        ClButton("Restore", enabled: !pass.isEmpty, fullWidth: true) { run(skipStale: false) }
                    }
                case .stale:
                    ClText("This backup looks older", Cl.Roles.modalTitle)
                    ClText("It was made \(info?.createdAt.prefix(10).description ?? "earlier"), before the last backup this phone saved to that folder. That is expected if you went back to an earlier copy on purpose. Restoring only adds messages this phone is missing.", Cl.Roles.body, tone: .secondary)
                    HStack(spacing: 10) {
                        ClButton("Cancel", variant: .ghost, fullWidth: true, action: onDone)
                        ClButton("Restore anyway", fullWidth: true) { run(skipStale: true) }
                    }
                case .working:
                    ClText("Restoring…", Cl.Roles.modalTitle)
                    ClText("Decrypting and merging your history. This can take a minute for a large backup.", Cl.Roles.body, tone: .secondary)
                    ClButton("Restoring…", enabled: false, loading: true, fullWidth: true) {}
                case .done:
                    ClText("Backup restored", Cl.Roles.modalTitle)
                    if let r = result {
                        ClText("\(r.messages) message\(r.messages == 1 ? "" : "s") restored across \(r.conversations) chat\(r.conversations == 1 ? "" : "s")." + (r.duplicates > 0 ? " \(r.duplicates) were already on this phone." : "") + (r.blobsApplied > 0 ? " \(r.blobsApplied) GIF, emoji or file\(r.blobsApplied == 1 ? "" : "s") restored." : "") + (r.settingsApplied > 0 ? " \(r.settingsApplied) settings restored." : ""), Cl.Roles.body, tone: .secondary)
                        if r.blobRecordsNotApplied > 0 {
                            ClText("\(r.blobRecordsNotApplied) GIF, emoji or file record\(r.blobRecordsNotApplied == 1 ? "" : "s") in the backup couldn’t be restored (damaged, or already on this phone under another key).", Cl.Roles.caption, tone: .tertiary)
                        }
                    }
                    ClButton("Done", fullWidth: true, action: onDone)
                }
            }.padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .fileImporter(isPresented: $pickFile, allowedContentTypes: [.data]) { r in
            if case .success(let url) = r { stage(url) }
        }
        .onDisappear { BackupRunner.cleanStaging() }
    }
}

/// First sign-in on a phone with no history: restore from a backup file, or start fresh.
struct BackupOfferSheet: View {
    let onDone: () -> Void
    @State private var restore = false
    private func dismiss() { Core.shared.engine.dismissBackupOffer(); onDone() }
    var body: some View {
        if restore {
            BackupRestoreSheet { dismiss() }
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    ClText("Restore from a backup?", Cl.Roles.modalTitle)
                    ClText("This phone has no messages yet. If you saved an encrypted backup file — from this app or the desktop app — you can bring your history back now. You’ll need your backup passphrase.", Cl.Roles.body, tone: .secondary)
                    HStack(spacing: 10) {
                        ClButton("Not now", variant: .ghost, fullWidth: true) { dismiss() }
                        ClButton("Choose file", fullWidth: true, icon: .folder) { restore = true }
                    }
                    ClText("You can do this later in Settings → Storage → Backups.", Cl.Roles.caption, tone: .tertiary)
                }.padding(20)
            }
            .background(Cl.Colors.deep.ignoresSafeArea())
        }
    }
}
