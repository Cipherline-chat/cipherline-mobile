import Foundation
import MetricKit
import SwiftUI
import UIKit

// ios-crash-capture: crash capture + the "Cipherline closed unexpectedly" prompt. Twin of android `CrashReporter` + `CrashPromptHost`
// (ui/Diagnostics.kt). The pure mapping and the note store are in CrashNote.swift (logic-tested); this file is the OS glue.
// WRITTEN WITHOUT A DEVICE: MetricKit only delivers on a real install after a real crash (the simulator never produces diagnostics).

extension Notification.Name {
    /// A crash note was written (MetricKit delivers a moment AFTER launch, when the prompt host may already have looked).
    static let clCrashNoteAdded = Notification.Name("cl.crash.note.added")
}

/// Everything here runs before (or independently of) the database: no engine, no Keychain, no UI.
final class CrashCapture: NSObject, MXMetricManagerSubscriber {
    static let shared = CrashCapture()

    /// `<Application Support>/crash` (the directory StorageGuard.excludeFromBackup and a sign-out / account switch already know).
    static let dir: URL = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("crash", isDirectory: true)

    private var installed = false

    /// Call once, as early as possible (`CipherlineApp.init`): MetricKit must be subscribed during launch to receive the previous run's diagnostics.
    func install() {
        guard !installed else { return }
        installed = true
        let dir = Self.dir
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        // Rust panics: the hook writes the panic's file:line and message; MetricKit then reports the trap that followed.
        diagInstallPanicHook(path: CrashNoteStore.rustPath(in: dir))
        // Objective-C exceptions (UIKit / Foundation). The handler is a C function pointer: no captures, one synchronous small write, then it
        // returns and iOS goes on to terminate the process. No signal handlers are installed (unsafe in-process work); MetricKit covers signals.
        NSSetUncaughtExceptionHandler { e in CrashCapture.writeException(e) }
        MXMetricManager.shared.add(self)
    }

    private static func writeException(_ e: NSException) {
        let frames = e.callStackSymbols.prefix(CrashDiagnosticMapper.maxFrames).map { CrashDiagnosticMapper.frame(fromSymbolLine: $0) }
        let note = CrashNote(errorName: String(("NSException:" + CrashDiagnosticMapper.sanitize(e.name.rawValue, max: 60)).prefix(CrashDiagnosticMapper.maxName)),
                             message: String((e.reason ?? "").prefix(CrashDiagnosticMapper.maxMessage)),
                             stack: frames,
                             occurredAt: CrashDiagnosticMapper.iso(Date()))
        CrashNoteStore.write(note, .inproc, in: dir)
    }

    // MARK: MXMetricManagerSubscriber

    /// iOS 15+ delivers diagnostics right after the launch that follows a crash (iOS 14: once a day). Called on an arbitrary queue.
    func didReceive(_ payloads: [MXDiagnosticPayload]) {
        var added = false
        for p in payloads {
            for d in p.crashDiagnostics ?? [] {
                guard let n = CrashDiagnosticMapper.note(fromMetricKitJSON: d.jsonRepresentation(), occurredAt: p.timeStampEnd) else { continue }
                CrashNoteStore.addNative(n, in: Self.dir)
                added = true
            }
            // Hang diagnostics (MXHangDiagnostic) are deliberately NOT turned into crash reports: a hang is not a close, and the Android
            // equivalent (the performance log) is a separate, manual category.
        }
        if added { DispatchQueue.main.async { NotificationCenter.default.post(name: .clCrashNoteAdded, object: nil) } }
    }

    // MARK: the pending note as the core's input

    static func pending() -> CrashFfi? {
        guard let n = CrashNoteStore.pending(in: dir) else { return nil }
        return CrashFfi(errorName: n.errorName, message: n.message, stack: n.stack, occurredAt: n.occurredAt)
    }

    static func clear() { CrashNoteStore.clear(in: dir) }
}

/// "Cipherline closed unexpectedly. Send a crash report?" — a floating card, not a modal, so it never stands between someone and the chat
/// they reopened the app for. With "Automatically send crash reports" on it sends quietly instead (capped at 3 a day and deduplicated by
/// the core: `diagMayAutoSend`). Mounted while signed in (Android: `CrashPromptHost` in MainActivity).
struct CrashPromptHost: View {
    @State private var crash: CrashFfi?
    @State private var review = false
    @State private var autoNote: String?
    @State private var busy = false

    var body: some View {
        VStack {
            Spacer()
            if let note = autoNote {
                CrashCard(title: note, detail: nil, onReview: nil, onDismiss: { autoNote = nil })
                    .task(id: note) { try? await Task.sleep(nanoseconds: 5_000_000_000); autoNote = nil }
            } else if crash != nil {
                CrashCard(title: "Cipherline closed unexpectedly",
                          detail: "Send a crash report so we can fix it? You’ll see exactly what’s in it first — no messages, files or names.",
                          onReview: { review = true },
                          onDismiss: { CrashCapture.clear(); crash = nil })
            }
        }
        .padding(.horizontal, 14).padding(.bottom, 96)
        .allowsHitTesting(crash != nil || autoNote != nil)
        .onChange(of: crash != nil || autoNote != nil) { if $0 { ReviewPrompt.noteError() } }   // rate-the-app: a crash-recovery card blocks the ask this session
        .task { await handlePending() }
        .onReceive(NotificationCenter.default.publisher(for: .clCrashNoteAdded)) { _ in Task { await handlePending() } }
        .sheet(isPresented: $review) {
            if let c = crash {
                ClPopupHost { ReportProblemView(onClose: { review = false; if CrashCapture.pending() == nil { crash = nil } }, crash: c, trigger: "crash_prompt") }
            }
        }
    }

    @MainActor private func handlePending() async {
        guard !busy, crash == nil, let c = CrashCapture.pending() else { return }
        busy = true; defer { busy = false }
        guard Core.shared.engine.isSignedIn() else { return }
        let engine = Core.shared.engine
        let allowed = await Task.detached { engine.diagMayAutoSend(crash: c) }.value
        guard allowed else { crash = c; return }
        // Quiet send: the same scrubbed body the review would have shown.
        let ok: Bool = await {
            guard let body = try? await Task.detached(operation: { try engine.diagBuildReport(input: ReportInputFfi(perf: [], category: "crash", description: "", replyEmail: "", trigger: "auto_crash", device: deviceInfoForReport(), crash: c)) }).value else { return false }
            return await engine.diagSendReport(body: body).ok
        }()
        if ok {
            CrashCapture.clear(); engine.diagNoteCrashSent(crash: c)
            autoNote = "Cipherline closed unexpectedly last time. A crash report was sent."
        } else {
            crash = c   // could not send (offline / rejected): ask instead of dropping it
        }
    }
}

private struct CrashCard: View {
    let title: String
    let detail: String?
    let onReview: (() -> Void)?
    let onDismiss: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                ClIconView(icon: .bug, size: 20, color: Cl.Colors.flash)
                ClText(title, Cl.Roles.bodyStrong).frame(maxWidth: .infinity, alignment: .leading)
            }
            if let b = detail { ClText(b, Cl.Roles.bodySm, tone: .secondary) }
            HStack(spacing: 8) {
                ClButton(onReview == nil ? "Dismiss" : "Not now", variant: .ghost, size: .sm) { onDismiss() }
                if let r = onReview { ClButton("Review & send", size: .sm) { r() } }
            }
        }
        .padding(16)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
    }
}
