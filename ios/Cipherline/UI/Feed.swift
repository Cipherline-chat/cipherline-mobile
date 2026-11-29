import Foundation

/// Desktop's grouping window (`CP:7574-7578`): same author within 30 minutes.
let groupWindow: TimeInterval = 30 * 60

enum FeedItem: Identifiable {
    case divider(label: String, key: String)
    case row(m: MessageFfi, header: Bool, run: Int)
    /// A hole in a channel's loaded history (desktop `HistoryGapRow`, variant `missing`).
    case gap(HistoryGapFfi)
    var id: String {
        switch self {
        case let .divider(_, key): return key
        case let .gap(g): return "gap:" + g.key
        case let .row(m, _, _): return m.id
        }
    }
}

private let iso: ISO8601DateFormatter = { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f }()
private let isoPlain = ISO8601DateFormatter()
func parseDate(_ s: String) -> Date {
    if let ms = fastIsoMs(s) { return Date(timeIntervalSince1970: Double(ms) / 1000) }
    return iso.date(from: s) ?? isoPlain.date(from: s) ?? Date(timeIntervalSince1970: 0)
}

private func systemish(_ m: MessageFfi) -> Bool { m.placeholder || m.kind == "system" || m.kind == "call_event" || m.kind == "call_key" }

/// Oldest-first messages → feed items, oldest first (date dividers, header vs grouped rows).
func buildFeed(_ messages: [MessageFfi], now: Date = Date(), gaps: [HistoryGapFfi] = []) -> [FeedItem] {
    var out: [FeedItem] = []
    // Only holes between two loaded stretches are drawn; the "load older" marker at the top is the pager's job.
    let gapAbove = Dictionary(gaps.filter(\.missing).map { ($0.beforeRowId, $0) }, uniquingKeysWith: { a, _ in a })
    var prev: MessageFfi?
    var prevDay: Date?
    let cal = Calendar.current
    // Consecutive "waiting on this channel's key" rows collapse into one (desktop keyMissingRuns).
    // Only placeholders can be part of a run, so a thread without any needs no pass through the core (scroll-perf: it marshalled one string per message on every rebuild).
    let runs: [UInt32] = messages.contains(where: { $0.placeholder }) ? keyMissingRuns(reasons: messages.map { $0.placeholder ? placeholderReason($0.contentJson) : "" }) : []
    // The calendar day of the last message as its [start, end) interval: the next message is almost always inside it (scroll-perf: one Calendar call per day, not per message).
    var dayStart = Date.distantFuture, dayEnd = Date.distantPast
    var curDay: Date?
    var prevT: Date?
    // Imported history is ordered as it arrived but dated by when it was sent on the source app, so the same day can come
    // round twice: a repeat divider is keyed by the message under it so no two feed items share an id (Android crashed on it, 776ee70d).
    var daysSeen = Set<Date>()
    for (idx, m) in messages.enumerated() {
        let run = idx < runs.count ? Int(runs[idx]) : 1
        if let g = gapAbove[m.id] { out.append(.gap(g)); prev = nil }
        if run == 0 { continue }
        // Imported history shows (groups, divides days by) the time it was sent on the source app (desktop displayTimeMs).
        let t = parseDate(m.shownAt)
        let day: Date
        if let c = curDay, t >= dayStart, t < dayEnd { day = c } else {
            day = cal.startOfDay(for: t)
            dayStart = day; dayEnd = cal.date(byAdding: .day, value: 1, to: day) ?? day
            curDay = day
        }
        if day != prevDay {
            let first = daysSeen.insert(day).inserted
            out.append(.divider(label: dayLabel(day, now: now), key: first ? "d:\(day.timeIntervalSince1970)" : "d:\(day.timeIntervalSince1970):\(m.id)"))
            prev = nil
        }
        var grouped = false
        if let p = prev, let pt = prevT, !systemish(p), !systemish(m), p.authorKey == m.authorKey, t.timeIntervalSince(pt) < groupWindow { grouped = true }
        out.append(.row(m: m, header: !grouped, run: run))
        prev = m
        prevT = t
        prevDay = day
    }
    return out
}

/// scroll-perf: `buildFeed` result kept while its inputs are equal. The thread's `feed` is read in `body` and again by every row's `onAppear`
/// (`item.id == feed.last?.id`), so as a plain computed property it rebuilt the WHOLE feed (a date parse per message) for every row that scrolled into
/// view. Array `==` is O(1) when both sides share storage, so an unchanged thread costs one comparison per read.
final class FeedMemo {
    private var messages: [MessageFfi] = []
    private var saved: Set<String> = []
    private var gaps: [HistoryGapFfi] = []
    private var out: [FeedItem] = []
    private var valid = false
    func feed(messages: [MessageFfi], saved: Set<String>, gaps: [HistoryGapFfi]) -> [FeedItem] {
        if valid, self.messages == messages, self.saved == saved, self.gaps == gaps { return out }
        let shown = saved.isEmpty ? messages : messages.map { m -> MessageFfi in
            guard saved.contains(m.id) else { return m }
            var o = m; o.saved = true; o.saveGlyph = !m.pinned; return o
        }
        out = buildFeed(shown, gaps: gaps).reversed()
        self.messages = messages; self.saved = saved; self.gaps = gaps; valid = true
        return out
    }
}

/// Desktop's divider labels (`CP:7238-7263`).
func dayLabel(_ day: Date, now: Date) -> String {
    let cal = Calendar.current
    let days = cal.dateComponents([.day], from: day, to: cal.startOfDay(for: now)).day ?? 0
    let f = DateFormatter()
    switch days {
    case 0: return "Today"
    case 1: return "Yesterday"
    case 2...6: f.setLocalizedDateFormatFromTemplate("EEEEMMMd")
    case 7..<365: f.setLocalizedDateFormatFromTemplate("MMMMd")
    default: f.dateStyle = .long
    }
    return f.string(from: day)
}

private let dateF: DateFormatter = { let f = DateFormatter(); f.dateStyle = .short; f.timeStyle = .none; return f }()

/// Desktop's header time: "Today at 3:45 PM" / "Yesterday at …" / numeric date + time.
func headerTime(_ s: String, now: Date = Date()) -> String {
    let d = parseDate(s)
    let cal = Calendar.current
    if cal.isDate(d, inSameDayAs: now) { return "Today at \(A11yClock.time(d))" }
    if let y = cal.date(byAdding: .day, value: -1, to: now), cal.isDate(d, inSameDayAs: y) { return "Yesterday at \(A11yClock.time(d))" }
    return "\(dateF.string(from: d)) \(A11yClock.time(d))"
}

/// Emoji-only messages get bigger type (desktop `CP:7961-7966`): 3× up to 3, 2× up to 5,
/// 1.5× up to 8. `Character` is a grapheme cluster, so a ZWJ family or a flag counts once.
func jumboScale(_ text: String) -> CGFloat {
    let chars = text.trimmingCharacters(in: .whitespacesAndNewlines).filter { !$0.isWhitespace }
    guard !chars.isEmpty else { return 1 }
    for c in chars {
        guard let first = c.unicodeScalars.first else { return 1 }
        let isEmoji = first.properties.isEmojiPresentation || (first.properties.isEmoji && c.unicodeScalars.count > 1 && !(first.isASCII))
        if !isEmoji { return 1 }
    }
    switch chars.count {
    case ...3: return 3
    case ...5: return 2
    case ...8: return 1.5
    default: return 1
    }
}
