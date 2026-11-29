import SwiftUI
import PhotosUI

/// Bulk emoji upload (server emojis and My Emojis), twin of Android BulkEmoji.kt. Each picture goes through the SAME single-upload rules
/// (`prepare` = the existing validation / processing, `commit` = the existing upload); this adds the batch: names defaulted and kept unique
/// (core `bulkEmojiName`), one picture at a time with its own status, a throttled item waiting its turn (`bulkEmojiRetryDelayMs`), a full
/// server stopping the batch (`bulkEmojiFailureKind`), any other failure staying on its own row. The caller applies `bulkEmojiPlan` first.
struct BulkEmojiSheet: View {
    enum RowState: Equatable {
        case checking, ready, uploading, waiting(Int), done
        case failed(String, retryable: Bool)
        case skipped(String)
    }
    struct Row: Identifiable {
        let id = UUID()
        var name: String
        var data: Data
        var bytes: Data?
        var state: RowState = .checking
    }

    let pictures: [Data]
    let existingNames: [String]
    let sanitize: (String) -> String
    let prepare: (Data) throws -> Data
    let commit: (String, Data) async throws -> Void
    let onClose: (Int) -> Void
    /// What the pictures become ("emoji" or "sticker"): the title and the button say it.
    var noun = "emoji"

    @State private var rows: [Row] = []
    @State private var running = false
    @State private var started = false
    @State private var added = 0
    @State private var task: Task<Void, Never>?

    private var toSend: [Int] { rows.indices.filter { rows[$0].state == .ready || isRetryable(rows[$0].state) } }
    private func isRetryable(_ s: RowState) -> Bool { if case .failed(_, true) = s { return true }; return false }
    private var checking: Bool { rows.contains { $0.state == .checking } }
    private var finished: Bool { started && !running }

    private func problem(_ i: Int) -> String? {
        let r = rows[i]
        guard r.state == .ready || isRetryable(r.state) else { return nil }
        if !(2...32).contains(r.name.count) { return "2 to 32 characters: lowercase letters, numbers and underscores." }
        if existingNames.contains(r.name) { return "Already used here." }
        if rows.enumerated().contains(where: { $0.offset != i && $0.element.name == r.name && [.ready, .done, .uploading].contains($0.element.state) }) { return "Two pictures have this name." }
        return nil
    }
    private var anyProblem: Bool { toSend.contains { problem($0) != nil } }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText(finished ? "\(noun.capitalized)s added" : "Add \(rows.count) \(noun)s", Cl.Roles.modalTitle)
            ClText(summary, Cl.Roles.bodySm, tone: .secondary).accessibilityAddTraits(.updatesFrequently)
            ScrollView {
                VStack(spacing: 8) {
                    ForEach(rows.indices, id: \.self) { i in rowView(i) }
                }
            }.frame(maxHeight: 380)
            HStack(spacing: 10) {
                if running { ClButton("Stop", variant: .ghost, size: .sm) { task?.cancel(); running = false } }
                else if finished {
                    let n = rows.filter { isRetryable($0.state) }.count
                    if n > 0 { ClButton("Retry \(n)", variant: .ghost, size: .sm, enabled: !anyProblem) { start() } }
                    ClButton("Done", size: .sm) { onClose(added) }
                } else {
                    ClButton("Cancel", variant: .ghost, size: .sm) { onClose(0) }
                    ClButton("Add \(toSend.count) \(noun)\(toSend.count == 1 ? "" : "s")", size: .sm, enabled: !toSend.isEmpty && !checking && !anyProblem) { start() }
                }
            }
        }
        .padding(18)
        .interactiveDismissDisabled(running)
        .task { await load() }
    }

    private var summary: String {
        if finished { return "Added \(added) of \(rows.count)." + (rows.contains { if case .failed = $0.state { return true }; if case .skipped = $0.state { return true }; return false } ? " Check the ones marked below." : "") }
        if running { return "Adding \(added) of \(rows.count)…" }
        if checking { return "Checking your pictures…" }
        return "Rename any of them first. Each picture is checked on its own, so one that doesn’t work won’t stop the rest."
    }

    @ViewBuilder private func rowView(_ i: Int) -> some View {
        let r = rows[i]
        HStack(spacing: 10) {
            Group {
                if let b = r.bytes, let ui = UIImage(data: b) { Image(uiImage: ui).resizable().scaledToFill() }
                else { ClIconView(icon: .dsSmile, size: 20, color: Cl.Colors.faint) }
            }
            .frame(width: 40, height: 40).background(Cl.Colors.surface).clipShape(RoundedRectangle(cornerRadius: 8))
            VStack(alignment: .leading, spacing: 2) {
                if !running && !finished && r.state == .ready {
                    ClInput(text: Binding(get: { rows[i].name }, set: { rows[i].name = sanitize($0) }), error: problem(i))
                } else { ClText(":\(r.name):", Cl.Roles.rowTitle, lines: 1) }
                switch r.state {
                case .checking: ClText("Checking…", Cl.Roles.caption, tone: .tertiary)
                case .ready: if running || finished { ClText("Ready", Cl.Roles.caption, tone: .tertiary) }
                case .uploading: ClText("Uploading…", Cl.Roles.caption, tone: .secondary)
                case .waiting(let s): ClText("The server asked us to slow down. Trying again in \(s)s…", Cl.Roles.caption, tone: .secondary)
                case .done: ClText("Added", Cl.Roles.caption, tone: .accent)
                case .failed(let why, _): ClText(why, Cl.Roles.caption, tone: .careful)
                case .skipped(let why): ClText("Not added. \(why)", Cl.Roles.caption, tone: .careful)
                }
            }
            Spacer(minLength: 0)
        }
    }

    private func load() async {
        guard rows.isEmpty else { return }
        var taken = existingNames
        rows = pictures.map { d in
            let n = bulkEmojiName(fileName: "emoji", taken: taken); taken.append(n)
            return Row(name: n, data: d)
        }
        for i in rows.indices {
            let d = rows[i].data
            do { rows[i].bytes = try await Task.detached { try prepare(d) }.value; rows[i].state = .ready }
            catch { rows[i].state = .failed(errorText(error), retryable: false) }
        }
    }

    private func start() {
        started = true; running = true
        task = Task {
            var stopWhy: String?
            for i in rows.indices where rows[i].state == .ready || isRetryable(rows[i].state) {
                if let why = stopWhy { rows[i].state = .skipped(why); continue }
                guard let bytes = rows[i].bytes else { continue }
                rows[i].state = .uploading
                var attempt: UInt32 = 0
                while true {
                    do { try await commit(rows[i].name, bytes); rows[i].state = .done; added += 1; break }
                    catch is CancellationError { rows[i].state = .ready; return }
                    catch {
                        let msg = errorText(error)
                        switch bulkEmojiFailureKind(message: msg) {
                        case "rate_limited":
                            guard let ms = bulkEmojiRetryDelayMs(attempt: attempt) else { rows[i].state = .failed("The server is busy right now. Try this one again in a minute.", retryable: true); break }
                            attempt += 1
                            var left = Int((ms + 999) / 1000)
                            while left > 0 { rows[i].state = .waiting(left); try? await Task.sleep(nanoseconds: 1_000_000_000); if Task.isCancelled { rows[i].state = .ready; return }; left -= 1 }
                            rows[i].state = .uploading
                            continue
                        case "server_full": rows[i].state = .failed(msg, retryable: false); stopWhy = msg
                        default: rows[i].state = .failed(msg, retryable: false)
                        }
                        break
                    }
                }
            }
            running = false
        }
    }
}

