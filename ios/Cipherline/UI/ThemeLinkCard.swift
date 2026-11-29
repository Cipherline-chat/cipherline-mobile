import SwiftUI

/// The card under a message that carries a theme link (desktop ThemeLinkEmbed; twin of Android ui/ThemeLinkCard.kt).
/// Decided on this device from the link itself: no fetch, no server, no link preview. A crafted link can only produce a
/// valid theme — colours exactly as the sender picked them (the core's validator; no readability guard since desktop
/// 7a3af7486) — or the "can't be read" card. Never applied automatically: Preview (memory only, the safe-preview bar with its
/// countdown), Save, Save and use (also through the safe preview: Keep to use it).
struct ThemeLinkCard: View {
    let url: String
    @ObservedObject private var themes = AppThemes.shared
    @State private var parsed: ThemeLinkFfi?
    @State private var status: (ok: Bool, text: String)?

    var body: some View {
        let p = parsed ?? ThemeLinkCard.parse(url)
        Group {
            if p.kind == "ok", let def = p.def, let theme = p.theme { card(p, def, theme) } else if p.kind != "none" { unreadable }
        }
        .onAppear { if parsed == nil { parsed = ThemeLinkCard.parse(url) } }
    }

    /// The core parse is pure; cards cache theirs per URL (spec §8).
    private static var cache: [String: ThemeLinkFfi] = [:]
    static func parse(_ url: String) -> ThemeLinkFfi {
        if let p = cache[url] { return p }
        if cache.count > 64 { cache.removeAll() }
        let p = themeParseLink(url: url)
        cache[url] = p
        return p
    }

    private var unreadable: some View {
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        return HStack(spacing: 10) {
            ClIconView(icon: .link, size: 18, color: Cl.Colors.faint)
            VStack(alignment: .leading, spacing: 1) {
                ClText("Theme link can\u{2019}t be read", Cl.Roles.rowTitle)
                ClText("It may be cut off or damaged. Ask for the link again.", Cl.Roles.caption, tone: .secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .frame(maxWidth: 360, alignment: .leading)
        .background(Cl.Colors.surface, in: shape)
        .overlay(shape.strokeBorder(Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: .combine)
    }

    private func card(_ p: ThemeLinkFfi, _ def: ThemeDefFfi, _ theme: ThemePaletteFfi) -> some View {
        let saved = themes.savedEntry(for: def)
        let inUse = saved != nil && saved?.id == themes.activeCustomId
        let previewing = themes.preview?.def.map { themeSameLook(a: $0, b: def) } ?? false
        let b = ThemeCopy.cardButtons(saved: saved != nil, inUse: inUse, previewing: previewing, full: themes.full)
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                ClIconView(icon: .eye, size: 13, color: Cl.Colors.lumeUi)
                ClText("Cipherline theme", Cl.Roles.sectionHeader, tone: .accent, uppercase: true)
            }
            .accessibilityElement(children: .combine)
            HStack(spacing: 8) {
                ClText(def.name, Cl.Roles.rowTitle).frame(maxWidth: .infinity, alignment: .leading)
                ClText(ThemeCopy.cardMeta(base: def.base, glow: def.glow), Cl.Roles.caption, tone: .tertiary)
            }
            .accessibilityElement(children: .combine)
            ThemePreviewArt(theme: theme, label: "Preview of the theme \(def.name)")
            HStack(spacing: 6) {
                ForEach([0, 1, 2, 3, 5, 7], id: \.self) { k in
                    Circle().fill(Color(themeHex: def.colors[k])).frame(width: 20, height: 20).overlay(Circle().strokeBorder(Cl.Colors.border, lineWidth: 1))
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Theme colours")
            if let status { ClText(status.text, Cl.Roles.caption, tone: status.ok ? .accent : .careful).fixedSize(horizontal: false, vertical: true) }
            HStack(spacing: 6) {
                ClButton(b.preview, variant: .ghost, size: .sm, enabled: b.previewEnabled, fullWidth: true) { themes.startPreview(def, libraryId: saved?.id) }
                ClButton(b.save, variant: .ghost, size: .sm, enabled: b.saveEnabled, fullWidth: true) {
                    switch themes.save(def) {
                    case let .success(t): status = (true, ThemeCopy.cardSaved(name: t.def.name))
                    case let .failure(e): status = (false, ThemeCopy.cardError(full: e.isFull, loading: e.isLoading))
                    }
                }
            }
            ClButton(b.use, size: .sm, enabled: b.useEnabled, fullWidth: true) {
                let was = saved != nil
                switch themes.saveAndTry(def) {
                case let .success(t): status = (true, ThemeCopy.cardUsing(name: t.def.name, wasSaved: was))
                case let .failure(e): status = (false, ThemeCopy.cardError(full: e.isFull, loading: e.isLoading))
                }
            }
        }
        .padding(12)
        .frame(maxWidth: 360, alignment: .leading)
        .background(Cl.Colors.deep, in: shape)
        .overlay(shape.strokeBorder(Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
    }
}

extension AppThemes.SaveError {
    var isFull: Bool { if case .full = self { return true }; return false }
    var isLoading: Bool { if case .loading = self { return true }; return false }
}

/// Theme links opened from OUTSIDE the app (universal link `https://cipherline.chat/theme#…`, `cipherline://theme#…`) or
/// tapped inside a message: parked here (memory only, never persisted) until signed in, then shown as the import page
/// "from a link" (AppRoot). Nothing is saved or applied by opening.
final class ThemeLinks: ObservableObject {
    static let shared = ThemeLinks()
    struct Pending: Identifiable, Equatable { let id = UUID(); let code: String }
    @Published var pending: Pending?

    /// True when `url` was a theme link (consumed). An unreadable one still opens the page, which shows the error.
    @discardableResult
    func open(_ url: String) -> Bool {
        guard themeIsOpenedUrl(url: url) || themeIsLink(url: url) else { return false }
        let fragment = url.firstIndex(of: "#").map { String(url[url.index(after: $0)...]) } ?? ""
        let code = themeCodeFromOpenedUrl(url: url) ?? (fragment.removingPercentEncoding ?? fragment)
        pending = Pending(code: code.isEmpty ? url : code)
        return true
    }
}
