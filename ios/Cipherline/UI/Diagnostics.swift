import SwiftUI
import UIKit

// Settings → Advanced: Help & feedback (Report a problem, automatic crash reports), Troubleshooting
// logs and About. Twin of android ui/Diagnostics.kt (notif-settings lane — written without a Mac, not
// built). WHAT A REPORT HOLDS (the same text is previewed, shared and uploaded — core diagnostics.rs):
// app version + build commit, iOS version, CPU type + core count, memory size; notification and storage
// switches as on/off values and choices only; up to 20 recent app errors with personal details removed;
// what the person typed with emails, links, ids and long codes replaced. NEVER: message content, keys,
// tokens, names, who talks to whom, files, contacts, IP address.

func deviceInfoForReport() -> DeviceInfoFfi {
    let sha = Bundle.main.object(forInfoDictionaryKey: "CLGitSha") as? String ?? "unknown"
    let v = ProcessInfo.processInfo.operatingSystemVersion
    return DeviceInfoFfi(
        platform: "ios",
        osVersion: "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)",
        appVersion: ApiEnv.appVersion,
        buildCommit: sha.range(of: "^[0-9a-f]{7,40}$", options: .regularExpression) != nil ? sha : "unknown",
        channel: ApiEnv.channel,
        arch: "arm64",
        cpuCores: UInt32(ProcessInfo.processInfo.activeProcessorCount),
        ramGb: Float(ProcessInfo.processInfo.physicalMemory) / 1_000_000_000
    )
}

struct HelpFeedbackCard: View {
    @State private var report = false
    @State private var auto = Core.shared.engine.diagAutoSendEnabled()
    var body: some View {
        SdCard(title: "Help & feedback") {
            SdRow(title: "Report a problem", icon: .bug, first: true) {
                ClButton("Report", size: .sm, icon: .send) { report = true }
            }
            SdRow(title: "Automatically send crash reports", info: "Sends the same privacy-scrubbed report you’d otherwise review first. At most 3 a day.", icon: .shieldCheck) {
                ClToggle(isOn: Binding(get: { auto }, set: { auto = $0; Core.shared.engine.diagSetAutoSend(on: $0) }))
            }
            BetaDiagnosticsRow()   // UI/BetaDiagnostics.swift: only while the server has the beta switched on
        }
        .sheet(isPresented: $report) { ClPopupHost { ReportProblemView { report = false } } }
    }
}

struct TroubleshootingCard: View {
    @ObservedObject private var core = Core.shared
    @State private var counts = diagDeliveryCounts()
    @State private var copied = false
    var body: some View {
        SdCard(title: "Troubleshooting logs") {
            SdRow("Connection", value: connectionRawLabel(String(core.engine.connectionRaw().split(separator: " ").first ?? "?")), icon: .signal, first: true)   // the REAL socket state (the rest of the app gets the judged one)
            SdRow(title: "This device’s ID", value: core.engine.deviceId() ?? "—", icon: .key) {
                ClButton("Copy", variant: .ghost, size: .sm) { UIPasteboard.general.string = core.engine.deviceId() }
            }
            if counts.isEmpty { ClText("No delivery failures recorded this session.", Cl.Roles.caption, tone: .tertiary).padding(.top, 10) }
            else {
                VStack(spacing: 4) { ForEach(counts, id: \.key) { c in HStack { ClText(c.key, Cl.Roles.monoSm, tone: .secondary); Spacer(); ClText(String(c.count), Cl.Roles.monoSm) } } }.padding(.top, 10)
                HStack(spacing: 8) {
                    ClButton(copied ? "Copied" : "Copy report", variant: .ghost, size: .sm, icon: .copy) { UIPasteboard.general.string = diagDeliveryReport(); copied = true }
                    ClButton("Clear", variant: .ghost, size: .sm, icon: .trash) { diagClearDelivery(); counts = []; copied = false }
                }.padding(.top, 12)
            }
        }
        .task { while !Task.isCancelled { counts = diagDeliveryCounts(); try? await Task.sleep(nanoseconds: 3_000_000_000) } }
    }
}

