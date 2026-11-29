import SwiftUI
import UIKit
import UniformTypeIdentifiers

// Settings → Appearance → Theme (desktop ThemePicker + CustomThemes + CustomThemeEditor + CustomThemeShareDialog +
// CustomThemeImportDialog), spec docs/specs/app-themes.md §5. Every rule comes from the core (uniffi `theme*` functions);
// twin of Android ui/ThemeSettings.kt (same wording, same behaviour).

private struct IdBox: Identifiable { let id: String }
private struct Knob: Identifiable { let id: Int }

/// The Theme card at the top of Appearance.
struct ThemeCard: View {
    @ObservedObject private var themes = AppThemes.shared
    @State private var prefs = themePreferences()
    @State private var actions: StoredThemeFfi?
    @State private var deleting: StoredThemeFfi?
    @State private var sharing: ThemeDefFfi?
    @State private var width: CGFloat = 0

    var body: some View {
        let pref = themes.choice?.pref ?? "dark"
        let lib = themes.library
        let activeId = themes.activeCustomId
        SdCard(title: "Theme") {
            VStack(alignment: .leading, spacing: 12) {
                // Safe preview (owner 2026-11-26): a tap PREVIEWS a theme; the bar (its own window, fixed colours) says Keep / Revert
                // with a ~15 s countdown. Leaving the Theme screen while previewing goes back to the previous theme.
                ClText(ThemeCopy.cardIntro, Cl.Roles.caption, tone: .secondary)
                    .fixedSize(horizontal: false, vertical: true)
                TileGrid(count: prefs.count, columns: ThemeCopy.columns(width: Double(width))) { i in
                    let p = prefs[i]
                    ThemeTile(label: p.label, desc: themes.preview?.builtinPref == p.id ? "Previewing" : p.description, selected: pref == p.id,
                              action: { themes.previewBuiltin(p.id, label: p.label) }) {
                        if p.id == "system" {
                            ZStack { ThemeMini(theme: themeBuiltin(id: "light")); ThemeMini(theme: themeBuiltin(id: "dark"), rightHalf: true) }
                        } else { ThemeMini(theme: themeBuiltin(id: p.id)) }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Theme")
                HStack(alignment: .center, spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        ClText("Your themes", Cl.Roles.rowTitle).accessibilityAddTraits(.isHeader)
                        ClText("Make your own from a few colours. They are saved in your encrypted backups and follow you to your other devices.", Cl.Roles.caption, tone: .secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    ClButton("Import", variant: .ghost, size: .sm, enabled: themes.loaded && !themes.full, icon: .download) { openImport() }
                }
                .padding(.top, 8)
                TileGrid(count: lib.count + 1, columns: ThemeCopy.columns(width: Double(width))) { i in
                    if i == lib.count {
                        ThemeTile(label: "Create theme", desc: ThemeCopy.createTile(full: themes.full, loading: !themes.loaded), selected: false,
                                  enabled: themes.loaded && !themes.full, radio: false, action: { openEditor(id: nil, def: themes.seed()) }) {
                            ZStack { Cl.Colors.surface; ClIconView(icon: .plus, size: 26, color: Cl.Colors.lumeUi) }
                        }
                    } else {
                        let t = lib[i]
                        ThemeTile(label: t.def.name, desc: ThemeCopy.tileDescription(base: t.def.base, glow: t.def.glow, previewing: themes.preview?.libraryId == t.id),
                                  selected: t.id == activeId, action: { themes.previewCustom(t.id) }, more: { actions = t }) {
                            ThemeMini(theme: t.theme)
                        }
                    }
                }
            }
            .background(GeometryReader { g in Color.clear.onAppear { width = g.size.width }.onChange(of: g.size.width) { width = $0 } })
        }
        .onAppear { themes.refresh() }
        .onDisappear { themes.leaveThemeScreen() }
        .sheet(item: Binding(get: { actions.map { IdBox(id: $0.id) } }, set: { if $0 == nil { actions = nil } })) { _ in
            if let t = actions { ClPopupHost { actionSheet(t) } }
        }
        .sheet(item: Binding(get: { sharing.map { IdBox(id: $0.name + $0.colors.joined()) } }, set: { if $0 == nil { sharing = nil } })) { _ in
            if let d = sharing { ClPopupHost { ThemeShareSheet(def: d, onSend: { sharing = nil; openSend(d) }, onClose: { sharing = nil }) } }
        }
        // Destructive: confirmed (spec §5.1 wording).
        .alert(deleting.map { "Delete \u{201C}\($0.def.name)\u{201D}?" } ?? "", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Delete", role: .destructive) { if let t = deleting { _ = Core.shared.engine.themeRemove(id: t.id); themes.refresh() }; deleting = nil }
            Button("Cancel", role: .cancel) { deleting = nil }
        } message: { Text(ThemeCopy.deleteBody(inUse: deleting?.id == themes.activeCustomId && deleting != nil)) }
    }

    private func actionSheet(_ t: StoredThemeFfi) -> some View {
        let inUse = t.id == themes.activeCustomId
        return VStack(alignment: .leading, spacing: 2) {
            ClText(t.def.name, Cl.Roles.modalTitle, lines: 2).padding(.horizontal, 8).padding(.vertical, 8).accessibilityAddTraits(.isHeader)
            ThemeSheetAction(icon: .eye, label: inUse ? "In use" : "Preview", enabled: !inUse) { actions = nil; themes.startPreview(t.def, libraryId: t.id) }
            ThemeSheetAction(icon: .edit, label: "Edit") { actions = nil; openEditor(id: t.id, def: t.def) }
            ThemeSheetAction(icon: .copy, label: "Duplicate", enabled: !themes.full) { actions = nil; _ = Core.shared.engine.themeDuplicate(id: t.id); themes.refresh() }
            ThemeSheetAction(icon: .share, label: "Share") { actions = nil; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { sharing = t.def } }
            ThemeSheetAction(icon: .trash, label: "Delete", danger: true) { actions = nil; deleting = t }
        }
        .padding(.horizontal, 12).padding(.top, 12).padding(.bottom, 8)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .clHugSheet()
    }

    private func openEditor(id: String?, def: ThemeDefFfi) {
        RootPageNav.shared.show("theme-editor") { ThemeEditorPage(libraryId: id, initial: def) { RootPageNav.shared.close() } }
    }
    private func openImport() {
        RootPageNav.shared.show("theme-import") { ThemeImportPage(initial: "", fromLink: false) { RootPageNav.shared.close() } }
    }
    private func openSend(_ d: ThemeDefFfi) {
        // The page opens once the sheet is gone (a page never sits under a sheet).
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) {
            RootPageNav.shared.show("theme-send") { ThemeSendPage(def: d) { RootPageNav.shared.close() } }
        }
    }
}

/// Rows of equal-height tiles: two a row on a phone, three on a wide screen.
private struct TileGrid<Tile: View>: View {
    let count: Int
    let columns: Int
    @ViewBuilder var tile: (Int) -> Tile
    @Environment(\.dynamicTypeSize) private var dts
    var body: some View {
        // Accessibility sizes (a phone at AX1+, or Interface size raised): one tile a row so the names and descriptions never clip.
        let columns = dts >= .accessibility1 ? 1 : self.columns
        let rows = stride(from: 0, to: count, by: columns).map { Array($0 ..< min($0 + columns, count)) }
        VStack(spacing: 10) {
            ForEach(rows, id: \.self) { row in
                HStack(alignment: .top, spacing: 10) {
                    ForEach(row, id: \.self) { i in tile(i).frame(maxWidth: .infinity, maxHeight: .infinity) }
                    ForEach(0 ..< (columns - row.count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity) }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// One picker tile: the mini app, a label and description, a check badge when selected (radio semantics), an optional ⋯.
private struct ThemeTile<Picture: View>: View {
    let label: String
    let desc: String
    let selected: Bool
    var enabled = true
    var radio = true
    let action: () -> Void
    var more: (() -> Void)? = nil
    @ViewBuilder var picture: () -> Picture

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        VStack(alignment: .leading, spacing: 6) {
            Button(action: action) {
                VStack(alignment: .leading, spacing: 6) {
                    picture()
                        .aspectRatio(1.6, contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .overlay(alignment: .topTrailing) {
                            if selected {
                                ZStack { Circle().fill(Cl.Colors.lume); ClIconView(icon: .check, size: 13, color: Cl.Colors.onLume, strokeWidth: 3) }
                                    .frame(width: 20, height: 20).padding(5)
                            }
                        }
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 1) {
                        ClText(label, Cl.Roles.rowTitle)
                        ClText(desc, Cl.Roles.caption, tone: .tertiary)
                    }
                    .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .contentShape(shape)
            }
            .buttonStyle(.plain)
            .disabled(!enabled)
            .opacity(enabled ? 1 : 0.55)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(label). \(desc)")
            .accessibilityAddTraits(radio ? (selected ? [.isButton, .isSelected] : .isButton) : .isButton)
            .accessibilityValue(radio ? (selected ? "Selected" : "") : "")
            if let more {
                HStack { Spacer(minLength: 0); ClIconButton(icon: .more, label: "Options for \(label)", action: more) }
                    .padding(.top, -6)
            }
        }
        .padding(8)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(selected ? Cl.Colors.lumeTint : Color.clear, in: shape)
        .overlay(shape.strokeBorder(selected ? Cl.Colors.lume : Cl.Colors.border, lineWidth: selected ? 2 : 1))
    }
}

/// A sheet row: icon + label, ≥ 52 pt.
struct ThemeSheetAction: View {
    let icon: ClIcon
    let label: String
    var enabled = true
    var danger = false
    let action: () -> Void
    var body: some View {
        let tint = !enabled ? Cl.Colors.faint : danger ? Cl.Colors.dangerText : Cl.Colors.text
        Button(action: action) {
            HStack(spacing: 14) {
                ClIconView(icon: icon, size: 20, color: tint)
                ClText(label, Cl.Roles.body, color: tint)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
    }
}

private func col(_ v: UInt32) -> Color { Color(clRGBA: ClRGBA(argb: v)) }

/// Desktop ThemePicker `Mini`: a tiny app (rail, list, chat with two messages, composer), painted from `theme` only.
struct ThemeMini: View {
    let theme: ThemePaletteFfi
    var rightHalf = false
    var body: some View {
        Canvas { ctx, size in
            let t = theme
            let w = size.width, h = size.height
            if rightHalf { ctx.clip(to: Path(CGRect(x: w / 2, y: 0, width: w / 2, height: h))) }
            func rect(_ c: UInt32, _ r: CGRect, _ rad: CGFloat = 0) { ctx.fill(Path(roundedRect: r, cornerRadius: rad), with: .color(col(c))) }
            func dot(_ c: UInt32, _ x: CGFloat, _ y: CGFloat, _ r: CGFloat) { ctx.fill(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2)), with: .color(col(c))) }
            rect(t.abyss, CGRect(origin: .zero, size: size))
            let railW = w * 0.14
            for i in 0 ..< 3 { dot(i == 0 ? t.lume : t.raise, railW / 2, h * (0.16 + CGFloat(i) * 0.2), railW * 0.28) }
            let lx = railW, lw = w * 0.28
            rect(t.deep, CGRect(x: lx, y: 0, width: lw, height: h))
            rect(t.raise, CGRect(x: lx + lw * 0.08, y: h * 0.1, width: lw * 0.84, height: h * 0.12), 2)
            rect(t.lumeText, CGRect(x: lx + lw * 0.16, y: h * 0.145, width: lw * 0.5, height: h * 0.05), 1.5)
            for i in 1 ... 2 { rect(t.muted, CGRect(x: lx + lw * 0.16, y: h * (0.145 + CGFloat(i) * 0.17), width: lw * (i == 2 ? 0.35 : 0.55), height: h * 0.045), 1.5) }
            let cx = lx + lw + w * 0.04, cw = w - cx - w * 0.04
            for i in 0 ..< 2 {
                let y = h * (0.12 + CGFloat(i) * 0.26)
                dot(i == 0 ? t.flash : t.lume, cx + h * 0.055, y + h * 0.05, h * 0.055)
                rect(i == 1 ? t.lumeText : t.text, CGRect(x: cx + h * 0.15, y: y, width: cw * 0.3, height: h * 0.05), 1.5)
                rect(t.muted, CGRect(x: cx + h * 0.15, y: y + h * 0.09, width: cw * (i == 1 ? 0.45 : 0.7), height: h * 0.045), 1.5)
            }
            let comp = CGRect(x: cx, y: h * 0.74, width: cw, height: h * 0.16)
            rect(t.surface, comp, 4)
            ctx.stroke(Path(roundedRect: comp, cornerRadius: 4), with: .color(col(t.border)), lineWidth: 1)
            dot(t.lume, cx + cw - h * 0.09, h * 0.82, h * 0.045)
        }
        .accessibilityHidden(true)
    }
}

/// Small fixed text inside a theme picture (part of the picture, not app text: it does not follow the app's text size).
private func art(_ s: String, _ size: CGFloat, _ c: UInt32, bold: Bool = false, mono: Bool = false) -> some View {
    Text(s).font(.custom(mono ? "JetBrainsMono-Regular" : bold ? "Nunito-ExtraBold" : "Nunito-SemiBold", fixedSize: size)).foregroundColor(col(c)).lineLimit(1)
}

/// Desktop CustomThemePreview, phone-shaped: a top bar, three messages (a role-coloured name, a mention, a link, code),
/// the composer, a toggle / status row — painted ONLY from `theme` (never the app's own theme).
struct ThemePreviewArt: View {
    let theme: ThemePaletteFfi
    var label = "Theme preview"
    var body: some View {
        let t = theme
        let sh = RoundedRectangle(cornerRadius: 14, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                art("#", 13, t.faint, bold: true); art(" general", 12, t.text, bold: true)
                art("  Projects and show-and-tell", 10, t.muted).frame(maxWidth: .infinity, alignment: .leading)
                art("Invite", 10, t.onLume, bold: true).padding(.horizontal, 8).padding(.vertical, 3).background(col(t.lume), in: RoundedRectangle(cornerRadius: 7))
            }
            .padding(.horizontal, 10).padding(.vertical, 7).background(col(t.deep))
            col(t.border).frame(height: 1)
            VStack(alignment: .leading, spacing: 7) {
                msg(t, "Maya", t.lumeText, "Today 9:41", t.flash) {
                    HStack(spacing: 0) { art("New colours are live: ", 11, t.text); art("cipherline.chat", 11, t.lumeText).underline(true, color: col(t.lumeText)) }
                }
                msg(t, "Rui", t.text, "Today 9:43", t.lume) {
                    HStack(spacing: 0) {
                        art("@you", 11, t.lumeText, bold: true).padding(.horizontal, 3).background(col(t.lumeTint), in: RoundedRectangle(cornerRadius: 5))
                        art(" check the ", 11, t.text)
                        art("palette", 10, t.codeKw, mono: true).padding(.horizontal, 3).background(col(t.sink), in: RoundedRectangle(cornerRadius: 4))
                    }
                }
                .padding(.vertical, 3).frame(maxWidth: .infinity, alignment: .leading).background(col(t.lumeTint), in: RoundedRectangle(cornerRadius: 8))
                msg(t, "You", t.text, "Today 9:44", t.glow) { art("Looks great. Saving it now.", 11, t.text) }
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
            HStack(spacing: 8) {
                art("Message #general", 11, t.faint).frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 10).padding(.vertical, 7)
                    .background(col(t.surface), in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(col(t.border), lineWidth: 1))
                ZStack { Circle().fill(col(t.lume)); ClIconView(icon: .send, size: 13, color: col(t.onLume)) }.frame(width: 26, height: 26)
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            HStack(spacing: 8) {
                Circle().fill(col(t.okDot)).frame(width: 8, height: 8); art("Online", 10, t.muted)
                Circle().fill(col(t.idleDot)).frame(width: 8, height: 8); art("Idle", 10, t.muted)
                Spacer(minLength: 0)
                Capsule().fill(col(t.lumeUi)).frame(width: 26, height: 15).overlay(alignment: .trailing) { Circle().fill(col(t.deep)).frame(width: 11, height: 11).padding(2) }
                art("Delete", 10, t.dangerText, bold: true)
            }
            .padding(.horizontal, 10).padding(.vertical, 6).background(col(t.deep))
        }
        .background(col(t.abyss))
        .clipShape(sh)
        .overlay(sh.strokeBorder(col(t.border), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isImage)
    }

    private func msg<B: View>(_ t: ThemePaletteFfi, _ name: String, _ nameColor: UInt32, _ time: String, _ avatar: UInt32, @ViewBuilder body: () -> B) -> some View {
        HStack(alignment: .top, spacing: 7) {
            Circle().fill(col(avatar)).frame(width: 22, height: 22)
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 0) { art(name, 11, nameColor, bold: true); art("  \(time)", 9, t.faint) }
                body()
            }
        }
    }
}

// ── Create / Edit ─────────────────────────────────────────────────────────────────────────────

/// Create / Edit (desktop CustomThemeEditor): a live preview on top, the controls below, Save at thumb reach.
struct ThemeEditorPage: View {
    let libraryId: String?
    let onDone: () -> Void
    @ObservedObject private var themes = AppThemes.shared
    @Environment(\.dynamicTypeSize) private var dts
    @State private var draft: ThemeDefFfi
    @State private var nameTouched: Bool
    @State private var picking: Knob?
    @State private var saveError: String?
    @State private var sharing = false
    @State private var sending: ThemeDefFfi?
    private let knobs = themeKnobs()
    private let presets = themePresets()

    init(libraryId: String?, initial: ThemeDefFfi, onDone: @escaping () -> Void) {
        self.libraryId = libraryId; self.onDone = onDone
        _draft = State(initialValue: initial)
        _nameTouched = State(initialValue: libraryId != nil)
    }

    var body: some View {
        let check = themeCheck(def: draft)
        let used = check.def
        VStack(spacing: 0) {
            ClTopBar(title: libraryId == nil ? "Create theme" : "Edit theme", onBack: onDone) {
                if libraryId != nil, used != nil { ClIconButton(icon: .share, label: "Share") { sharing = true } }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    // Owner 2026-11-26 (desktop 7a3af7486): every colour is used EXACTLY as picked; nothing is adjusted for contrast.
                    ClText(ThemeCopy.editorIntro, Cl.Roles.caption, tone: .secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if let theme = check.theme {
                        ThemePreviewArt(theme: theme, label: "Preview of \(draft.name.trimmingCharacters(in: .whitespaces).isEmpty ? "your theme" : draft.name)")
                            .frame(maxWidth: 520)
                    }
                    ClInput(text: Binding(get: { draft.name }, set: { nameTouched = true; draft.name = String($0.prefix(ThemeCopy.nameMax)); saveError = nil }), label: "Name", placeholder: "My theme")
                    ClText("Base", Cl.Roles.fieldLabel, tone: .secondary)
                    ClSegmented(value: Binding(get: { draft.base }, set: { draft = themeSwitchBase(def: draft, base: $0) }), options: [ClOption(value: "dark", label: "Dark"), ClOption(value: "light", label: "Light")])
                        .accessibilityLabel("Base")
                    ClText("Start from", Cl.Roles.fieldLabel, tone: .secondary)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(presets, id: \.key) { p in
                                Button {
                                    var d = p.def
                                    if nameTouched { d.name = draft.name }
                                    draft = d
                                } label: {
                                    HStack(spacing: 8) {
                                        HStack(spacing: 0) { ForEach([0, 1, 5, 3], id: \.self) { k in Color(themeHex: p.def.colors[k]).frame(width: 7, height: 18) } }
                                            .clipShape(RoundedRectangle(cornerRadius: 3))
                                        ClText(p.label, Cl.Roles.label)
                                    }
                                    .padding(.horizontal, 10).frame(minHeight: 44)
                                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Start from \(p.label)")
                                .accessibilityHint(p.blurb)
                            }
                        }
                    }
                    .clNoPageSwipe()
                    VStack(spacing: 0) {
                        ForEach(Array(knobs.enumerated()), id: \.offset) { i, k in
                            if i > 0 { Cl.Colors.border.opacity(0.5).frame(height: 1) }
                            knobRow(i, k, used: used)
                        }
                    }
                    .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 2) {
                            ClText("Glow", Cl.Roles.rowTitle)
                            ClText("Soft accent glows on buttons and selection, like Dark.", Cl.Roles.caption, tone: .tertiary).fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        ClToggle(isOn: Binding(get: { draft.glow }, set: { draft.glow = $0 }), label: "Glow")
                    }
                    .frame(minHeight: 56)
                    ClText(ThemeCopy.statusColoursNote, Cl.Roles.caption, tone: .tertiary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.horizontal, 14).padding(.vertical, 8)
            }
            .scrollDismissesKeyboard(.interactively)
            VStack(alignment: .leading, spacing: 8) {
                if let hint = ThemeCopy.editorStatus(ok: check.ok, errorText: check.errorText, saveError: saveError) {
                    ClText(hint, Cl.Roles.caption, tone: .careful).accessibilityAddTraits(.updatesFrequently)
                }
                // Accessibility sizes (or a wide Font): the two buttons stack so "Save and use" is never cut off.
                if dts >= .xxxLarge {
                    VStack(spacing: 8) {
                        ClButton(libraryId == nil ? "Save and use" : "Save", enabled: check.ok, fullWidth: true) { save(used) }
                        ClButton("Cancel", variant: .ghost, fullWidth: true, action: onDone)
                    }
                } else {
                    HStack(spacing: 10) {
                        ClButton("Cancel", variant: .ghost, fullWidth: true, action: onDone)
                        ClButton(libraryId == nil ? "Save and use" : "Save", enabled: check.ok, fullWidth: true) { save(used) }
                    }
                }
            }
            .padding(.horizontal, 14).padding(.top, 10).padding(.bottom, 10)
            .background(Cl.Colors.deep.ignoresSafeArea(edges: .bottom))
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .sheet(item: $picking) { k in
            ClPopupHost {
                VStack(alignment: .leading, spacing: 10) {
                    ClText(knobs[k.id].label, Cl.Roles.modalTitle).accessibilityAddTraits(.isHeader)
                    ClText(knobs[k.id].hint, Cl.Roles.caption, tone: .secondary)
                    ClColourPicker(hex: Binding(get: { draft.colors[k.id] }, set: { draft.colors[k.id] = $0 }), label: knobs[k.id].label)
                    ClButton("Done", fullWidth: true) { picking = nil }
                }
                .padding(16)
                .background(Cl.Colors.deep.ignoresSafeArea())
                .clHugSheet()
            }
        }
        .sheet(isPresented: $sharing) {
            if let used { ClPopupHost { ThemeShareSheet(def: used, onSend: { sharing = false; DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { sending = used } }, onClose: { sharing = false }) } }
        }
        .clPush(item: Binding(get: { sending.map { IdBox(id: $0.name) } }, set: { if $0 == nil { sending = nil } })) { _ in
            if let d = sending { ThemeSendPage(def: d) { sending = nil } }
        }
    }

    private func knobRow(_ i: Int, _ k: ThemeKnobFfi, used: ThemeDefFfi?) -> some View {
        let usedHex = used?.colors[safe: i] ?? draft.colors[i]
        // The ratio is INFORMATION only (desktop keeps it): it never blocks Save or changes a colour.
        let ratio = ratioFor(k.key, used)
        return Button { picking = Knob(id: i) } label: {
            HStack(spacing: 12) {
                RoundedRectangle(cornerRadius: 9, style: .continuous).fill(Color(themeHex: draft.colors[i])).frame(width: 32, height: 32)
                    .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Cl.Colors.borderStrong.opacity(0.6), lineWidth: 1))
                VStack(alignment: .leading, spacing: 1) {
                    ClText(k.label, Cl.Roles.rowTitle)
                    ClText(k.hint, Cl.Roles.caption, tone: .tertiary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                VStack(alignment: .trailing, spacing: 1) {
                    if let ratio { ClText(ratio, Cl.Roles.caption, tone: .secondary) }
                    ClText(usedHex.uppercased(), Cl.Roles.monoSm, tone: .tertiary)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(k.label), \(usedHex.uppercased())")
        .accessibilityValue(ratio.map { "contrast \($0)" } ?? "")
        .accessibilityHint("Opens the colour picker")
    }

    private func ratioFor(_ knob: String, _ d: ThemeDefFfi?) -> String? {
        guard let d, let against = ThemeCopy.ratioAgainst(knob), let fi = ThemeCopy.knobKeys.firstIndex(of: knob) else { return nil }
        return themeFormatRatio(r: themeContrast(a: d.colors[fi], b: d.colors[against]))
    }

    private func save(_ used: ThemeDefFfi?) {
        guard let d = used else { return }
        let engine = Core.shared.engine
        let w = libraryId.map { engine.themeUpdate(id: $0, def: d) } ?? engine.themeCreate(def: d)
        if w.ok {
            // A new theme goes on screen through the safe preview (Keep to use it): an unreadable pick can't stick.
            if libraryId == nil, let t = w.theme { themes.refresh(); themes.startPreview(t.def, libraryId: t.id) } else { themes.refresh() }
            onDone()
        } else {
            saveError = libraryId == nil ? "Could not save: your themes are still loading, or you already have 24." : "Could not save this theme."
        }
    }
}

extension Array {
    fileprivate subscript(safe i: Int) -> Element? { indices.contains(i) ? self[i] : nil }
}

func themeHexOf(_ argb: UInt32) -> String { String(format: "#%06x", argb & 0xFF_FFFF) }

// ── Share ─────────────────────────────────────────────────────────────────────────────────────

/// A theme file for the system's Save to Files (spec §2.4: `<name>.cipherline-theme.json`).
private struct ThemeFileDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.json] }
    let text: String
    init(text: String) { self.text = text }
    init(configuration: ReadConfiguration) throws { text = String(decoding: configuration.file.regularFileContents ?? Data(), as: UTF8.self) }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: Data(text.utf8)) }
}

/// Share (desktop CustomThemeExportDialog): Send to a friend, copy link / code, system share, save as a file.
struct ThemeShareSheet: View {
    let def: ThemeDefFfi
    let onSend: () -> Void
    let onClose: () -> Void
    @State private var status: String?
    @State private var exporting = false

    var body: some View {
        let link = themeLink(def: def)
        let code = themeEncodeCode(def: def)
        VStack(alignment: .leading, spacing: 8) {
            ClText("Share \u{201C}\(def.name)\u{201D}", Cl.Roles.modalTitle, lines: 2).accessibilityAddTraits(.isHeader)
            ClText("Send it to a friend, or copy a link or code. It holds only a name and colours.", Cl.Roles.caption, tone: .secondary)
                .fixedSize(horizontal: false, vertical: true)
            if let theme = themeCheck(def: def).theme { ThemePreviewArt(theme: theme, label: "Preview of \(def.name)").padding(.vertical, 4) }
            ThemeSheetAction(icon: .send, label: "Send to a friend", action: onSend)
            ThemeSheetAction(icon: .link, label: "Copy link") { UIPasteboard.general.string = link; status = "Link copied."; UIAccessibility.post(notification: .announcement, argument: "Link copied.") }
            ThemeSheetAction(icon: .copy, label: "Copy code") { UIPasteboard.general.string = code; status = "Code copied."; UIAccessibility.post(notification: .announcement, argument: "Code copied.") }
            if let url = URL(string: link) {
                ShareLink(item: url, subject: Text(def.name), message: Text(def.name)) {
                    HStack(spacing: 14) { ClIconView(icon: .share, size: 20, color: Cl.Colors.text); ClText("Share…", Cl.Roles.body); Spacer(minLength: 0) }
                        .padding(.horizontal, 12).frame(minHeight: 52).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            ThemeSheetAction(icon: .download, label: "Save as file") { exporting = true }
            ClText("The theme rides in the part after #, which browsers never send to a server. Opened in a browser, the page reads it on that device.", Cl.Roles.caption, tone: .tertiary)
                .fixedSize(horizontal: false, vertical: true)
            if let status { ClText(status, Cl.Roles.caption, tone: .accent) }
        }
        .padding(.horizontal, 16).padding(.top, 16).padding(.bottom, 8)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .clHugSheet()
        .fileExporter(isPresented: $exporting, document: ThemeFileDocument(text: themeFileJson(def: def)), contentType: .json,
                      defaultFilename: themeFileName(name: def.name)) { r in
            switch r { case .success: status = "Saved."; case .failure: status = "Could not save the file." }
        }
    }
}

/// "Send to a friend": one friend, an optional note, an ordinary E2EE DM with the note and the link.
struct ThemeSendPage: View {
    let def: ThemeDefFfi
    let onDone: () -> Void
    @State private var friends: [PersonFfi]? = Core.shared.engine.friends()?.accepted
    @State private var search = ""
    @State private var picked: PersonFfi?
    @State private var note = ""
    @State private var busy = false
    @State private var error: String?
    @State private var sentTo: String?

    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Send \u{201C}\(def.name)\u{201D}", onBack: onDone) { EmptyView() }
            VStack(alignment: .leading, spacing: 10) {
                ClText("They get a card with a preview in your DM. End-to-end encrypted, like every message.", Cl.Roles.caption, tone: .secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let sentTo {
                    ClText(ThemeCopy.sentTo(sentTo), Cl.Roles.body).fixedSize(horizontal: false, vertical: true)
                    ClButton("Send to someone else", variant: .ghost, fullWidth: true) { self.sentTo = nil }
                    ClButton("Done", fullWidth: true, action: onDone)
                    Spacer(minLength: 0)
                } else {
                    ClSearchField(text: $search, placeholder: "Search friends", clearable: true)
                    ScrollView {
                        VStack(spacing: 2) { friendList }
                    }
                    ClInput(text: Binding(get: { note }, set: { note = String($0.prefix(ThemeCopy.noteMax)) }), label: "Add a note (optional)", placeholder: "Try my \(def.base) theme")
                    if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                }
            }
            .padding(.horizontal, 14).padding(.top, 4)
            if sentTo == nil {
                HStack(spacing: 10) {
                    ClText(picked.map { "To \($0.username)" } ?? "Pick a friend", Cl.Roles.caption, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
                    ClButton("Send", enabled: picked != nil, loading: busy, icon: .send) { send() }
                }
                .padding(14)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task { if let f = try? await Core.shared.engine.refreshFriends() { friends = f.accepted } }
    }

    @ViewBuilder private var friendList: some View {
        let list = friends?.sorted { $0.username.lowercased() < $1.username.lowercased() }.filter { FriendPick.matches(search, [$0.username, $0.tag]) }
        if friends == nil {
            ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 20)
        } else if friends?.isEmpty == true {
            ClEmptyState(title: "No friends yet", body_: "Themes go to friends in your DMs. Add a friend first, or copy the link instead.") { EmptyView() }
        } else if list?.isEmpty == true {
            ClEmptyState(title: FriendPick.noMatch(search), body_: "Check the spelling, or copy the link instead.") { EmptyView() }
        } else {
            ForEach(list ?? [], id: \.userId) { p in
                let on = picked?.userId == p.userId
                Button { picked = on ? nil : p; error = nil } label: {
                    HStack(spacing: 12) {
                        ClAvatar(id: p.userId, name: p.username, size: 36)
                        VStack(alignment: .leading, spacing: 0) { ClText(p.username, Cl.Roles.rowTitle, lines: 1); ClText(p.tag, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if on { ClIconView(icon: .check, size: 18, color: Cl.Colors.lumeUi) }
                    }
                    .padding(.horizontal, 10).padding(.vertical, 6).frame(minHeight: 52)
                    .background(on ? Cl.Colors.lumeTint : Color.clear, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(p.username)
                .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
            }
        }
    }

    private func send() {
        guard let who = picked else { return }
        busy = true; error = nil
        let text = themeShareMessage(def: def, note: note)
        Task {
            do {
                let conv = try await Core.shared.engine.openDm(userId: who.userId)
                _ = try Core.shared.engine.sendText(conversationId: conv.id, text: text, replyToId: nil)
                sentTo = who.username; picked = nil; note = ""
            } catch {
                self.error = "Couldn\u{2019}t send to \(who.username). Check your connection and try again."
            }
            busy = false
        }
    }
}

// ── Import ────────────────────────────────────────────────────────────────────────────────────

/// Import (desktop CustomThemeImportDialog): paste a code / link / JSON or open a file; the theme is shown before it is
/// saved. `fromLink`: opened from a theme link (chat card or a link from outside the app) — no paste box.
struct ThemeImportPage: View {
    let fromLink: Bool
    let onDone: () -> Void
    @ObservedObject private var themes = AppThemes.shared
    @State private var text: String
    @State private var fileError: String?
    @State private var status: String?
    @State private var opening = false
    @FocusState private var editing: Bool

    init(initial: String, fromLink: Bool, onDone: @escaping () -> Void) {
        self.fromLink = fromLink; self.onDone = onDone
        _text = State(initialValue: initial)
    }

    var body: some View {
        let parsed: ThemeCheckFfi? = text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : themeParseImport(text: text)
        let d = parsed?.def
        let title = fromLink ? (d.map { "Preview \u{201C}\($0.name)\u{201D}" } ?? "Theme link") : "Import a theme"
        VStack(spacing: 0) {
            // A multi-line box has no return-to-dismiss: Done (top bar, always above the keyboard) puts the keyboard away.
            ClTopBar(title: title, onBack: onDone) { if editing { ClButton("Done", variant: .ghost, size: .sm) { editing = false } } }
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ClText(fromLink ? "From a theme link. Preview tries it on the whole app; nothing changes until you save it." : "Paste a theme code or link, or open a theme file. You will see it before it is saved.", Cl.Roles.caption, tone: .secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if !fromLink {
                        ClText("Theme code, link or file contents", Cl.Roles.fieldLabel, tone: .secondary)
                        ZStack(alignment: .topLeading) {
                            if text.isEmpty { ClText("clth1.…", Cl.Roles.fieldInput, tone: .tertiary).padding(.top, 8).padding(.leading, 5).accessibilityHidden(true) }
                            TextEditor(text: Binding(get: { text }, set: { text = String($0.prefix(8192)); status = nil }))
                                .font(.custom(Cl.Roles.monoSm.postScriptName, size: 13, relativeTo: .body))
                                .foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                                .scrollContentBackground(.hidden)
                                .autocorrectionDisabled(true).textInputAutocapitalization(.never)
                                .frame(minHeight: 96)
                                .focused($editing)
                                .accessibilityLabel("Theme code, link or file contents")
                        }
                        .padding(8)
                        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                        // The verdict right under the box, where it stays visible above the keyboard.
                        if let parsed, !parsed.ok { ClText(parsed.errorText, Cl.Roles.body, tone: .careful).fixedSize(horizontal: false, vertical: true).accessibilityAddTraits(.updatesFrequently) }
                        HStack(spacing: 8) {
                            ClButton("Paste", variant: .ghost, size: .sm, icon: .copy) { if let s = UIPasteboard.general.string { text = String(s.prefix(8192)) } }
                            ClButton("Open file", variant: .ghost, size: .sm, icon: .download) { opening = true }
                        }
                        ClText("Only colours and a name are read. Nothing is fetched.", Cl.Roles.caption, tone: .tertiary)
                    }
                    if let fileError { ClText(fileError, Cl.Roles.caption, tone: .careful) }
                    if fromLink, let parsed, !parsed.ok { ClText(parsed.errorText, Cl.Roles.body, tone: .careful).fixedSize(horizontal: false, vertical: true) }
                    if let parsed, parsed.ok, let d {
                        VStack(alignment: .leading, spacing: 8) {
                            ClText(d.name, Cl.Roles.title, lines: 2)
                            ClText(ThemeCopy.importMeta(base: d.base, glow: d.glow), Cl.Roles.caption, tone: .secondary)
                            // The colours exactly as the sender picked them (no "adjusted for readability" list: desktop 7a3af7486).
                            if let theme = parsed.theme { ThemePreviewArt(theme: theme, label: "Preview of \(d.name)").frame(maxWidth: 520) }
                        }
                    }
                    if let status { ClText(status, Cl.Roles.caption, tone: .careful) }
                }
                .padding(.horizontal, 14).padding(.vertical, 8)
            }
            .scrollDismissesKeyboard(.interactively)
            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    ClButton("Preview", variant: .ghost, enabled: d != nil, fullWidth: true, icon: .eye) { if let d { themes.startPreview(d); onDone() } }
                    ClButton("Save", variant: .ghost, enabled: d != nil, fullWidth: true) {
                        guard let d else { return }
                        switch themes.save(d) { case .success: onDone(); case .failure: status = "Could not save: your themes are still loading, or you already have 24." }
                    }
                }
                ClButton("Save and use", enabled: d != nil, fullWidth: true) {
                    guard let d else { return }
                    switch themes.saveAndTry(d) { case .success: onDone(); case .failure: status = "Could not save: your themes are still loading, or you already have 24." }
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(Cl.Colors.deep.ignoresSafeArea(edges: .bottom))
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .fileImporter(isPresented: $opening, allowedContentTypes: [.json, .plainText, .data]) { r in
            fileError = nil
            guard case let .success(url) = r else { return }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            let max = Int(themeFileMaxBytes())
            guard let h = try? FileHandle(forReadingFrom: url) else { fileError = "Could not read that file."; return }
            defer { try? h.close() }
            let data = (try? h.read(upToCount: max + 1)) ?? Data()
            if data.count > max { fileError = "That file is too large to be a theme." } else { text = String(decoding: data, as: UTF8.self) }
        }
    }
}