/// A plain-words failure for `prepare` closures.
struct BulkEmojiFailure: LocalizedError { let errorDescription: String? }

/// The emoji picker's "Add" tile flow (desktop's picker has one for My Emojis; the server one is the owner's addition, shown only to people
/// who may manage that server's emojis). `serverId == nil` = My Emojis. Pictures go through the bulk sheet (one picture works too).
struct EmojiAddFlow: ViewModifier {
    let serverId: String?
    @Binding var show: Bool
    let onDone: () -> Void
    @State private var photos: [PhotosPickerItem] = []
    @State private var bulk: [Data]?
    @State private var names: [String] = []
    @State private var notice: String?
    private var engine: ClEngine { Core.shared.engine }

    private func existing() -> [String] {
        if let serverId { return (engine.serverEmojis(serverId: serverId) ?? []).map { $0.name } }
        return engine.myEmojis().map { $0.name }
    }

    func body(content: Content) -> some View {
        content
            .photosPicker(isPresented: $show, selection: $photos, matching: .images)
            .onChange(of: photos) { items in
                guard !items.isEmpty else { return }
                photos = []
                Task {
                    var datas: [Data] = []
                    for it in items { if let d = try? await it.loadTransferable(type: Data.self) { datas.append(d) } }
                    guard !datas.isEmpty else { notice = "Pick a picture: PNG, JPG, GIF, WebP or similar."; return }
                    let have = existing()
                    let room = serverId != nil ? 1000 - have.count : PersonalEmojis.libraryMax - have.count
                    let plan = bulkEmojiPlan(picked: UInt32(datas.count), remaining: UInt32(max(0, room)), server: serverId != nil)
                    notice = plan.message
                    if plan.accept > 0 { names = have; bulk = Array(datas.prefix(Int(plan.accept))) }
                }
            }
            .alert("Emojis", isPresented: Binding(get: { notice != nil }, set: { if !$0 { notice = nil } })) { Button("OK", role: .cancel) { notice = nil } } message: { Text(notice ?? "") }
            .sheet(isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } })) { ClPopupHost {
                if let pics = bulk {
                    if let serverId {
                        BulkEmojiSheet(pictures: pics, existingNames: names, sanitize: { srvSanitizeEmojiName(raw: $0) },
                            prepare: { d in if let p = srvEmojiCheck(bytes: d, name: "emoji", taken: []) { throw BulkEmojiFailure(errorDescription: p) }; return d },
                            commit: { n, b in try await engine.srvEmojiUpload(serverId: serverId, name: n, bytes: cleanImageBytes(bytes: b)) },
                            onClose: { _ in bulk = nil; onDone() })
                    } else {
                        BulkEmojiSheet(pictures: pics, existingNames: names, sanitize: { PersonalEmojis.sanitizeName($0) },
                            prepare: { d in try PersonalEmojis.process(d, crop: true).bytes },
                            commit: { n, b in _ = try engine.addMyEmoji(name: n, bytes: b) },
                            onClose: { _ in bulk = nil; onDone() })
                    }
                }
            } }
    }
}