/// Settings > Advanced > Troubleshooting logs > "Last screen share" (ios-share-audio-2): what the most recent screen share did to the call's
/// sound and to the share's own sound, as numbers and fixed words (`ShareDiagRecord`). Release builds log nothing (ClLog.swift), so this is how a
/// real iPhone shows what happened: the broadcast extension's audio buffers (received / forwarded / dropped), the helper connection, the
/// mixed feed, audio-session interruptions and what recovered them, route changes, and whether the microphone and the engine stayed live.
/// No names, ids, addresses or audio. Copy puts the same lines on the clipboard.
struct LastShareCard: View {
    @State private var rec = ShareDiag.shared.record
    @State private var copied = false
    private var now: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
    var body: some View {
        SdCard(title: "Last screen share", info: "Numbers only: how the last screen share treated the call's sound and the share's sound. No names, no addresses, no audio. Stored on this phone until the next share.") {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(rec.rows(nowMs: now).enumerated()), id: \.offset) { _, row in
                    VStack(alignment: .leading, spacing: 1) {
                        ClText(row.label, Cl.Roles.caption, tone: .tertiary)
                        ClText(row.value, Cl.Roles.monoSm, tone: .secondary)
                    }
                    .accessibilityElement(children: .combine)
                }
                if !rec.timeline.isEmpty {
                    ClText("Timeline", Cl.Roles.caption, tone: .tertiary).padding(.top, 4)
                    ForEach(Array(rec.timeline.enumerated()), id: \.offset) { _, l in ClText(l, Cl.Roles.monoSm, tone: .secondary) }
                }
            }
            .padding(.top, 4)
            if rec.startedAtMs > 0 {
                HStack(spacing: 8) {
                    ClButton(copied ? "Copied" : "Copy report", variant: .ghost, size: .sm, icon: .copy) { UIPasteboard.general.string = rec.report(nowMs: now); copied = true }
                    ClButton("Clear", variant: .ghost, size: .sm, icon: .trash) { ShareDiag.shared.clear(); rec = ShareDiag.shared.record; copied = false }
                }.padding(.top, 12)
            }
        }
        .task { while !Task.isCancelled { rec = ShareDiag.shared.record; try? await Task.sleep(nanoseconds: 2_000_000_000) } }
    }
}

/// Settings > Advanced > Key diagnostics (twin of Android `KeyDiagnosticsCard`): why a message could not be decrypted,
/// how sends were protected, which channel keys are missing. Counts and opaque ids only; Copy hides the ids.
struct KeyDiagnosticsCard: View {
    @State private var lines: [String] = []
    @State private var copied = false
    var body: some View {
        SdCard(title: "Key diagnostics", info: "Why messages could not be decrypted, how this device’s messages were protected and which channel keys are missing. Counts and ids only, no message content. Ids are shown in full here; Copy hides them.") {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, l in ClText(l, Cl.Roles.monoSm, tone: .secondary) }
            }.padding(.top, 4)
            HStack {
                ClButton(copied ? "Copied" : "Copy", variant: .ghost, size: .sm, icon: .copy) {
                    // The core call takes the store lock (it can queue behind a history import): never on the main thread.
                    Task {
                        let text = await Task.detached { Core.shared.engine.keyDiagnosticsScrubbed().joined(separator: "\n") }.value
                        UIPasteboard.general.string = text; copied = true
                    }
                }
            }.padding(.top, 12)
        }
        .task {
            while !Task.isCancelled {
                lines = await Task.detached { Core.shared.engine.keyDiagnostics() }.value
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }
}

struct AboutCard: View {
    @Environment(\.openURL) private var openURL
    @State private var copied: String?
    @State private var licences = false
    @State private var whatsNew: WhatsNew.Notes?
    @State private var tapCount = 0
    @State private var tapAt: Int64 = 0
    @State private var devOn = Core.shared.engine.eggSeenCount(id: "dev-mode") > 0
    @State private var tapNote: String?
    private var commit: String { Bundle.main.object(forInfoDictionaryKey: "CLGitSha") as? String ?? "unknown" }
    var body: some View {
        SdCard(title: "About Cipherline") {
            SdRow(title: "App version", icon: .info, first: true) {
                // Egg (desktop VersionTapEgg): seven quick taps on the version chip turn on "Keys developer mode", which does nothing, and says so.
                HStack(spacing: 6) {
                    if devOn { ClText("dev mode", Cl.Roles.monoSm, tone: .accent).accessibilityLabel("Keys developer mode (purely cosmetic)") }
                    ClButton(copied == "v" ? "Copied" : ApiEnv.appVersion, variant: .ghost, size: .sm) {
                        UIPasteboard.general.string = "Cipherline v\(ApiEnv.appVersion) (\(commit))"; copied = "v"
                        let now = Int64(Date().timeIntervalSince1970 * 1000)
                        let r = eggVersionTap(prevCount: UInt32(tapCount), prevAtMs: tapAt, nowMs: now, devOn: devOn)
                        tapCount = Int(r.count); tapAt = now
                        if r.activate { _ = Core.shared.engine.eggClaim(id: "dev-mode", nowMs: now, maxTimes: nil, cooldownMs: nil); Eggs.found("dev-mode"); devOn = true }
                        tapNote = r.note
                        if r.note != nil { Task { try? await Task.sleep(nanoseconds: 2_600_000_000); tapNote = nil } }
                    }
                }
            }
            if let n = tapNote { ClText(n, Cl.Roles.monoSm, tone: .accent).padding(.horizontal, 16).padding(.vertical, 4) }
            if let marker = ApiEnv.stagingMarker {
                SdRow(title: "STAGING build", note: "Shares production accounts and data.", icon: .info) { ClText(marker, Cl.Roles.monoSm, tone: .accent) }
            }
            SdRow(title: "Source commit", icon: .hash) {
                ClButton(copied == "c" ? "Copied" : commit, variant: .ghost, size: .sm) { UIPasteboard.general.string = commit; copied = "c" }
            }
            SdRow(title: "Core", icon: .tool) { ClText(coreVersion(), Cl.Roles.monoSm, tone: .secondary) }
            SdRow(title: "What’s new", icon: .document) { ClButton("Open", variant: .ghost, size: .sm) { whatsNew = WhatsNew.load()[WhatsNew.current] ?? WhatsNew.Notes(version: WhatsNew.current, date: nil, items: []) } }
                .sheet(item: $whatsNew) { n in ClPopupHost { WhatsNewSheet(notes: n) { whatsNew = nil }.presentationDetents([.medium, .large]) } }
            SdRow(title: "Open-source licences", icon: .document) { ClButton("View", variant: .ghost, size: .sm) { licences = true } }
            SdRow(title: "Privacy Policy", icon: .lock) { ClButton("Open", variant: .ghost, size: .sm, icon: .external) { openURL(URL(string: "https://cipherline.chat/privacy")!) } }
            SdRow(title: "Terms of Service", icon: .document) { ClButton("Open", variant: .ghost, size: .sm, icon: .external) { openURL(URL(string: "https://cipherline.chat/terms")!) } }
        }
        .sheet(isPresented: $licences) { ClPopupHost { LicencesView { licences = false } } }
    }
}

/// `licenses.txt` (scripts/gen-licenses.py): one `name<TAB>version<TAB>licence` per line.
struct LicencesView: View {
    var onClose: () -> Void
    @State private var query = ""
    private let all: [(String, String, String)] = {
        guard let u = Bundle.main.url(forResource: "licenses", withExtension: "txt"), let t = try? String(contentsOf: u) else { return [] }
        return t.split(separator: "\n").compactMap { l in let p = l.split(separator: "\t", omittingEmptySubsequences: false).map(String.init); return p.count >= 3 ? (p[0], p[1], p[2]) : nil }
    }()
    var body: some View {
        let shown = all.filter { query.isEmpty || $0.0.localizedCaseInsensitiveContains(query) || $0.2.localizedCaseInsensitiveContains(query) }
        VStack(spacing: 0) {
            ClTopBar(title: "Open-source licences", subtitle: "\(all.count) libraries", onBack: onClose) { EmptyView() }
            ClInput(text: $query, placeholder: "Search libraries or licences").padding(.horizontal, 14).padding(.bottom, 8)
            if shown.isEmpty { ClText(all.isEmpty ? "The licence list isn’t included in this build." : "Nothing matches.", Cl.Roles.caption, tone: .tertiary).padding(16); Spacer() }
            else {
                List(shown, id: \.0) { l in
                    HStack { VStack(alignment: .leading) { ClText(l.0, Cl.Roles.bodyStrong).lineLimit(1); ClText(l.1, Cl.Roles.monoSm, tone: .tertiary) }; Spacer(); ClText(l.2, Cl.Roles.caption, tone: .secondary).multilineTextAlignment(.trailing) }
                        .listRowBackground(Color.clear)
                }.listStyle(.plain)
            }
        }.background(Cl.Colors.abyss.ignoresSafeArea())
    }
}

struct ReportProblemView: View {
    var onClose: () -> Void
    var crash: CrashFfi? = nil
    var trigger = "manual"
    /// Preselected category (the call's "Report call quality…": call_audio, or screen_share while sharing).
    var initialCategory: String? = nil
    @State private var category: String?
    @State private var description = ""
    @State private var email = ""
    @State private var report: String?
    @State private var raw = false
    @State private var phase = "edit"
    @State private var failure: String?
    @State private var reference: String?
    private let categories = diagCategories()

    private var emailOK: Bool { email.isEmpty || diagValidReplyEmail(email: email) }

    var body: some View {
        content.onAppear { if category == nil, let c = initialCategory { category = c } }
    }
    @ViewBuilder private var content: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Report a problem", subtitle: category.flatMap { c in categories.first { $0.id == c }?.title } ?? "What kind of problem?",
                     onBack: { if category != nil && phase == "edit" { category = nil } else { onClose() } }) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if phase == "sent" {
                        SdCard(title: nil) {
                            ClText("Report sent", Cl.Roles.modalTitle)
                            ClText("Thank you. This report is linked to your account on our server so we can follow up.", Cl.Roles.body, tone: .secondary).padding(.top, 6)
                            if let r = reference { ClText("Reference \(r) — give this to support if they ask.", Cl.Roles.monoSm, tone: .accent).padding(.top, 10) }
                        }
                        ClButton("Done", fullWidth: true) { onClose() }
                    } else if category == nil {
                        SdCard(title: nil) {
                            ForEach(Array(categories.enumerated()), id: \.element.id) { i, c in
                                Button { category = c.id } label: { SdRow(title: c.title, icon: .help, first: i == 0) { ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint) } }.buttonStyle(.plain)
                            }
                        }
                    } else {
                        ClText("Tell us what happened", Cl.Roles.bodyStrong)
                        TextEditor(text: Binding(get: { description }, set: { description = String($0.prefix(4000)) }))
                            .frame(minHeight: 120).scrollContentBackground(.hidden).padding(8)
                            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
                        ClText("\(description.count) / 4000", Cl.Roles.caption, tone: .tertiary)
                        ClInput(text: $email, label: "Email for a reply (optional)", placeholder: "you@example.com", helper: "Only used so support can answer you. It’s sent separately from the diagnostics.", error: emailOK ? nil : "That doesn’t look like an email address.")
                        SdCard(title: "What’s in this report") {
                            ForEach(collected(), id: \.self) { l in HStack(alignment: .top, spacing: 8) { ClIconView(icon: .check, size: 14, color: Cl.Colors.lume); ClText(l, Cl.Roles.bodySm, tone: .secondary) }.padding(.top, 4) }
                            ClText("Never included: message content, keys or tokens, names, who you talk to, files or contacts.", Cl.Roles.caption, tone: .careful).padding(.top, 10)
                            ClButton(raw ? "Hide the exact report" : "Show the exact report", variant: .ghost, size: .sm) { raw.toggle() }.padding(.top, 10)
                            if raw { ScrollView { ClText(report ?? "Building…", Cl.Roles.monoSm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading) }.frame(maxHeight: 320).padding(12).background(Cl.Colors.abyss, in: RoundedRectangle(cornerRadius: 12)) }
                        }
                        if let f = failure { ClText(f, Cl.Roles.bodySm, tone: .careful) }
                        ClButton(phase == "sending" ? "Sending…" : "Send report", enabled: report != nil && emailOK && phase == "edit", fullWidth: true, icon: .send) { send() }
                        if let b = report, phase == "edit" { ShareLink(item: b, subject: Text("Cipherline diagnostics")) { ClText("Share as a file", Cl.Roles.bodyStrong, tone: .accent) } }
                    }
                }.padding(14)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .onAppear { if category == nil, crash != nil { category = "crash" } }
        .task(id: "\(category ?? "")\(description)\(email)\(emailOK)") {
            guard let c = category else { return }
            try? await Task.sleep(nanoseconds: 250_000_000)
            report = try? Core.shared.engine.diagBuildReport(input: ReportInputFfi(perf: [], category: c, description: description, replyEmail: emailOK ? email : "", trigger: trigger, device: deviceInfoForReport(), crash: crash))
        }
    }

    private func collected() -> [String] {
        var l = ["App version and build, iOS version, CPU type, core count and memory size",
                 "Notification and storage settings as on/off values and choices only — never your keywords, names or chats",
                 "Up to 20 recent app errors (failed sends and similar), with personal details removed"]
        if crash != nil || category == "crash" { l.append("The crash: the error name, a short message and the code locations, with personal details removed") }
        l.append("What you write above, with emails, links, ids and long codes replaced")
        return l
    }

    private func send() {
        guard let b = report else { return }
        phase = "sending"; failure = nil
        Task {
            let r = await Core.shared.engine.diagSendReport(body: b)
            if r.ok { reference = r.reference; phase = "sent"; if let c = crash { CrashCapture.clear(); Core.shared.engine.diagNoteCrashSent(crash: c) } } else { failure = r.message; phase = "edit" }
        }
    }
}
