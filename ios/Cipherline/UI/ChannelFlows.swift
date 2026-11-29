import SwiftUI

// CHANNEL FLOWS — the iOS twin of Android ChannelFlows.kt / ChannelCreate.kt / ChannelSettings.kt /
// CategorySettings.kt / ChannelOrganise.kt / PermissionOverrides.kt (docs/design/channel-flows.md).
// Compiled and run on the simulator since ios-compile; ios-polish replaced the system List look with the app's cards.
//
// Same information architecture and save model as Android:
//   a CHOICE applies on tap (optimistic) with an Undo snackbar; TYPING gets a focused editor with
//   Save; the advanced permission matrix is a draft with "N changes · Save"; destructive actions
//   confirm in words. iOS-native shapes: settings = card pages (FlowForm/FlowSection) in a NavigationStack inside
//   ONE sheet (sub-pages push inside it, swipe-back works), Organise = List in edit mode with
//   native reorder handles (.onMove) + "Move to…" for nesting / crossing containers.

// MARK: - Snackbar

final class FlowSnack: ObservableObject {
    static let shared = FlowSnack()
    struct Snack: Identifiable { let id = UUID(); let text: String; let action: String?; let onAction: (() -> Void)? }
    @Published var current: Snack?
    func show(_ text: String, action: String? = nil, onAction: (() -> Void)? = nil) {
        let s = Snack(text: text, action: action, onAction: onAction)
        current = s
        DispatchQueue.main.asyncAfter(deadline: .now() + (action == nil ? 3.5 : 6)) { [weak self] in if self?.current?.id == s.id { self?.current = nil } }
    }
}

struct FlowSnackHost: ViewModifier {
    @ObservedObject private var snack = FlowSnack.shared
    @ClReduceMotion private var still
    func body(content: Content) -> some View {
        content.overlay(alignment: .bottom) {
            if let s = snack.current {
                HStack {
                    ClText(s.text, Cl.Roles.bodySm).frame(maxWidth: .infinity, alignment: .leading)
                    if let a = s.action { ClButton(a, variant: .link) { snack.current = nil; s.onAction?() } }
                }
                .padding(.leading, 16).padding(.trailing, 6).frame(minHeight: 52)
                .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 14)).overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
                .swipeAwayNotice { snack.current = nil }
                .padding(.horizontal, 12).padding(.bottom, 108)
                .transition(still ? .opacity : .move(edge: .bottom).combined(with: .opacity))
                .accessibilityElement(children: .combine).accessibilityAddTraits(.updatesFrequently)
            }
        }
        .animation(still ? nil : .spring(response: 0.35, dampingFraction: 0.85), value: snack.current?.id)
    }
}
extension View { func flowSnackHost() -> some View { modifier(FlowSnackHost()) } }

/// A write that outlives the view that started it; failures surface in the snackbar.
func flowWrite(_ fallback: String, _ block: @escaping () async throws -> Void) {
    Task { @MainActor in do { try await block() } catch { FlowSnack.shared.show(errorText(error).isEmpty ? fallback : errorText(error)) } }
}

// MARK: - Card-based page building blocks (twins of Android FlowPage / FlowGroup / FlowItem / FlowChoice / FlowField)
// ios-polish: these pages used the system inset-grouped List (grey rows, blue accents). They now draw the
// app's own cards: `deep` fill, 1 pt `border`, radius 16, 48 pt rows with an inset hairline, on `abyss`.

/// A scrolling page body: 14 pt side margins, 14 pt between groups, the abyss behind it.
struct FlowForm<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) { content() }
                .padding(.horizontal, 14).padding(.top, 12).padding(.bottom, 28)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollDismissesKeyboard(.interactively)
        .flowPageChrome()
    }
}

extension View {
    /// The page look shared by every flow page (also the Organise List): abyss, dark, lume tint, the
    /// navigation bar painted in the page colour with the app's title font.
    func flowPageChrome() -> some View {
        self.background(Cl.Colors.abyss.ignoresSafeArea())
            .tint(Cl.Colors.lume)
            .environment(\.colorScheme, .dark)
            .toolbarBackground(Cl.Colors.abyss, for: .navigationBar)
            .toolbarBackground(.visible, for: .navigationBar)
            .toolbarColorScheme(.dark, for: .navigationBar)
    }
    /// Title (+ optional subtitle, like Android's top bar) in the app's fonts.
    func flowTitle(_ title: String, _ subtitle: String? = nil) -> some View {
        self.navigationTitle(title).navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) {
                    VStack(spacing: 0) {
                        ClText(title, Cl.Roles.topBarTitle, lines: 1).accessibilityAddTraits(.isHeader)
                        if let subtitle { ClText(subtitle, Cl.Roles.spaceSub, tone: .tertiary, lines: 1) }
                    }
                }
            }
    }
}

/// A titled card of rows (Android `FlowGroup`): rows are separated by an inset hairline, each row gets
/// 14 pt sides and a 48 pt minimum height. `header` is a small uppercase label (+ optional trailing view).
struct FlowSection<Content: View>: View {
    var title: String? = nil
    var footer: String? = nil
    var footerTone: ClTone = .tertiary
    var danger = false
    var trailing: AnyView? = nil
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title { FlowLabel(text: title, trailing: trailing) }
            _VariadicView.Tree(FlowCardRoot(danger: danger)) { content() }
            if let footer, !footer.isEmpty { ClText(footer, Cl.Roles.caption, tone: footerTone).padding(.horizontal, 6) }
        }
    }
}

struct FlowCardRoot: _VariadicView_MultiViewRoot {
    var danger = false
    @ViewBuilder func body(children: _VariadicView.Children) -> some View {
        if !children.isEmpty {
            let last = children.last?.id
            VStack(spacing: 0) {
                ForEach(children) { child in
                    child.padding(.horizontal, 14).padding(.vertical, 6)
                        .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                    if child.id != last { Cl.Colors.border.opacity(0.6).frame(height: 1).padding(.leading, 14) }
                }
            }
            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(danger ? Cl.Colors.flash.opacity(0.35) : Cl.Colors.border, lineWidth: 1))
        }
    }
}

/// Small uppercase section label with an optional trailing control (an (i)).
struct FlowLabel: View {
    let text: String
    var trailing: AnyView? = nil
    var body: some View {
        HStack(spacing: 0) {
            ClText(text, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).accessibilityAddTraits(.isHeader)
            if let trailing { trailing }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 24).padding(.leading, 6)
    }
}

/// A settings row: icon · title (+ sub) · current value · chevron (Android `FlowItem`).
struct FlowValueRow: View {
    let title: String
    var value: String? = nil
    var sub: String? = nil
    var icon: ClIcon? = nil
    var danger = false
    var chevron = false
    var disclosure: Bool? = nil
    var body: some View {
        HStack(spacing: 12) {
            if let icon { ClIconView(icon: icon, size: 20, color: danger ? Cl.Colors.flash : Cl.Colors.muted) }
            VStack(alignment: .leading, spacing: 2) {
                ClText(title, Cl.Roles.rowTitle, tone: danger ? .careful : .body)
                if let sub { ClText(sub, Cl.Roles.rowSub, tone: .tertiary) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let value { ClText(value, Cl.Roles.bodySm, tone: .secondary, lines: 1).frame(maxWidth: 170, alignment: .trailing) }
            if chevron { ClIconView(icon: .chevronRight, size: 18, color: Cl.Colors.faint) }
            if let d = disclosure { ClIconView(icon: .chevronDown, size: 18, color: Cl.Colors.faint).rotationEffect(.degrees(d ? 180 : 0)) }
        }
        .frame(minHeight: 44).contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
    /// The same row with a chevron (it pushes a page).
    func linked() -> FlowValueRow { var r = self; r.chevron = true; return r }
}

/// One choice of a single-select list: title (+ sub) and a filled lume radio when picked (Android `FlowChoice`).
struct FlowChoiceRow: View {
    let title: String
    var sub: String? = nil
    let selected: Bool
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    ClText(title, Cl.Roles.rowTitle, tone: selected ? .accent : .body)
                    if let sub { ClText(sub, Cl.Roles.rowSub, tone: .tertiary) }
                }
                Spacer()
                ZStack {
                    Circle().strokeBorder(selected ? Cl.Colors.lume : Cl.Colors.border, lineWidth: 2).background(Circle().fill(selected ? Cl.Colors.lume : .clear))
                    if selected { ClIconView(icon: .check, size: 13, color: Cl.Colors.onLume) }
                }.frame(width: 22, height: 22)
            }
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? [.isSelected, .isButton] : .isButton)
    }
}

/// A row with a title and the app's toggle on the right.
struct FlowToggleRow: View {
    let title: String
    @Binding var isOn: Bool
    var body: some View {
        HStack(spacing: 12) {
            ClText(title, Cl.Roles.rowTitle).frame(maxWidth: .infinity, alignment: .leading)
            ClToggle(isOn: $isOn).environment(\.clRowLabel, title)
        }
    }
}

/// A row with a title and the app's select (menu) on the right.
struct FlowSelectRow<T: Hashable>: View {
    let title: String
    var icon: ClIcon? = nil
    let value: T
    let options: [SdOption<T>]
    let onChange: (T) -> Void
    var body: some View {
        HStack(spacing: 12) {
            if let icon { ClIconView(icon: icon, size: 20, color: Cl.Colors.muted) }
            ClText(title, Cl.Roles.rowTitle).frame(maxWidth: .infinity, alignment: .leading)
            ClSelect(value: value, onChange: onChange, options: options, label: title)
        }
    }
}

/// The text field these pages use (Android `FlowField`): label that turns lume on focus, surface fill,
/// 1 pt border (1.5 pt lume when focused), radius 14, optional prefix, helper / note / error and a counter.
struct FlowField: View {
    @Binding var text: String
    let placeholder: String
    var label: String? = nil
    var prefix: String? = nil
    var note: String? = nil
    var error: String? = nil
    var counter: String? = nil
    var multiline = false
    var focus: FocusState<Bool>.Binding
    var onDone: (() -> Void)? = nil
    var body: some View {
        let focused = focus.wrappedValue
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        let r = Cl.Roles.fieldInput
        VStack(alignment: .leading, spacing: 6) {
            if let label { ClText(label, Cl.Roles.fieldLabel, tone: error != nil ? .careful : focused ? .accent : .secondary) }
            HStack(alignment: multiline ? .top : .center, spacing: 4) {
                if let prefix { ClText(prefix, r, tone: .tertiary) }
                ZStack(alignment: .topLeading) {
                    if text.isEmpty { ClText(placeholder, r, tone: .tertiary, lines: multiline ? 3 : 1).allowsHitTesting(false) }
                    Group {
                        if multiline { TextField("", text: $text, axis: .vertical).lineLimit(3...8) }
                        else { TextField("", text: $text).submitLabel(.done).onSubmit { onDone?() } }
                    }
                    .font(.custom(r.postScriptName, size: r.size, relativeTo: .body))
                    .foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                    .focused(focus)
                    .accessibilityLabel(label ?? placeholder)
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 13)
            .frame(minHeight: multiline ? 104 : 52, alignment: multiline ? .topLeading : .leading)
            .background(Cl.Colors.surface, in: shape)
            .overlay(shape.strokeBorder(error != nil ? Cl.Colors.flash : focused ? Cl.Colors.lume : Cl.Colors.border, lineWidth: focused ? 1.5 : 1))
            .contentShape(shape).onTapGesture { focus.wrappedValue = true }
            let msg = error ?? note
            if msg != nil || counter != nil {
                HStack(alignment: .top, spacing: 8) {
                    ClText(msg ?? "", Cl.Roles.fieldNote, tone: error != nil ? .careful : .accent).frame(maxWidth: .infinity, alignment: .leading)
                    if let counter { ClText(counter, Cl.Roles.fieldNote, tone: .tertiary) }
                }.padding(.horizontal, 4)
            }
        }
    }
}

/// A selectable chip with a 48 pt touch area (Android `FlowChip`).
struct FlowChip: View {
    let label: String
    let selected: Bool
    var icon: ClIcon? = nil
    var enabled = true
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if let icon { ClIconView(icon: icon, size: 15, color: selected ? Cl.Colors.lume : Cl.Colors.muted) }
                ClText(label, Cl.Roles.label, tone: !enabled && !selected ? .tertiary : selected ? .accent : .secondary, lines: 1)
            }
            .padding(.horizontal, 12).padding(.vertical, 9)
            .background(selected ? Cl.Colors.lumeTint : Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(selected ? Cl.Colors.lume : Cl.Colors.border, lineWidth: selected ? 1.5 : 1))
            .frame(minHeight: 48).contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(!enabled)
        .accessibilityAddTraits(selected ? [.isSelected, .isButton] : .isButton)
    }
}

/// A wrapping row of chips (Android FlowRow).
struct FlowChipWrap: Layout {
    var spacing: CGFloat = 8
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0, maxX: CGFloat = 0
        for s in subviews {
            let z = s.sizeThatFits(.unspecified)
            if x > 0 && x + z.width > w + 0.5 { y += line + spacing - 8; x = 0; line = 0 }
            x += z.width + spacing; line = max(line, z.height); maxX = max(maxX, x - spacing)
        }
        return CGSize(width: min(maxX, w), height: y + line)
    }
    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = b.minX, y = b.minY, line: CGFloat = 0
        for s in subviews {
            let z = s.sizeThatFits(.unspecified)
            if x > b.minX && x + z.width > b.maxX + 0.5 { y += line + spacing - 8; x = b.minX; line = 0 }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(z))
            x += z.width + spacing; line = max(line, z.height)
        }
    }
}

/// One-text-value editor (rename / topic): focused field, Save in the toolbar, above the keyboard and on Return.
struct FlowTextEditView: View {
    let title: String
    let initial: String
    let placeholder: String
    var multiline = false
    var maxLen = 50
    var allowEmpty = false
    var transform: (String) -> String = { $0 }
    let save: (String) async -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var error: String?
    @State private var saving = false
    @FocusState private var focused: Bool
    var body: some View {
        let t = text.trimmingCharacters(in: .whitespaces)
        let can = t != initial.trimmingCharacters(in: .whitespaces) && !saving && (allowEmpty || !t.isEmpty)
        FlowForm {
            FlowField(text: $text, placeholder: placeholder, error: error, counter: "\(text.count)/\(maxLen)", multiline: multiline, focus: $focused) { if can { submit() } }
        }
        .onChange(of: text) { v in let k = String(transform(v).prefix(maxLen)); if k != v { text = k }; error = nil }
        .flowTitle(title)
        .toolbar { ToolbarItem(placement: .confirmationAction) { Button(saving ? "Saving…" : "Save") { submit() }.disabled(!can) } }
        .safeAreaInset(edge: .bottom) { FlowBottomBar { ClButton(saving ? "Saving…" : "Save", enabled: can, loading: saving, fullWidth: true) { submit() } } }
        .onAppear { text = initial; DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { focused = true } }
        .interactiveDismissDisabled(t != initial)
    }
    private func submit() {
        Task { saving = true; let e = await save(text.trimmingCharacters(in: .whitespaces)); saving = false; if let e { error = e } else { dismiss() } }
    }
}

/// The primary action in the thumb zone, above the keyboard / home indicator, with a hairline on top.
struct FlowBottomBar<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(spacing: 0) {
            Cl.Colors.border.frame(height: 1)
            content().padding(.horizontal, 14).padding(.vertical, 10)
        }
        .background(Cl.Colors.abyss)
    }
}

// MARK: - Placement + access helpers (same rules as Android)

struct ChannelPlace: Hashable { let id: String?; let label: String; let isSub: Bool }

func channelPlaces(_ all: [CategoryFfi], kind: String, keep: String? = nil) -> [ChannelPlace] {
    let wantCalls = kind != "text"
    var out = [ChannelPlace(id: nil, label: "No category", isSub: false)]
    for c in topLevelCategories(all) {
        if (c.kind == "huddle") == wantCalls || c.categoryId == keep { out.append(ChannelPlace(id: c.categoryId, label: c.name, isSub: false)) }
        if !wantCalls || keep != nil { for s in subcategoriesOf(all, c.categoryId) where !wantCalls || s.categoryId == keep { out.append(ChannelPlace(id: s.categoryId, label: categoryPickLabel(all, s), isSub: true)) } }
    }
    return out
}
func placeLabel(_ all: [CategoryFfi], _ id: String?) -> String { id.flatMap { i in all.first { $0.categoryId == i } }.map { categoryPickLabel(all, $0) } ?? "No category" }

struct AccessChoice: Equatable { var id: String; var roleIds: [String] = [] }

func accessOf(_ draft: [OverrideFfi], kind: String, roles: [AdminRoleFfi]) -> AccessChoice? {
    guard let ev = roles.first(where: \.isEveryone)?.roleId else { return nil }
    let mask = overrideMask(kind: kind)
    if !draft.contains(where: { ($0.allow | $0.deny) & mask != 0 }) { return AccessChoice(id: "sync") }
    let p = detectAccessPreset(draft: draft, kind: kind, everyoneRoleId: ev, roles: roles)
    // No staff role on the server: "Staff only" writes what an empty "Private" writes; read it back as Staff only.
    if p.id == "private" && p.roleIds.isEmpty && p.memberIds.isEmpty {
        let staff = buildAccessPreset(preset: "staff", kind: kind, everyoneRoleId: ev, roleIds: [], memberIds: [], roles: roles)
        func norm(_ l: [OverrideFfi]) -> Set<String> { Set(l.filter { ($0.allow | $0.deny) & mask != 0 }.map { "\($0.targetKind):\($0.targetId):\($0.allow & mask):\($0.deny & mask)" }) }
        if norm(staff) == norm(draft) { return AccessChoice(id: "staff") }
    }
    return AccessChoice(id: p.id, roleIds: p.roleIds)
}
/// What the "Who can see it" chips show: the chip the user picked while the draft still holds exactly what that chip writes
/// (ios-verify-fixes #2: with no staff role on the server, "Private" with no role picked and "Staff only" write identical rules,
/// so reading the draft back could never show Private), otherwise what the draft says (`accessOf`).
func accessShown(picked: AccessChoice?, draft: [OverrideFfi], kind: String, roles: [AdminRoleFfi]) -> AccessChoice? {
    if let p = picked, let d = draftFor(p, kind: kind, roles: roles) {
        let mask = overrideMask(kind: kind)
        func norm(_ l: [OverrideFfi]) -> Set<String> { Set(l.filter { ($0.allow | $0.deny) & mask != 0 }.map { "\($0.targetKind):\($0.targetId):\($0.allow & mask):\($0.deny & mask)" }) }
        if norm(d) == norm(draft) { return p }
    }
    return accessOf(draft, kind: kind, roles: roles)
}
func draftFor(_ a: AccessChoice, kind: String, roles: [AdminRoleFfi]) -> [OverrideFfi]? {
    guard let ev = roles.first(where: \.isEveryone)?.roleId else { return nil }
    return a.id == "sync" ? [] : buildAccessPreset(preset: a.id, kind: kind, everyoneRoleId: ev, roleIds: a.roleIds, memberIds: [], roles: roles)
}
func accessLabel(_ a: AccessChoice?, kind: String, container: String?, roles: [AdminRoleFfi]) -> String {
    switch a?.id {
    case nil: return "…"
    case "sync": return container.map { "Same as \($0)" } ?? "Everyone"
    case "public": return "Everyone"
    case "private":
        let names = (a?.roleIds ?? []).compactMap { r in roles.first { $0.roleId == r }?.name }
        return "Private" + (names.isEmpty ? "" : " · " + names.joined(separator: ", "))
    case "readonly": return kind == "huddle" ? "Listen-only" : "Read-only"
    case "staff": return "Staff only"
    default: return "Custom"
    }
}
/// Roles a non-owner / non-admin cannot write a rule for: at or above their own highest role (server OVERRIDE_HIERARCHY;
/// desktop `actorHighestPosition`). `privileged` = the core guard's verdict; nil (not known yet) locks nothing. Seen live: a
/// Manage-Channels moderator offered their own role for "Private" got the create rolled back — now the chip is not tappable.
func rolesAboveMe(_ sid: String, _ roles: [AdminRoleFfi], privileged: Bool?) -> Set<String> {
    guard privileged == false, let me = Core.shared.engine.userId() else { return [] }
    let mine = Set(Core.shared.engine.rosterMembers(serverId: sid).first { $0.userId == me }?.roleIds ?? [])
    let top = roles.filter { mine.contains($0.roleId) && !$0.isEveryone }.map(\.position).max() ?? Int64.min
    return Set(roles.filter { !$0.isEveryone && $0.position >= top }.map(\.roleId))
}
/// Rules in a draft, counted like the edit page counts the stored ones.
func ruleCount(_ d: [OverrideFfi], kind: String) -> Int { Int(overrideCount(draft: d, mask: overrideMask(kind: kind))) }
func ruleCountText(_ n: Int) -> String { n == 0 ? "None" : "\(n) rule\(n == 1 ? "" : "s")" }
/// Does a preset write only bits the editor may set here (`editable` from the core guard)?
func presetWritable(_ a: AccessChoice, kind: String, roles: [AdminRoleFfi], editable: UInt64?) -> Bool {
    guard let e = editable, e != UInt64.max, let d = draftFor(a, kind: kind, roles: roles) else { return true }
    let mask = overrideMask(kind: kind)
    return d.allSatisfy { (($0.allow | $0.deny) & mask & ~e) == 0 }
}
func pickableRoles(_ roles: [AdminRoleFfi]) -> [AdminRoleFfi] { roles.filter { !$0.isEveryone && ((UInt64($0.permissions) ?? 0) & 1) == 0 }.sorted { $0.position > $1.position } }
func myPickableRoleIds(_ sid: String, _ roles: [AdminRoleFfi]) -> [String] {
    guard let me = Core.shared.engine.userId(), let mine = Core.shared.engine.rosterMembers(serverId: sid).first(where: { $0.userId == me })?.roleIds else { return [] }
    return pickableRoles(roles).map(\.roleId).filter { mine.contains($0) }
}

/// "Who can see it", compact (channel-flows-2, owner: "the permissions selector is very bulky"): one
/// row of single-line chips (scrolls sideways at large text), role chips under Private / Read-only,
/// and one (i) on the header for the two choices whose consequence isn't obvious.
struct AccessChoicesSection: View {
    let current: AccessChoice?
    let kind: String
    let container: String?
    let roles: [AdminRoleFfi]
    let defaultRoles: [String]
    /// A preset that would write a permission you don't hold here is not tappable (the server would refuse it).
    var writable: (AccessChoice) -> Bool = { _ in true }
    /// Roles at / above yours (core guard): their chip can't be turned on.
    var lockedRoleIds: Set<String> = []
    let onPick: (AccessChoice) -> Void
    @State private var roleQuery = ""
    var body: some View {
        let calls = kind == "huddle"
        let publicEmpty = draftFor(AccessChoice(id: "public"), kind: kind, roles: roles)?.isEmpty == true
        VStack(alignment: .leading, spacing: 6) {
            FlowLabel(text: "Who can see it", trailing: AnyView(SdInfoButton(about: "Who can see it", text: (calls ? "Listen-only: everyone can join and listen; only the roles you pick can talk, show video or share." : "Read-only: everyone can read; only the roles you pick can post.") + " Staff only: moderation roles and admins only.").padding(.leading, 4)))
            let pv = AccessChoice(id: "private", roleIds: current?.id == "private" ? current!.roleIds : defaultRoles)
            let rv = AccessChoice(id: "readonly", roleIds: current?.id == "readonly" ? current!.roleIds : defaultRoles)
            FlowChipWrap {
                chip(container.map { "Same as \($0)" } ?? "Everyone", AccessChoice(id: "sync"), .link)
                if container != nil && !publicEmpty { chip("Everyone", AccessChoice(id: "public"), .users) }
                chip("Private", pv, .lock)
                chip(calls ? "Listen-only" : "Read-only", rv, .eye)
                chip("Staff only", AccessChoice(id: "staff"), .shield)
                if current?.id == "custom" { FlowChip(label: "Custom", selected: true, icon: .sliders) {} }
            }
            if current?.id == "private" || current?.id == "readonly" {
                FlowLabel(text: current?.id == "readonly" ? (calls ? "Roles that can talk" : "Roles that can post") : "Roles that can see it").padding(.top, 4)
                roleChips
                // ios-verify-fixes #2: Private with no role picked yet is the same as Staff only — say so, so the choice reads clearly.
                if current?.id == "private" && (current?.roleIds.isEmpty ?? true) && !pickableRoles(roles).isEmpty {
                    ClText("No role picked yet: only admins can see it. Pick the roles that should.", Cl.Roles.caption, tone: .warm).padding(.leading, 6)
                }
            }
        }
    }
    private func chip(_ label: String, _ a: AccessChoice, _ icon: ClIcon) -> some View {
        let on = current?.id == a.id
        return FlowChip(label: label, selected: on, icon: icon) { onPick(a) }.disabled(!on && !writable(a)).opacity(!on && !writable(a) ? 0.45 : 1)
    }
    @ViewBuilder private var roleChips: some View {
        let pick = pickableRoles(roles)
        if pick.isEmpty { ClText("No roles yet — only admins.", Cl.Roles.caption, tone: .warm).padding(.leading, 6) }
        else {
            // Over RoleSearchRule.threshold roles: a search; picked roles stay in the list (checked) while filtering.
            if RoleSearchRule.show(pick.count) { RoleSearchField(count: pick.count, query: $roleQuery) }
            let shown = RoleSearchRule.filter(pick, roleQuery, name: { $0.name }, keep: { current?.roleIds.contains($0.roleId) == true })
            if shown.isEmpty { NoRolesMatch(query: roleQuery) }
            FlowChipWrap {
                ForEach(shown, id: \.roleId) { r in
                    let on = current?.roleIds.contains(r.roleId) == true
                    let locked = !on && lockedRoleIds.contains(r.roleId)
                    FlowChip(label: r.name, selected: on) { var ids = current?.roleIds ?? []; if on { ids.removeAll { $0 == r.roleId } } else { ids.append(r.roleId) }; onPick(AccessChoice(id: current?.id ?? "private", roleIds: ids)) }
                        .disabled(locked).opacity(locked ? 0.45 : 1)
                }
            }
        }
    }
}

/// Header card of a settings hub (Android `FlowHeaderCard`): icon tile, big name, what it is and where.
struct FlowHeaderCard: View {
    let name: String
    let line: String
    let icon: ClIcon
    /// role-perms-look: the role editor tints the icon with the role's colour; nil = lume.
    var tint: Color? = nil
    /// Replaces the glyph (the role editor shows the role's own icon here).
    var custom: AnyView? = nil
    var body: some View {
        HStack(spacing: 14) {
            Group { if let custom { custom } else { ClIconView(icon: icon, size: 24, color: tint ?? Cl.Colors.lume) } }.frame(width: 52, height: 52)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
            VStack(alignment: .leading, spacing: 2) { ClText(name, Cl.Roles.spaceTitle, lines: 2); ClText(line, Cl.Roles.rowSub, tone: .tertiary) }
            Spacer(minLength: 0)
        }
        .padding(14)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
    }
}

// MARK: - Create channel

struct ChannelCreated { let id: String; let name: String; let kind: String; let categoryId: String?; let needsAccess: String? }

// ONE CHANNEL SETTINGS FORM (owner 2026-11-20: "Why when creating a channel do I not have all the same options as
// editing one"). Create and edit draw the SAME sections in the same order with the same wording (twin of Android
// ChannelForm.kt): OVERVIEW (Name · Topic · Icon), PLACEMENT (Category), WHO CAN SEE IT (chips + Advanced
// permissions), CALLS (limits, end-on-leave, Call names) / YOUR NOTIFICATIONS (Notify me). Create = that form on an
// unsaved channel (a draft, Create applies it in one submit through core `create_channel_full`); it adds only the
// Text | Calls switch (fixed afterwards) and inline Name / Topic fields. Edit adds the header card, Copy ID, Delete.

/// OVERVIEW's icon row (create + edit).
struct ChannelIconRow: View {
    let icon: String?
    let calls: Bool
    let action: () -> Void
    var body: some View {
        Button(action: action) { FlowValueRow(title: "Icon", value: icon ?? "Default", icon: ChannelIcons.all[icon ?? ""] ?? (calls ? .volume : .hash)).linked() }.buttonStyle(.plain)
    }
}

/// YOUR NOTIFICATIONS (text channels): this person's own level for the channel.
struct ChannelNotifySection: View {
    let value: String?
    let onPick: (String?) -> Void
    /// The channel's id once it exists: adds the timed mute rows (desktop "Mute Channel" ▸ durations; "Unmute Channel" + "Muted until …").
    var muteId: String? = nil
    var body: some View {
        FlowSection(title: "Your notifications") {
            FlowSelectRow(title: "Notify me", icon: .bell, value: value ?? "", options: [SdOption(value: "", label: "Server default"), SdOption(value: "all", label: "All messages"), SdOption(value: "mentions", label: "@mentions only")]) { v in onPick(v.isEmpty ? nil : v) }
            if let muteId {
                MuteRowsView(id: muteId, noun: "Channel") { icon, label, enabled in FlowValueRow(title: label, icon: icon, chevron: enabled && label.hasPrefix("Mute ")) }
            }
        }
    }
}

struct ChannelCreateView: View {
    let server: ServerFfi
    let initialCategoryId: String?
    let initialKind: String
    let onCreated: (ChannelCreated) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var kind = "text"
    @State private var name = ""
    @State private var note: String?
    @State private var place: String?
    @State private var roles: [AdminRoleFfi] = []
    @State private var myRoles: [String] = []
    /// WHO CAN SEE IT + Advanced permissions edit ONE draft of override rows.
    @State private var overrides: [OverrideFfi] = []
    /// The chip the user tapped (ios-verify-fixes #2): on a server with no staff role "Private" with no role picked writes the
    /// same rules as "Staff only", and reading the draft back showed Staff only — the Private tap looked ignored.
    @State private var picked: AccessChoice?
    @State private var guardView: OverrideEditorViewFfi?
    @State private var guardReady = false
    @State private var icon: String?
    @State private var topic = ""
    @State private var memberLimit: Int?
    @State private var maxCalls: Int?
    @State private var endOnLeave = false
    // Desktop ChannelModerationSection on the create form (text channels): sent only when switched on.
    @State private var slowmode: UInt32 = 0
    @State private var ageRestricted = false
    @State private var notif: String?
    @State private var naming = callNamingDefault()
    @State private var iconSheet = false
    @State private var saving = false
    @State private var error: String?
    @State private var confirmDiscard = false
    @State private var askLockout = false
    @FocusState private var nameFocused: Bool
    @FocusState private var topicFocused: Bool
    private var sid: String { server.serverId }
    private var cats: [CategoryFfi] { Core.shared.engine.serverLayout(serverId: sid)?.categories ?? [] }
    private var calls: Bool { kind == "huddle" }
    private var touched: Bool { !name.trimmingCharacters(in: .whitespaces).isEmpty || !topic.isEmpty || icon != nil || !overrides.isEmpty || notif != nil || slowmode != 0 || ageRestricted || memberLimit != nil || maxCalls != nil || endOnLeave || !callNamingEqual(a: naming, b: callNamingDefault()) }
    var body: some View {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        let container = place.flatMap { p in cats.first { $0.categoryId == p } }.map { $0.parentCategoryId != nil ? subName($0) : $0.name }
        let word = calls ? "Calls channel" : "channel"
        FlowForm {
            FlowKindSwitch(kind: $kind)
                .onChange(of: kind) { k in
                    fitPlace(k)
                    // A preset follows the type (its bits differ per type); custom rules stay as written.
                    if let pre = accessShown(picked: picked, draft: overrides, kind: k == "huddle" ? "text" : "huddle", roles: roles), pre.id != "custom" { overrides = draftFor(pre, kind: k, roles: roles) ?? []; picked = pre }
                }
            // OVERVIEW
            VStack(alignment: .leading, spacing: 8) {
                FlowLabel(text: "Overview")
                FlowField(text: $name, placeholder: calls ? "voice-lounge" : "general", label: "Name", prefix: calls ? nil : "#",
                          note: note, counter: "\(name.count)/50", focus: $nameFocused) { nameFocused = false }
                    .onChange(of: name) { raw in let k = String(plainName(s: raw).prefix(50)); note = k.count < min(raw.count, 50) ? "Only letters, numbers, spaces and - _ . ' can be used." : nil; if k != raw { name = k }; error = nil }
                if !calls {
                    FlowField(text: $topic, placeholder: "What this channel is about — shown in the channel header.", label: "Topic", counter: "\(topic.count)/500", multiline: true, focus: $topicFocused)
                        .onChange(of: topic) { if $0.count > 500 { topic = String($0.prefix(500)) } }
                }
                FlowSection { ChannelIconRow(icon: icon, calls: calls) { iconSheet = true } }
            }
            FlowSection(title: "Placement") {
                NavigationLink { PlacePickerList(places: channelPlaces(cats, kind: kind), current: place) { place = $0 } } label: { FlowValueRow(title: "Category", value: placeLabel(cats, place), icon: .folder).linked() }
            }
            // WHO CAN SEE IT — the same chips the settings page shows, on the draft.
            VStack(alignment: .leading, spacing: 10) {
                if guardView?.canManageHere == false { ClText("You need View Channel and Manage Channels in this category to set who can see it.", Cl.Roles.bodySm, tone: .warm).padding(.horizontal, 6) }
                else {
                    AccessChoicesSection(current: accessShown(picked: picked, draft: overrides, kind: kind, roles: roles) ?? AccessChoice(id: "sync"), kind: kind, container: container, roles: roles, defaultRoles: myRoles.filter { !rolesAboveMe(sid, roles, privileged: guardView?.privileged).contains($0) },
                                         writable: { presetWritable($0, kind: kind, roles: roles, editable: guardView?.editable) },
                                         lockedRoleIds: Set(guardView?.locked.compactMap { $0.key.hasPrefix("role:") ? String($0.key.dropFirst(5)) : nil } ?? []).union(rolesAboveMe(sid, roles, privileged: guardView?.privileged))) { a in picked = a; overrides = draftFor(a, kind: kind, roles: roles) ?? [] }
                    if guardView?.selfLockout == true { ClText("With these settings you won’t be able to see this \(word) yourself.", Cl.Roles.caption, tone: .warm).padding(.horizontal, 6) }
                    FlowSection {
                        NavigationLink {
                            AdvancedPermissionsView(server: server, scope: "channel", id: "", kind: kind, title: calls ? (trimmed.isEmpty ? "New Calls channel" : trimmed) : "#" + (trimmed.isEmpty ? "new-channel" : trimmed), categoryId: place, draftOf: overrides, onDraftDone: { overrides = $0 })
                        } label: { FlowValueRow(title: "Advanced permissions", value: ruleCountText(ruleCount(overrides, kind: kind)), icon: .sliders).linked() }
                    }
                }
            }
            if calls {
                FlowSection(title: "Calls") {
                    LimitPicker(title: "People per call", value: $memberLimit, presets: [2, 5, 10, 25, 50], max: 99)
                    LimitPicker(title: "Calls at once", value: $maxCalls, presets: [1, 2, 3, 5, 10], max: 50)
                    FlowToggleRow(title: "End call when the starter leaves", isOn: $endOnLeave)
                    NavigationLink { FlowForm { CallNamingCard(value: $naming, channelName: trimmed) }.flowTitle("Call names", trimmed.isEmpty ? "New Calls channel" : trimmed) } label: { FlowValueRow(title: "Call names", value: callNamingPreview(d: naming, host: "Alex", channel: trimmed.isEmpty ? "General" : trimmed, game: "Elden Ring").start, icon: .edit).linked() }
                }
            } else {
                ChannelModerationSection(slowmode: slowmode, ageRestricted: $ageRestricted, enabled: !saving) { slowmode = $0 }
                ChannelNotifySection(value: notif) { notif = $0 }
            }
        }
        .flowTitle(calls ? "New Calls channel" : "New channel", server.name)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { if touched { confirmDiscard = true } else { dismiss() } } }
        }
        // The primary action sits in the thumb zone, above the keyboard (Android's bottom bar).
        .safeAreaInset(edge: .bottom) { FlowBottomBar {
            VStack(alignment: .leading, spacing: 6) {
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                ClButton(saving ? "Creating…" : "Create \(word)", enabled: !trimmed.isEmpty && !saving, loading: saving, fullWidth: true) { create() }
            }
        } }
        .sheet(isPresented: $iconSheet) { ClPopupHost { ChannelIconSheet(value: icon) { icon = $0; iconSheet = false } } }
        .confirmationDialog("Discard this channel?", isPresented: $confirmDiscard, titleVisibility: .visible) { Button("Discard", role: .destructive) { dismiss() } }
        .confirmationDialog("You won't see it any more", isPresented: $askLockout, titleVisibility: .visible) {
            Button("Create anyway", role: .destructive) { create(confirmed: true) }
        } message: { Text("With these permissions you won't be able to see this \(word) yourself after it is created. Add one of your roles, or create it anyway.") }
        .interactiveDismissDisabled(touched)
        .task {
            kind = initialKind == "huddle" ? "huddle" : "text"
            place = initialCategoryId.flatMap { id in cats.contains { $0.categoryId == id } ? id : nil }
            if kind == "huddle" && place == nil { fitPlace(kind) }
            roles = Core.shared.engine.adminRoles(serverId: sid)
            nameFocused = true
            if let r = try? await Core.shared.engine.refreshAdminRoles(serverId: sid) { roles = r }
            _ = try? await Core.shared.engine.refreshRoster(serverId: sid)
            myRoles = myPickableRoleIds(sid, roles)
        }
        // The guard for an unsaved channel in `place`: what I may write here, and whether the draft would hide it from me.
        .task(id: place) { _ = try? await Core.shared.engine.overrideEditorOpen(serverId: sid, scope: "channel", id: nil, categoryId: place); guardReady = true; refreshGuard() }
        .onChange(of: overrides.map(OverrideKey.init)) { _ in refreshGuard() }
        .onChange(of: kind) { _ in refreshGuard() }
    }
    private func refreshGuard() {
        guard guardReady else { return }
        guardView = Core.shared.engine.overrideEditorView(serverId: sid, scope: "channel", id: nil, kind: kind, baseline: [], draft: overrides, selectedKind: "", selectedId: "", previewUser: nil)
    }
    private func fitPlace(_ k: String) {
        if !channelPlaces(cats, kind: k).map(\.id).contains(place) || (k == "huddle" && place == nil) { place = k == "huddle" ? cats.first { $0.kind == "huddle" && $0.parentCategoryId == nil }?.categoryId : nil }
    }
    private func create(confirmed: Bool = false) {
        let n = name.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty, !saving else { return }
        if !confirmed && guardView?.selfLockout == true { askLockout = true; return }
        Task {
            saving = true; error = nil
            do {
                let namingSent = calls && !callNamingEqual(a: naming, b: callNamingDefault())
                // One submit: create → (restricted: hidden at once) → the rest; a failed restriction rolls the create back (core).
                let out = try await Core.shared.engine.createChannelFull(serverId: sid, spec: NewChannelFfi(
                    name: n, kind: kind, categoryId: place, topic: !calls && !topic.trimmingCharacters(in: .whitespaces).isEmpty ? topic : nil, iconName: icon,
                    memberLimit: memberLimit.map(UInt32.init), maxCalls: maxCalls.map(UInt32.init), endCallWhenStarterLeaves: endOnLeave,
                    callNaming: namingSent ? naming : nil, overrides: overrides,
                    slowmodeSeconds: calls ? 0 : slowmode, ageRestricted: !calls && ageRestricted))
                var notApplied = out.notApplied
                // Your own notification level is a per-person setting: it can only follow the create.
                if !calls, let v = notif { do { try Core.shared.engine.setChannelNotifOverride(channelId: out.id, mode: v) } catch { notApplied.append("your notification level") } }
                let label = calls ? n : "#\(n)"
                let problem: String? = out.exposed ? "Created \(label), but it could NOT be made private and is visible to every member right now. Fix who can see it here."
                    : notApplied.isEmpty ? nil : "Created \(label) without: \(notApplied.joined(separator: "; ")). Fix it here."
                onCreated(ChannelCreated(id: out.id, name: n, kind: kind, categoryId: place, needsAccess: problem))
                dismiss()
            } catch { self.error = errorText(error) }
            saving = false
        }
    }
}

struct LimitPicker: View {
    let title: String
    @Binding var value: Int?
    let presets: [Int]
    let max: Int
    @State private var custom = false
    @State private var text = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ClText(title, Cl.Roles.rowTitle)
            FlowChipWrap(spacing: 6) {
                FlowChip(label: "∞", selected: value == nil) { value = nil }
                ForEach(presets, id: \.self) { p in FlowChip(label: "\(p)", selected: value == p) { value = p } }
                let isCustom = value.map { !presets.contains($0) } ?? false
                FlowChip(label: isCustom ? "\(value!)" : "Custom…", selected: isCustom) { custom = true }
            }
        }
        .alert(title, isPresented: $custom) {
            TextField("1–\(max)", text: $text).keyboardType(.numberPad)
            Button("Use") { if let n = Int(text), (1...max).contains(n) { value = n } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("A number from 1 to \(max)") }
    }
}

struct PlacePickerList: View {
    let places: [ChannelPlace]
    let current: String?
    let onPick: (String?) -> Void
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        FlowForm {
            FlowSection {
                ForEach(places, id: \.self) { p in
                    FlowChoiceRow(title: p.isSub ? (p.label.components(separatedBy: " › ").last ?? p.label) : p.label, sub: p.isSub ? "Sub-category of \(p.label.components(separatedBy: " › ").first ?? "")" : nil, selected: current == p.id) { onPick(p.id); dismiss() }
                        .padding(.leading, p.isSub ? 18 : 0)
                }
            }
        }
        .flowTitle("Goes in")
    }
}

/// Text | Calls as one 48 pt two-way switch (Android `TypeSwitch`).
struct FlowKindSwitch: View {
    @Binding var kind: String
    var body: some View {
        HStack(spacing: 3) {
            ForEach([("text", "Text", ClIcon.hash), ("huddle", "Calls", ClIcon.volume)], id: \.0) { k, title, icon in
                let on = kind == k
                Button { if !on { UISelectionFeedbackGenerator().selectionChanged(); kind = k } } label: {
                    HStack(spacing: 8) {
                        ClIconView(icon: icon, size: 18, color: on ? Cl.Colors.lume : Cl.Colors.muted)
                        ClText(title, Cl.Roles.rowTitle, tone: on ? .accent : .secondary)
                    }
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(on ? Cl.Colors.lumeTint : .clear, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).strokeBorder(on ? Cl.Colors.lume : .clear, lineWidth: 1.5))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
            }
        }
        .padding(3)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
    }
}

// MARK: - Channel settings hub

struct ChannelSettingsView: View {
    let server: ServerFfi
    let channel: ChannelFfi
    var startOnAccess: String? = nil
    @Environment(\.dismiss) private var dismiss
    @State private var c: ChannelFfi?
    @State private var roles: [AdminRoleFfi] = []
    @State private var overrides: [OverrideFfi]?
    @State private var cfg: CallSettingsFfi?
    @State private var notif: String?
    @State private var iconSheet = false
    @State private var confirmDelete = false
    private var sid: String { server.serverId }
    var body: some View {
        let ch = c ?? channel
        let calls = ch.kind != "text"
        let cats = Core.shared.engine.serverLayout(serverId: sid)?.categories ?? []
        let container = ch.categoryId.flatMap { id in cats.first { $0.categoryId == id } }.map { $0.parentCategoryId != nil ? subName($0) : $0.name }
        let access = overrides.flatMap { accessOf($0, kind: ch.kind, roles: roles) }
        FlowForm {
            FlowHeaderCard(name: ch.name, line: (calls ? "Calls channel" : "Text channel") + (container.map { " · in \($0)" } ?? ""), icon: ChannelIcons.all[ch.iconName ?? ""] ?? (calls ? .volume : .hash))
            FlowSection(title: "Overview") {
                NavigationLink { FlowTextEditView(title: "Channel name", initial: ch.name, placeholder: "general", transform: { plainName(s: $0) }) { v in
                    do { try await Core.shared.engine.updateChannel(serverId: sid, channelId: ch.channelId, name: v, topic: nil, categoryId: nil); FlowSnack.shared.show("Renamed to #\(v)"); return nil } catch { return errorText(error) } } } label: { FlowValueRow(title: "Name", value: ch.name, icon: .edit).linked() }
                if !calls { NavigationLink { FlowTextEditView(title: "Topic", initial: ch.topic ?? "", placeholder: "What this channel is about", multiline: true, maxLen: 500, allowEmpty: true) { v in
                    do { try await Core.shared.engine.updateChannel(serverId: sid, channelId: ch.channelId, name: nil, topic: v, categoryId: nil); FlowSnack.shared.show(v.isEmpty ? "Topic removed" : "Topic saved"); return nil } catch { return errorText(error) } } } label: { FlowValueRow(title: "Topic", value: (ch.topic?.isEmpty == false) ? ch.topic : "None", icon: .info).linked() } }
                ChannelIconRow(icon: ch.iconName, calls: calls) { iconSheet = true }
            }
            FlowSection(title: "Placement") {
                NavigationLink { PlacePickerList(places: channelPlaces(cats, kind: ch.kind, keep: ch.categoryId), current: ch.categoryId) { to in
                    let before = ch.categoryId
                    guard to != before else { return }
                    flowWrite("Couldn't move the channel") {
                        try await Core.shared.engine.updateChannel(serverId: sid, channelId: ch.channelId, name: nil, topic: nil, categoryId: to ?? "")
                        FlowSnack.shared.show("Moved to \(placeLabel(cats, to))", action: "Undo") { flowWrite("Couldn't undo") { try await Core.shared.engine.updateChannel(serverId: sid, channelId: ch.channelId, name: nil, topic: nil, categoryId: before ?? "") } }
                    } } } label: { FlowValueRow(title: "Category", value: placeLabel(cats, ch.categoryId), icon: .folder).linked() }
            }
            // WHO CAN SEE IT — inline, the same chips + Advanced permissions as the create form.
            AccessInline(server: server, scope: "channel", id: ch.channelId, kind: ch.kind, name: calls ? ch.name : "#\(ch.name)", container: container, banner: startOnAccess)
            if calls, let s = cfg {
                FlowSection(title: "Calls") {
                    LimitPicker(title: "People per call", value: Binding(get: { s.memberLimit.map(Int.init) }, set: { saveCalls(ml: $0, mc: s.maxCalls.map(Int.init), end: s.endCallWhenStarterLeaves) }), presets: [2, 5, 10, 25, 50], max: 99)
                    LimitPicker(title: "Calls at once", value: Binding(get: { s.maxCalls.map(Int.init) }, set: { saveCalls(ml: s.memberLimit.map(Int.init), mc: $0, end: s.endCallWhenStarterLeaves) }), presets: [1, 2, 3, 5, 10], max: 50)
                    FlowToggleRow(title: "End call when the starter leaves", isOn: Binding(get: { s.endCallWhenStarterLeaves }, set: { saveCalls(ml: s.memberLimit.map(Int.init), mc: s.maxCalls.map(Int.init), end: $0) }))
                    NavigationLink { CallNamesView(server: server, channel: ch) } label: { FlowValueRow(title: "Call names", value: callNamingPreview(d: Core.shared.engine.channelCallNaming(serverId: sid, channelId: ch.channelId), host: "Alex", channel: ch.name, game: "Elden Ring").start, icon: .edit).linked() }
                }
            } else if !calls {
                // Desktop ChannelModerationSection (text channels): slowmode + age-restricted, saved on change with Undo.
                ChannelModerationSection(slowmode: ch.slowmodeSeconds, ageRestricted: Binding(get: { ch.ageRestricted }, set: { v in
                    flowWrite("Couldn't change the age restriction") {
                        try await Core.shared.engine.setChannelModeration(serverId: sid, channelId: ch.channelId, slowmodeSeconds: nil, ageRestricted: v)
                        FlowSnack.shared.show(v ? "Channel marked age-restricted (18+)" : "Channel is no longer age-restricted", action: "Undo") { flowWrite("Couldn't undo") { try await Core.shared.engine.setChannelModeration(serverId: sid, channelId: ch.channelId, slowmodeSeconds: nil, ageRestricted: !v) } }
                    }
                })) { v in
                    let before = ch.slowmodeSeconds
                    guard v != before else { return }
                    flowWrite("Couldn't change the slowmode") {
                        try await Core.shared.engine.setChannelModeration(serverId: sid, channelId: ch.channelId, slowmodeSeconds: v, ageRestricted: nil)
                        FlowSnack.shared.show(v == 0 ? "Slowmode turned off" : "Slowmode set to \(slowmodeLabel(seconds: v).lowercased())", action: "Undo") { flowWrite("Couldn't undo") { try await Core.shared.engine.setChannelModeration(serverId: sid, channelId: ch.channelId, slowmodeSeconds: before, ageRestricted: nil) } }
                    }
                }
                ChannelNotifySection(value: notif, onPick: { v in notif = v; try? Core.shared.engine.setChannelNotifOverride(channelId: ch.channelId, mode: v) }, muteId: ch.channelId)
            }
            FlowSection { Button { UIPasteboard.general.string = ch.channelId; FlowSnack.shared.show("Channel ID copied") } label: { FlowValueRow(title: "Copy channel ID", icon: .copy) }.buttonStyle(.plain) }
            FlowSection(danger: true) { Button { confirmDelete = true } label: { FlowValueRow(title: "Delete channel", icon: .delete, danger: true) }.buttonStyle(.plain) }
        }
        .flowTitle(calls ? ch.name : "#\(ch.name)", calls ? "Calls channel settings" : "Channel settings")
        .sheet(isPresented: $iconSheet) { ClPopupHost { ChannelIconSheet(value: ch.iconName) { picked in
            iconSheet = false
            let before = ch.iconName
            guard picked != before else { return }
            flowWrite("Couldn't change the icon") {
                try await Core.shared.engine.patchChannelExtras(serverId: sid, channelId: ch.channelId, iconName: picked ?? "", callNaming: nil)
                FlowSnack.shared.show("Icon changed", action: "Undo") { flowWrite("Couldn't undo") { try await Core.shared.engine.patchChannelExtras(serverId: sid, channelId: ch.channelId, iconName: before ?? "", callNaming: nil) } }
            } } } }
        .confirmationDialog("Delete #\(ch.name)?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete channel", role: .destructive) { flowWrite("Couldn't delete #\(ch.name). It's back in the list.") { try await Core.shared.engine.deleteChannel(serverId: sid, channelId: ch.channelId); FlowSnack.shared.show("Deleted #\(ch.name)") }; dismiss() }
        } message: { Text("This channel will be permanently removed, with its messages and pins.") }
        .task(id: ch.channelId) {
            roles = Core.shared.engine.adminRoles(serverId: sid)
            cfg = Core.shared.engine.channelCallSettings(serverId: sid, channelId: ch.channelId)
            notif = Core.shared.engine.channelNotifOverride(channelId: ch.channelId)
            if let r = try? await Core.shared.engine.refreshAdminRoles(serverId: sid) { roles = r }
            overrides = try? await Core.shared.engine.listOverrides(serverId: sid, scope: "channel", id: ch.channelId)
        }
        .onReceive(Core.shared.events) { e in guard case .serversChanged = e else { return };
            c = Core.shared.engine.serverLayout(serverId: sid)?.channels.first { $0.channelId == channel.channelId }
            if c == nil { FlowSnack.shared.show("#\(channel.name) was deleted."); dismiss() }
        }
    }
    private func header(_ t: String) -> some View { ClText(t, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true) }
    private func saveCalls(ml: Int?, mc: Int?, end: Bool) {
        guard let before = cfg else { return }
        let id = (c ?? channel).channelId
        cfg = CallSettingsFfi(memberLimit: ml.map(UInt32.init), maxCalls: mc.map(UInt32.init), endCallWhenStarterLeaves: end)
        flowWrite("Couldn't save the call settings") {
            try await Core.shared.engine.updateCallsChannel(serverId: sid, channelId: id, name: nil, categoryId: nil, memberLimit: UInt32(ml ?? 0), maxCalls: UInt32(mc ?? 0), endCallWhenStarterLeaves: end)
            FlowSnack.shared.show("Saved", action: "Undo") { cfg = before; flowWrite("Couldn't undo") { try await Core.shared.engine.updateCallsChannel(serverId: sid, channelId: id, name: nil, categoryId: nil, memberLimit: before.memberLimit ?? 0, maxCalls: before.maxCalls ?? 0, endCallWhenStarterLeaves: before.endCallWhenStarterLeaves) } }
        }
    }
}

struct CallNamesView: View {
    let server: ServerFfi
    let channel: ChannelFfi
    @Environment(\.dismiss) private var dismiss
    @State private var v: CallNamingFfi = callNamingDefault()
    @State private var base: CallNamingFfi = callNamingDefault()
    @State private var error: String?
    var body: some View {
        FlowForm { CallNamingCard(value: $v, channelName: channel.name); if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) } }
            .flowTitle("Call names", "#\(channel.name)")
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Save") {
                Task { do { try await Core.shared.engine.patchChannelExtras(serverId: server.serverId, channelId: channel.channelId, iconName: nil, callNaming: v); FlowSnack.shared.show("Call names saved"); dismiss() } catch { self.error = errorText(error) } }
            }.disabled(callNamingEqual(a: v, b: base) || callNamingFormError(d: v) != nil) } }
            .task { base = Core.shared.engine.channelCallNaming(serverId: server.serverId, channelId: channel.channelId); v = base }
    }
}

// MARK: - Who can see it

/// Who can see it, a full page (kept for deep links); the settings pages show [AccessInline] in place.
struct AccessView: View {
    let server: ServerFfi
    let scope: String
    let id: String
    let kind: String
    let name: String
    let container: String?
    var banner: String? = nil
    var body: some View {
        FlowForm { AccessInline(server: server, scope: scope, id: id, kind: kind, name: name, container: container, banner: banner) }
            .flowTitle("Who can see it", name)
    }
}

/// WHO CAN SEE IT, inline in a settings page (Android `AccessInline`; channel-create lane: the create and the
/// edit forms show the same chips in the same place). A tap saves with Undo; warns before hiding it from you;
/// the Advanced permissions row sits right under it.
struct AccessInline: View {
    let server: ServerFfi
    let scope: String
    let id: String
    let kind: String
    let name: String
    let container: String?
    var banner: String? = nil
    @State private var roles: [AdminRoleFfi] = []
    @State private var baseline: [OverrideFfi]?
    @State private var myRoles: [String] = []
    @State private var error: String?
    @State private var busy = false
    @State private var confirm: (AccessChoice, [OverrideFfi])?
    /// The chip last applied here (see ChannelCreateView.picked): shown while the stored rules still say exactly that.
    @State private var applied: AccessChoice?
    private var sid: String { server.serverId }
    @State private var guardView: OverrideEditorViewFfi?
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful).padding(.horizontal, 6) }
            if let b = baseline {
                AccessChoicesSection(current: accessShown(picked: applied, draft: b, kind: kind, roles: roles), kind: kind, container: container, roles: roles, defaultRoles: myRoles.filter { !rolesAboveMe(sid, roles, privileged: guardView?.privileged).contains($0) },
                                     writable: { presetWritable($0, kind: kind, roles: roles, editable: guardView?.editable) },
                                     lockedRoleIds: Set(guardView?.locked.compactMap { $0.key.hasPrefix("role:") ? String($0.key.dropFirst(5)) : nil } ?? []).union(rolesAboveMe(sid, roles, privileged: guardView?.privileged))) { a in if !busy { pick(a) } }.opacity(busy ? 0.6 : 1)
            } else { FlowLabel(text: "Who can see it"); HStack(spacing: 8) { ProgressView().tint(Cl.Colors.lume); ClText("Loading…", Cl.Roles.caption, tone: .tertiary) }.padding(.horizontal, 6) }
            FlowSection {
                NavigationLink { AdvancedPermissionsView(server: server, scope: scope, id: id, kind: kind, title: name, categoryId: scope == "channel" ? Core.shared.engine.serverLayout(serverId: sid)?.channels.first { $0.channelId == id }?.categoryId : nil) } label: {
                    FlowValueRow(title: "Advanced permissions", value: baseline.map { ruleCountText(ruleCount($0, kind: kind)) }, icon: .sliders).linked()
                }
            }
        }
        .confirmationDialog("You won't see it any more", isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } }), titleVisibility: .visible) {
            Button("Continue anyway", role: .destructive) { if let (a, d) = confirm { apply(a, d) }; confirm = nil }
        } message: { Text("With these settings you won't be able to see \(name) yourself.") }
        .task {
            error = banner
            roles = Core.shared.engine.adminRoles(serverId: sid)
            if let r = try? await Core.shared.engine.refreshAdminRoles(serverId: sid) { roles = r }
            _ = try? await Core.shared.engine.refreshRoster(serverId: sid)
            let cat = scope == "channel" ? Core.shared.engine.serverLayout(serverId: sid)?.channels.first { $0.channelId == id }?.categoryId : nil
            _ = try? await Core.shared.engine.overrideEditorOpen(serverId: sid, scope: scope, id: id, categoryId: cat)
            myRoles = myPickableRoleIds(sid, roles)
            do { baseline = try await Core.shared.engine.listOverrides(serverId: sid, scope: scope, id: id) } catch { self.error = errorText(error) }
            if let b = baseline { guardView = Core.shared.engine.overrideEditorView(serverId: sid, scope: scope, id: id, kind: kind, baseline: b, draft: b, selectedKind: "", selectedId: "", previewUser: nil) }
        }
    }
    private func pick(_ a: AccessChoice) {
        guard let d = draftFor(a, kind: kind, roles: roles), let b = baseline else { return }
        let v = Core.shared.engine.overrideEditorView(serverId: sid, scope: scope, id: id, kind: kind, baseline: b, draft: d, selectedKind: "", selectedId: "", previewUser: nil)
        if v.selfLockout { confirm = (a, d) } else { apply(a, d) }
    }
    private func apply(_ a: AccessChoice, _ d: [OverrideFfi]) {
        guard let before = baseline else { return }
        Task {
            busy = true; error = nil
            do {
                let failures = try await Core.shared.engine.saveOverrides(serverId: sid, scope: scope, id: id, baseline: before, draft: d)
                baseline = (try? await Core.shared.engine.listOverrides(serverId: sid, scope: scope, id: id)) ?? d
                if let f = failures.first { error = "\(failures.count) change\(failures.count == 1 ? " wasn’t" : "s weren’t") saved: \(f)" }
                else {
                    applied = a
                    let now = baseline ?? d
                    FlowSnack.shared.show("\(name): \(accessLabel(a, kind: kind, container: container, roles: roles))", action: "Undo") {
                        flowWrite("Couldn't undo") { _ = try await Core.shared.engine.saveOverrides(serverId: sid, scope: scope, id: id, baseline: now, draft: before) }
                    }
                }
            } catch { self.error = errorText(error) }
            busy = false
        }
    }
}

// MARK: - Advanced permissions (draft)

struct AdvancedPermissionsView: View {
    let server: ServerFfi
    let scope: String
    let id: String
    let kind: String
    let title: String
    let categoryId: String?
    /// DRAFT MODE (channel-create lane): the channel / category does not exist yet. The page edits the create
    /// form's draft (baseline = nothing) and "Done" hands it back; the create applies it.
    var draftOf: [OverrideFfi]? = nil
    var onDraftDone: (([OverrideFfi]) -> Void)? = nil
    /// The id the core guard keys on (nil = an unsaved item).
    var oid: String? { draftOf == nil ? id : nil }
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var clip = PermClipboard.shared
    @State private var roleQuery = ""
    @State private var roles: [AdminRoleFfi] = []
    @State private var members: [RosterMemberFfi] = []
    @State private var baseline: [OverrideFfi]?
    @State private var draft: [OverrideFfi] = []
    @State private var history: [[OverrideFfi]] = []
    @State private var syncName: String?
    @State private var previewUser: String?
    @State private var view: OverrideEditorViewFfi?
    @State private var saving = false
    @State private var error: String?
    @State private var adding: String?
    @State private var confirmLeave = false
    private var sid: String { server.serverId }
    private func key(_ o: OverrideFfi) -> String { "\(o.targetKind):\(o.targetId)" }
    func nameOf(_ k: String, _ t: String) -> String {
        k == "role" ? (roles.first { $0.roleId == t }.map { $0.isEveryone ? "@everyone" : $0.name } ?? "Role") : (members.first { $0.userId == t }.map { $0.nickname ?? $0.username } ?? "Member")
    }
    /// Roles not in the rules yet ("Add a role").
    private var rolesLeft: [AdminRoleFfi] { roles.filter { r in !draft.contains { $0.targetKind == "role" && $0.targetId == r.roleId } } }
    /// Draft mode: anything different from what the form handed in.
    private var draftDirty: Bool { draftOf.map { Set($0.map(OverrideKey.init)) != Set(draft.map(OverrideKey.init)) } ?? false }
    private var changes: Int {
        guard let b = baseline else { return 0 }
        let bm = Dictionary(b.map { (key($0), $0) }, uniquingKeysWith: { a, _ in a }), dm = Dictionary(draft.map { (key($0), $0) }, uniquingKeysWith: { a, _ in a })
        return Set(bm.keys).union(dm.keys).filter { k in bm[k]?.allow != dm[k]?.allow || bm[k]?.deny != dm[k]?.deny }.count
    }
    func commit(_ next: [OverrideFfi]) { if Set(next.map(OverrideKey.init)) == Set(draft.map(OverrideKey.init)) { return }; history.append(draft); if history.count > 40 { history.removeFirst() }; draft = next; refreshView(nil) }
    func refreshView(_ target: String?) {
        guard let b = baseline else { return }
        let p = target?.split(separator: ":", maxSplits: 1).map(String.init) ?? []
        view = Core.shared.engine.overrideEditorView(serverId: sid, scope: scope, id: oid, kind: kind, baseline: b, draft: draft, selectedKind: p.first ?? "", selectedId: p.count > 1 ? p[1] : "", previewUser: previewUser)
    }
    var body: some View {
        let mask = overrideMask(kind: kind)
        let noManage = view.map { !$0.canManageHere } ?? false
        FlowForm {
            FlowSection {
                FlowSelectRow(title: "Preview as a member", icon: .eye, value: previewUser ?? "", options: [SdOption(value: "", label: "Off")] + members.prefix(300).map { SdOption(value: $0.userId, label: $0.nickname ?? $0.username) }) { v in previewUser = v.isEmpty ? nil : v; refreshView(nil) }
            }
            if noManage { ClText("You need View Channel and Manage Channels here to change these — everything is read-only.", Cl.Roles.bodySm, tone: .warm).padding(.horizontal, 6) }
            FlowSection(title: "Rules") {
                ForEach(draft, id: \.targetId) { o in
                    let k = key(o)
                    NavigationLink { TargetPermissionsView(editor: self, targetKind: o.targetKind, targetId: o.targetId, draft: $draft, history: $history, previewUser: previewUser) } label: {
                        let a = (o.allow & mask).nonzeroBitCount, d = (o.deny & mask).nonzeroBitCount
                        FlowValueRow(title: nameOf(o.targetKind, o.targetId), sub: (o.targetKind == "member" ? "Member" : "Role") + " · " + (a + d == 0 ? "no changes yet" : [a > 0 ? "\(a) allowed" : nil, d > 0 ? "\(d) denied" : nil].compactMap { $0 }.joined(separator: " · ")) + (view?.locked.contains { $0.key == k } == true ? " · read-only" : ""), icon: o.targetKind == "member" ? .users : .shield).linked()
                    }
                }
                if !noManage {
                    Button { adding = "role" } label: { FlowValueRow(title: "Add a role", icon: .plus) }.buttonStyle(.plain)
                    Button { adding = "member" } label: { FlowValueRow(title: "Add a member", icon: .plus) }.buttonStyle(.plain)
                }
            }
            if !noManage {
                FlowSection(title: "Copy & sync") {
                    if let s = syncName { Button { commit(overrideReplaceAll(draft: draft, from: [], mask: mask)); FlowSnack.shared.show("Following ‘\(s)’ — Save to apply") } label: { FlowValueRow(title: "Sync with ‘\(s)’", icon: .link) }.buttonStyle(.plain) }
                    Button { clip.whole = .init(serverId: sid, label: title, draft: draft); FlowSnack.shared.show("Copied all rules") } label: { FlowValueRow(title: "Copy all rules", icon: .copy) }.buttonStyle(.plain)
                    if let w = clip.whole, w.serverId == sid { Button { commit(overrideReplaceAll(draft: draft, from: w.draft, mask: mask)) } label: { FlowValueRow(title: "Paste all rules", sub: "Replaces these with the ones from \(w.label)", icon: .clip) }.buttonStyle(.plain) }
                    Menu {
                        let l = Core.shared.engine.serverLayout(serverId: sid)
                        ForEach((l?.categories ?? []).filter { !(scope == "category" && $0.categoryId == id) }, id: \.categoryId) { c in Button("Category · \(c.name)") { copyFrom("category", c.categoryId) } }
                        ForEach((l?.channels ?? []).filter { !(scope == "channel" && $0.channelId == id) && ($0.kind == kind || (kind == "text") == ($0.kind != "huddle")) }, id: \.channelId) { c in Button("#\(c.name)") { copyFrom("channel", c.channelId) } }
                    } label: { FlowValueRow(title: "Copy rules from…", icon: .download, chevron: true) }
                }
            }
        }
        .flowTitle("Advanced permissions", title).navigationBarBackButtonHidden(draftOf != nil ? draftDirty : changes > 0)
        .toolbar {
            if draftOf != nil ? draftDirty : changes > 0 { ToolbarItem(placement: .cancellationAction) { Button("Back") { confirmLeave = true } } }
        }
        .safeAreaInset(edge: .bottom) { if draftOf != nil ? draftDirty : changes > 0 { saveBar } }
        .confirmationDialog("Discard changes?", isPresented: $confirmLeave, titleVisibility: .visible) { Button("Discard", role: .destructive) { dismiss() } }
        .sheet(item: Binding(get: { adding.map { AddingKind(id: $0) } }, set: { adding = $0?.id })) { a in
            NavigationStack {
                FlowForm {
                    // Roles: the desktop rule (a search above RoleSearchRule.threshold).
                    if a.id == "role" && RoleSearchRule.show(rolesLeft.count) { RoleSearchField(count: rolesLeft.count, query: $roleQuery) }
                    FlowSection {
                        if a.id == "role" {
                            let left = rolesLeft
                            let shown = RoleSearchRule.filter(left, roleQuery, name: { $0.isEveryone ? "@everyone" : $0.name })
                            if shown.isEmpty && !left.isEmpty { NoRolesMatch(query: roleQuery) }
                            ForEach(shown, id: \.roleId) { r in Button { commit(draft + [OverrideFfi(targetKind: "role", targetId: r.roleId, allow: 0, deny: 0)]); adding = nil; roleQuery = "" } label: { FlowValueRow(title: r.isEveryone ? "@everyone" : r.name, icon: .shield) }.buttonStyle(.plain) }
                        }
                        else { ForEach(members.filter { m in !draft.contains { $0.targetKind == "member" && $0.targetId == m.userId } }, id: \.userId) { m in Button { commit(draft + [OverrideFfi(targetKind: "member", targetId: m.userId, allow: 0, deny: 0)]); adding = nil } label: { FlowValueRow(title: m.nickname ?? m.username, icon: .users) }.buttonStyle(.plain) } }
                    }
                }
                .flowTitle(a.id == "role" ? "Add a role" : "Add a member")
            }.presentationDetents([.medium, .large]).clPopupSurface()
        }
        .task {
            roles = Core.shared.engine.adminRoles(serverId: sid); members = Core.shared.engine.rosterMembers(serverId: sid)
            if let r = try? await Core.shared.engine.refreshAdminRoles(serverId: sid) { roles = r }
            _ = try? await Core.shared.engine.refreshRoster(serverId: sid); members = Core.shared.engine.rosterMembers(serverId: sid)
            syncName = (try? await Core.shared.engine.overrideEditorOpen(serverId: sid, scope: scope, id: oid, categoryId: categoryId)) ?? nil
            // .task re-runs when a pushed rule page pops back: never reset an unsaved draft (it used to vanish).
            guard baseline == nil else { refreshView(nil); return }
            if let d = draftOf { baseline = []; draft = d; refreshView(nil); return }
            do { let b = try await Core.shared.engine.listOverrides(serverId: sid, scope: scope, id: id); baseline = b; draft = b; refreshView(nil) } catch { self.error = errorText(error) }
        }
    }
    private struct AddingKind: Identifiable { let id: String }
    private var saveBar: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
            if view?.selfLockout == true { ClText("With these settings you won’t be able to see this yourself.", Cl.Roles.caption, tone: .warm) }
            HStack(spacing: 8) {
                ClText("\(changes) change\(changes == 1 ? "" : "s")", Cl.Roles.bodySm, tone: .secondary)
                Spacer()
                ClButton("Undo", variant: .ghost, enabled: !history.isEmpty) { if let p = history.popLast() { draft = p; refreshView(nil) } }
                ClButton(saving ? "Saving…" : (draftOf != nil ? "Done" : "Save"), enabled: !saving, loading: saving) { save() }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 10).background(Cl.Colors.abyss)
    }
    private func copyFrom(_ sk: String, _ sid2: String) {
        Task { if let o = try? await Core.shared.engine.listOverrides(serverId: sid, scope: sk, id: sid2) { commit(overrideReplaceAll(draft: draft, from: o, mask: overrideMask(kind: kind))); FlowSnack.shared.show("Copied rules — Save to apply") } }
    }
    private func save() {
        guard let b = baseline else { return }
        if draftOf != nil { onDraftDone?(draft); dismiss(); return }
        Task {
            saving = true; error = nil
            do {
                let failures = try await Core.shared.engine.saveOverrides(serverId: sid, scope: scope, id: id, baseline: b, draft: draft)
                let fresh = (try? await Core.shared.engine.listOverrides(serverId: sid, scope: scope, id: id)) ?? draft
                baseline = fresh
                if let f = failures.first { error = "\(failures.count) change\(failures.count == 1 ? " wasn’t" : "s weren’t") saved: \(f)" } else { draft = fresh; history = []; FlowSnack.shared.show("Permissions saved") }
            } catch { self.error = errorText(error) }
            saving = false
        }
    }
}

struct TargetPermissionsView: View {
    let editor: AdvancedPermissionsView
    let targetKind: String
    let targetId: String
    @Binding var draft: [OverrideFfi]
    @Binding var history: [[OverrideFfi]]
    let previewUser: String?
    @State private var view: OverrideEditorViewFfi?
    @State private var meanings = false
    private var o: OverrideFfi { draft.first { $0.targetKind == targetKind && $0.targetId == targetId } ?? OverrideFfi(targetKind: targetKind, targetId: targetId, allow: 0, deny: 0) }
    private func set(_ next: [OverrideFfi]) { history.append(draft); draft = next; refresh() }
    private func refresh() {
        // The view is computed against the editor's baseline (captured by the editor's last refresh).
        view = Core.shared.engine.overrideEditorView(serverId: editor.server.serverId, scope: editor.scope, id: editor.oid, kind: editor.kind, baseline: draft, draft: draft, selectedKind: targetKind, selectedId: targetId, previewUser: previewUser)
    }
    var body: some View {
        let mask = overrideMask(kind: editor.kind)
        let locked = view?.locked.first { $0.key == "\(targetKind):\(targetId)" }?.reason
        let frozen = locked != nil || view.map { !$0.canManageHere } == true
        let editable = view?.editable ?? UInt64.max
        FlowForm {
            if let locked { HStack(spacing: 8) { ClIconView(icon: .lock, size: 16, color: Cl.Colors.glow); ClText("Read-only for you — \(locked)", Cl.Roles.bodySm, tone: .warm) }.padding(.horizontal, 6) }
            ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        bulk("Allow all") { set(overrideSetMask(draft: draft, targetKind: targetKind, targetId: targetId, mask: mask, tri: 1)) }
                        bulk("Deny all") { set(overrideSetMask(draft: draft, targetKind: targetKind, targetId: targetId, mask: mask, tri: -1)) }
                        bulk("Inherit all") { set(overrideSetMask(draft: draft, targetKind: targetKind, targetId: targetId, mask: mask, tri: 0)) }
                        bulk("Copy") { PermClipboard.shared.role = .init(serverId: editor.server.serverId, label: editor.nameOf(targetKind, targetId), allow: o.allow & mask, deny: o.deny & mask); FlowSnack.shared.show("Copied") }
                        if let c = PermClipboard.shared.role, c.serverId == editor.server.serverId { bulk("Paste") { set(overridePasteTarget(draft: draft, targetKind: targetKind, targetId: targetId, fromAllow: c.allow, fromDeny: c.deny, mask: mask)) } }
                    }.disabled(frozen)
            }
            ForEach(channelPermissionSections(kind: editor.kind), id: \.title) { sec in
                let secMask = sec.rows.reduce(UInt64(0)) { $0 | $1.bit }
                FlowSection(title: sec.title) {
                    ForEach(sec.rows, id: \.bit) { row in
                        let st = o.allow & row.bit != 0 ? 1 : o.deny & row.bit != 0 ? -1 : 0
                        let bv = view?.rows.first { $0.bit == row.bit }
                        let cant = frozen || (bv?.cantChange ?? (row.bit & ~editable != 0)) || (secMask & editable) == 0
                        // Compact row (channel-flows-2): title + one-line result, icon-only ✕ / — / ✓ on the right.
                        FlowPermRow(title: row.label, danger: row.danger) {
                            if let b = bv { ClText((b.allowed ? "✓ " : "✕ ") + (b.inherits ? "Inherits · " : "") + b.why, Cl.Roles.caption, tone: b.allowed ? .ok : .careful, lines: 1) }
                        } control: {
                            FlowTriSwitch(value: st, label: row.label, enabled: !cant) { s in
                                let n = OverrideFfi(targetKind: targetKind, targetId: targetId, allow: (o.allow & ~row.bit) | (s > 0 ? row.bit : 0), deny: (o.deny & ~row.bit) | (s < 0 ? row.bit : 0))
                                set(draft.filter { !($0.targetKind == targetKind && $0.targetId == targetId) } + [n])
                            }
                        }
                    }
                }
            }
            if !frozen { FlowSection(danger: true) { Button { set(draft.filter { !($0.targetKind == targetKind && $0.targetId == targetId) }) } label: { FlowValueRow(title: "Remove these rules", icon: .delete, danger: true) }.buttonStyle(.plain) } }
        }
        .flowTitle(editor.nameOf(targetKind, targetId), "Advanced permissions")
        .toolbar { ToolbarItem(placement: .primaryAction) { Button { meanings = true } label: { ClIconView(icon: .info, size: 20, color: Cl.Colors.muted) }.accessibilityLabel("What do these mean?") } }
        .sheet(isPresented: $meanings) { PermissionMeaningsSheet(sections: channelPermissionSections(kind: editor.kind)) }
        .onAppear { refresh() }
    }
    private func bulk(_ t: String, _ a: @escaping () -> Void) -> some View {
        FlowChip(label: t, selected: false, action: a)
    }
}

// MARK: - Categories & sub-categories

let subcategoryExplainer = "A folder inside a category — one level deep."

struct CategoryCreateView: View {
    let server: ServerFfi
    var parentId: String?
    let layoutSupported: Bool
    var startCalls = false
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var parent: String?
    @State private var calls = false
    // Sub-categories take an approved icon (free emoji are retired server-side).
    @State private var icon: String?
    @State private var iconPicker = false
    // DIVIDER CATEGORY ("Looks like", top-level only, an API that knows it).
    @State private var look: String?
    @State private var lookColor: String?
    @State private var error: String?
    @State private var saving = false
    // WHO CAN SEE IT (owner 2026-11-20: "When creating categories I don't see anywhere to set their permissions"):
    // the same chips + Advanced permissions as the category's settings, on a draft the create applies.
    @State private var roles: [AdminRoleFfi] = []
    @State private var myRoles: [String] = []
    @State private var overrides: [OverrideFfi] = []
    @State private var picked: AccessChoice?   // see ChannelCreateView.picked
    @State private var guardView: OverrideEditorViewFfi?
    @State private var guardReady = false
    @State private var askLockout = false
    @FocusState private var nameFocused: Bool
    private var kind: String { calls && parent == nil ? "huddle" : "text" }
    var body: some View {
        let all = Core.shared.engine.serverLayout(serverId: server.serverId)?.categories ?? []
        let parents = topLevelCategories(all).filter { $0.kind == "text" }
        let parentName = parents.first { $0.categoryId == parent }?.name
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        FlowForm {
            HStack(alignment: .top, spacing: 10) {
                if parent != nil { Button { iconPicker = true } label: { ClIconView(icon: ChannelIcons.all[icon ?? ""] ?? .folder, size: 22, color: icon != nil ? Cl.Colors.lume : Cl.Colors.muted).frame(width: 52, height: 52).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous)).overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1)) }.buttonStyle(.plain).accessibilityLabel("Sub-category icon: \(icon ?? "none")").padding(.top, 22) }
                FlowField(text: $name, placeholder: parent != nil ? "Woodworking" : "Projects", label: "Name", error: error, counter: "\(name.count)/50", focus: $nameFocused) { nameFocused = false }
                    .onChange(of: name) { v in let k = String(plainName(s: v).prefix(50)); if k != v { name = k }; error = nil }
            }
            if layoutSupported && !parents.isEmpty && !calls {
                FlowSection(title: "Kind", footer: parent != nil ? subcategoryExplainer : nil) {
                    FlowChoiceRow(title: "Category", selected: parent == nil) { parent = nil }
                    FlowChoiceRow(title: "Sub-category", selected: parent != nil) { if parent == nil { parent = parentId ?? parents.first?.categoryId } }
                    if parent != nil && parents.count > 1 { FlowSelectRow(title: "Inside", icon: .folder, value: parent ?? "", options: parents.map { SdOption(value: $0.categoryId, label: $0.name) }) { parent = $0 } }
                }
            }
            if parent == nil {
                FlowSection(title: "Holds") {
                    FlowChoiceRow(title: "Text channels", selected: !calls) { calls = false }
                    FlowChoiceRow(title: "Calls channels", selected: calls) { calls = true }
                }
                if Core.shared.engine.serverChannelTree(serverId: server.serverId)?.categoryLookSupported == true {
                    CategoryLookEditor(sample: trimmed.isEmpty ? (calls ? "Calls" : "Channels") : trimmed, look: $look, color: $lookColor)
                }
            }
            // WHO CAN SEE IT — same component and wording as the category's settings page.
            VStack(alignment: .leading, spacing: 10) {
                if guardView?.canManageHere == false { ClText("You need View Channel and Manage Channels here to set who can see it.", Cl.Roles.bodySm, tone: .warm).padding(.horizontal, 6) }
                else {
                    AccessChoicesSection(current: accessShown(picked: picked, draft: overrides, kind: kind, roles: roles) ?? AccessChoice(id: "sync"), kind: kind, container: parentName, roles: roles, defaultRoles: myRoles.filter { !rolesAboveMe(server.serverId, roles, privileged: guardView?.privileged).contains($0) },
                                         writable: { presetWritable($0, kind: kind, roles: roles, editable: guardView?.editable) },
                                         lockedRoleIds: Set(guardView?.locked.compactMap { $0.key.hasPrefix("role:") ? String($0.key.dropFirst(5)) : nil } ?? []).union(rolesAboveMe(server.serverId, roles, privileged: guardView?.privileged))) { a in picked = a; overrides = draftFor(a, kind: kind, roles: roles) ?? [] }
                    if guardView?.selfLockout == true { ClText("With these settings you won’t be able to see it yourself.", Cl.Roles.caption, tone: .warm).padding(.horizontal, 6) }
                    FlowSection {
                        NavigationLink {
                            AdvancedPermissionsView(server: server, scope: "category", id: "", kind: kind, title: trimmed.isEmpty ? (parent != nil ? "New sub-category" : "New category") : trimmed, categoryId: parent, draftOf: overrides, onDraftDone: { overrides = $0 })
                        } label: { FlowValueRow(title: "Advanced permissions", value: ruleCountText(ruleCount(overrides, kind: kind)), icon: .sliders).linked() }
                    }
                }
            }
        }
        .flowTitle(parent != nil ? "New sub-category" : "New category", server.name)
        .safeAreaInset(edge: .bottom) { FlowBottomBar { ClButton(saving ? "Creating…" : (parent != nil ? "Create sub-category" : "Create category"), enabled: !trimmed.isEmpty && !saving, loading: saving, fullWidth: true) { create(parentName) } } }
        .sheet(isPresented: $iconPicker) { ClPopupHost { ChannelIconSheet(value: icon) { icon = $0; iconPicker = false } } }
        .confirmationDialog("You won't see it any more", isPresented: $askLockout, titleVisibility: .visible) {
            Button("Create anyway", role: .destructive) { create(parentName, confirmed: true) }
        } message: { Text("With these permissions you won't be able to see it yourself after it is created. Add one of your roles, or create it anyway.") }
        .onAppear { parent = parentId; calls = startCalls; DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { nameFocused = true } }
        .task {
            roles = Core.shared.engine.adminRoles(serverId: server.serverId)
            if let r = try? await Core.shared.engine.refreshAdminRoles(serverId: server.serverId) { roles = r }
            _ = try? await Core.shared.engine.refreshRoster(serverId: server.serverId)
            myRoles = myPickableRoleIds(server.serverId, roles)
        }
        .task(id: parent) { _ = try? await Core.shared.engine.overrideEditorOpen(serverId: server.serverId, scope: "category", id: nil, categoryId: parent); guardReady = true; refreshGuard() }
        .onChange(of: overrides.map(OverrideKey.init)) { _ in refreshGuard() }
        .onChange(of: calls) { _ in refreshGuard() }
    }
    private func refreshGuard() {
        guard guardReady else { return }
        guardView = Core.shared.engine.overrideEditorView(serverId: server.serverId, scope: "category", id: nil, kind: kind, baseline: [], draft: overrides, selectedKind: "", selectedId: "", previewUser: nil)
    }
    private func create(_ parentName: String?, confirmed: Bool = false) {
        let n = name.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty, !saving else { return }
        if !confirmed && guardView?.selfLockout == true { askLockout = true; return }
        Task {
            saving = true
            do {
                // One submit (core create_category_full): a restricted category is hidden at once, rolled back if it can't be.
                let out = try await Core.shared.engine.createCategoryFull(serverId: server.serverId, spec: NewCategoryFfi(
                    name: n, kind: kind, parentId: parent, iconName: parent != nil ? icon : nil,
                    headerStyle: parent == nil ? look : nil, headerColor: parent == nil && look != nil ? lookColor : nil, overrides: overrides))
                if out.exposed { FlowSnack.shared.show("Created \(n), but it could NOT be made private and every member can see it. Open its settings → Who can see it.") }
                else if !out.notApplied.isEmpty { FlowSnack.shared.show("Created \(n) without: \(out.notApplied.joined(separator: "; "))") }
                else { FlowSnack.shared.show(parent != nil ? "Created sub-category \(n) in \(parentName ?? "")" : "Created category \(n)") }
                dismiss()
            } catch { self.error = errorText(error) }
            saving = false
        }
    }
}

struct CategorySettingsView: View {
    let server: ServerFfi
    let category: CategoryFfi
    var startOnAccess = false
    var onOrganise: () -> Void = {}
    @Environment(\.dismiss) private var dismiss
    @State private var c: CategoryFfi?
    @State private var iconPicker = false
    @State private var deleteCheck: CategoryDeleteConfirmFfi?
    private var sid: String { server.serverId }
    var body: some View {
        let cat = c ?? category
        let all = Core.shared.engine.serverLayout(serverId: sid)?.categories ?? []
        let parent = cat.parentCategoryId.flatMap { p in p == cat.categoryId ? nil : all.first { $0.categoryId == p } }
        let isSub = parent != nil
        let kind = cat.kind == "huddle" ? "huddle" : "text"
        let v2 = Core.shared.engine.serverChannelTree(serverId: sid)?.layoutSupported == true
        FlowForm {
            FlowHeaderCard(name: cat.name, line: isSub ? "Sub-category · in \(parent?.name ?? "")" : (kind == "huddle" ? "Calls category" : "Category"), icon: .folder)
            FlowSection(title: "Overview") {
                NavigationLink { FlowTextEditView(title: isSub ? "Sub-category name" : "Category name", initial: cat.name, placeholder: "Projects", transform: { plainName(s: $0) }) { v in
                    do { try await Core.shared.engine.updateCategory(serverId: sid, categoryId: cat.categoryId, name: v, iconName: nil, parent: nil); FlowSnack.shared.show("Renamed to \(v)"); return nil } catch { return errorText(error) } } } label: { FlowValueRow(title: "Name", value: cat.name, icon: .edit).linked() }
                if isSub { Button { iconPicker = true } label: { FlowValueRow(title: "Icon", value: cat.iconName ?? (cat.iconEmoji.map { "\($0) (retired emoji)" } ?? "None"), icon: ChannelIcons.all[cat.iconName ?? ""] ?? .folder).linked() }.buttonStyle(.plain) }
                // DIVIDER CATEGORY: top-level only, an API that knows it.
                if !isSub && Core.shared.engine.serverChannelTree(serverId: sid)?.categoryLookSupported == true {
                    NavigationLink { CategoryLookView(sid: sid, cat: cat) } label: { FlowValueRow(title: "Looks like", value: cat.headerStyle.map { st in "Divider · " + (dividerStyleNames.first { $0.0 == st }?.1 ?? st) } ?? "Category", icon: .sliders).linked() }
                }
            }
            if v2 && kind == "text" && cat.headerStyle == nil && (isSub || subcategoriesOf(all, cat.categoryId).isEmpty) {
                FlowSection(title: "Placement") {
                    FlowSelectRow(title: "Sits in", icon: .folder, value: parent?.categoryId ?? "", options: [SdOption(value: "", label: "Top level")] + topLevelCategories(all).filter { $0.kind == "text" && $0.categoryId != cat.categoryId }.map { SdOption(value: $0.categoryId, label: $0.name) }) { to in
                        let before = parent?.categoryId
                        flowWrite("Couldn't move ‘\(cat.name)’. It's back where it was.") {
                            if to.isEmpty { try await Core.shared.engine.moveSubcategoryToTop(serverId: sid, categoryId: cat.categoryId) } else { try await Core.shared.engine.updateCategory(serverId: sid, categoryId: cat.categoryId, name: nil, iconName: nil, parent: to) }
                            FlowSnack.shared.show(to.isEmpty ? "\(cat.name) is now a category" : "Moved", action: "Undo") { flowWrite("Couldn't undo") {
                                if let b = before { try await Core.shared.engine.updateCategory(serverId: sid, categoryId: cat.categoryId, name: nil, iconName: nil, parent: b) } else { try await Core.shared.engine.moveSubcategoryToTop(serverId: sid, categoryId: cat.categoryId) } } }
                        }
                    }
                }
            }
            // WHO CAN SEE IT — inline (the same chips + Advanced permissions as the create form).
            AccessInline(server: server, scope: "category", id: cat.categoryId, kind: kind, name: cat.name, container: parent?.name)
            FlowSection { Button { UIPasteboard.general.string = cat.categoryId; FlowSnack.shared.show("ID copied") } label: { FlowValueRow(title: "Copy ID", icon: .copy) }.buttonStyle(.plain) }
            FlowSection(danger: true) { Button { Task { deleteCheck = try? await Core.shared.engine.categoryDeleteCheck(serverId: sid, categoryId: cat.categoryId) } } label: { FlowValueRow(title: isSub ? "Delete sub-category" : "Delete category", icon: .delete, danger: true) }.buttonStyle(.plain) }
        }
        .flowTitle(cat.name, isSub ? "Sub-category settings" : "Category settings")
        .sheet(isPresented: $iconPicker) { ClPopupHost { ChannelIconSheet(value: cat.iconName) { picked in
            iconPicker = false
            let before = cat.iconName
            flowWrite("Couldn't change the icon") { try await Core.shared.engine.updateCategory(serverId: sid, categoryId: cat.categoryId, name: nil, iconName: picked ?? "", parent: nil); FlowSnack.shared.show("Icon changed", action: "Undo") { flowWrite("Couldn't undo") { try await Core.shared.engine.updateCategory(serverId: sid, categoryId: cat.categoryId, name: nil, iconName: before ?? "", parent: nil) } } }
        } } }
        .alert(deleteCheck?.title ?? "", isPresented: Binding(get: { deleteCheck != nil }, set: { if !$0 { deleteCheck = nil } })) {
            if deleteCheck?.blocked == true {
                Button("Organise channels") { deleteCheck = nil; dismiss(); onOrganise() }
                Button("Got it", role: .cancel) { deleteCheck = nil }
            } else {
                Button("Delete", role: .destructive) { flowWrite("Failed to delete \(cat.name)") { try await Core.shared.engine.deleteCategory(serverId: sid, categoryId: cat.categoryId); FlowSnack.shared.show("Deleted \(cat.name)") }; deleteCheck = nil; dismiss() }
                Button("Cancel", role: .cancel) { deleteCheck = nil }
            }
        } message: { Text((deleteCheck?.message ?? "") + (deleteCheck?.hint.map { "\n\n" + $0 } ?? "")) }
        .onReceive(Core.shared.events) { e in guard case .serversChanged = e else { return }; c = Core.shared.engine.serverLayout(serverId: sid)?.categories.first { $0.categoryId == category.categoryId } }
    }
}

// MARK: - Divider categories (desktop CategoryFormDialog "Looks like") — twin of Android CategoryLookEditor

struct CategoryLookEditor: View {
    let sample: String
    @Binding var look: String?
    @Binding var color: String?
    var body: some View {
        let def = dividerColorPresets().first ?? "#ffc94d"
        FlowSection(title: "Looks like", footer: look != nil ? "Drawn as a divider you can collapse. It still holds channels and sub-categories, with its own permissions." : "The usual category heading.") {
            FlowChoiceRow(title: "Category", selected: look == nil) { look = nil }
            FlowChoiceRow(title: "Divider category", selected: look != nil) { if look == nil { look = "header" } }
        }
        if let st = look {
            VStack(alignment: .leading, spacing: 0) {
                CategoryHeading(cat: CategoryFfi(categoryId: "preview", name: sample, iconName: nil, kind: "text", parentCategoryId: nil, iconEmoji: nil, headerStyle: st, headerColor: color, headerDrawColor: color ?? def), collapsed: false, rollup: nil)
                    .padding(.horizontal, 8)
                ClText("# general", Cl.Roles.bodySm, tone: .secondary).padding(.horizontal, 14).padding(.vertical, 6)
            }
            .padding(.vertical, 8).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16)).overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.lume.opacity(0.3), lineWidth: 1))
            .accessibilityElement(children: .combine).accessibilityLabel("Preview")
            DividerStyleTiles(styles: dividerStyleNames.filter { isLabelDividerStyle(style: $0.0) }, selected: Binding(get: { st }, set: { look = $0 }), color: color ?? def, sample: sample)
            FlowSection(title: "Divider colour") { DividerColorPicker(color: $color).padding(10) }
        }
    }
}

struct CategoryLookView: View {
    let sid: String
    let cat: CategoryFfi
    @Environment(\.dismiss) private var dismiss
    @State private var look: String?
    @State private var color: String?
    @State private var saving = false
    var body: some View {
        let dirty = look != cat.headerStyle || (look != nil && color != cat.headerColor)
        FlowForm { CategoryLookEditor(sample: cat.name, look: $look, color: $color) }
            .flowTitle("Looks like", cat.name)
            .safeAreaInset(edge: .bottom) { FlowBottomBar { ClButton(saving ? "Saving…" : "Save", enabled: dirty && !saving, loading: saving, fullWidth: true) {
                Task {
                    saving = true
                    do {
                        try await Core.shared.engine.setCategoryLook(serverId: sid, categoryId: cat.categoryId, style: look, color: look != nil ? color : nil)
                        FlowSnack.shared.show(look != nil ? "\(cat.name) is now a divider category" : "\(cat.name) is an ordinary category again"); dismiss()
                    } catch { FlowSnack.shared.show(errorText(error)) }
                    saving = false
                }
            } } }
            .onAppear { look = cat.headerStyle; color = cat.headerColor }
    }
}

// MARK: - Organise

let organiseHelper = false

/// The one place to arrange the list. List in edit mode: native ≡ handles reorder inside a section;
/// crossing sections / nesting into a sub-category goes through "Move to…" (SwiftUI's onMove can't
/// express "into"). VoiceOver gets Move up / Move down / Move to… actions on every row.
struct OrgCallsMove: Identifiable { let id: String }

struct OrganiseView: View {
    let server: ServerFfi
    var embedded = false
    @Environment(\.dismiss) private var dismiss
    @State private var tree: ChannelTreeFfi?
    @State private var moveKey: String?
    @State private var editChannel: ChannelFfi?
    @State private var editCategory: CategoryFfi?
    @State private var createChannelIn: String?? = nil
    @State private var createCategory: String?? = nil
    @State private var editDivider: DividerEditTarget?
    @State private var callsMove: OrgCallsMove?
    @State private var createKind = "text"
    @State private var createCallsCategory = false
    @State private var deleteCh: ChannelFfi?
    @State private var deleteDiv: DividerFfi?
    @State private var deleteCat: CategoryFfi?
    @State private var fixBanner: String?
    private var sid: String { server.serverId }
    /// The Add menu's actions (CreateMenu.swift) — the same entries as the channel list's + buttons.
    private var acts: TreeActions {
        TreeActions(
            createChannel: { cid in createKind = "text"; createChannelIn = .some(cid) },
            createCategory: { createCategory = .some(nil) },
            createSub: { pid in createCategory = .some(pid) },
            addDivider: { cid in editDivider = DividerEditTarget(container: cid, containerName: cid.flatMap { id in tree.flatMap { treeCategory($0, id) }.map(subName) }, divider: nil) },
            editCategory: { c, _ in editCategory = c },
            editDivider: { d in editDivider = DividerEditTarget(container: d.container, containerName: nil, divider: d, calls: d.listKind == "calls") },
            move: { k in moveKey = k },
            delete: { c in deleteCat = c },
            deleteDivider: { d in deleteDiv = d },
            createCallsChannel: { cid in createKind = "huddle"; createChannelIn = .some(cid) },
            createCallsCategory: { createCallsCategory = true },
            addCallsDivider: { cid in editDivider = DividerEditTarget(container: cid, containerName: nil, divider: nil, calls: true) })
    }
    var body: some View {
        Group {
            if let t = tree, t.canManage { list(t) } else { VStack { ClText(tree == nil ? "Loading channels…" : "You need Manage Channels to organise this server's channels.", Cl.Roles.bodySm, tone: .secondary).padding(20); Spacer() }.frame(maxWidth: .infinity).flowPageChrome() }
        }
        .flowTitle("Organise channels", server.name)
        .toolbar {
            if !embedded { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        // ios-compile-2: a bottomBar toolbar item floated over the last row. The Add menu now rides in a bar
        // the list is inset by, so the last row always scrolls clear of it.
        .safeAreaInset(edge: .bottom) {
            if tree?.canManage == true {
                FlowBottomBar {
                    Menu { CreateMenuItems(entries: createEntries(sid, "top"), act: acts) } label: {
                        HStack(spacing: 8) { ClIconView(icon: .plus, size: 18, color: Cl.Colors.text); ClText("Add", Cl.Roles.label) }
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
                    }
                    .accessibilityLabel("Add a channel, category or divider")
                }
            }
        }
        .sheet(item: Binding(get: { moveKey.map { MoveKey(id: $0) } }, set: { moveKey = $0?.id })) { k in ClPopupHost { MoveSheet(serverId: sid, key: k.id, title: tree.map { treeKeyLabel($0, k.id) } ?? "") { moveKey = nil } } }
        .navigationDestination(isPresented: Binding(get: { editChannel != nil }, set: { if !$0 { editChannel = nil; fixBanner = nil } })) { if let c = editChannel { ChannelSettingsView(server: server, channel: c, startOnAccess: fixBanner) } }
        .navigationDestination(isPresented: Binding(get: { editCategory != nil }, set: { if !$0 { editCategory = nil } })) { if let c = editCategory { CategorySettingsView(server: server, category: c) } }
        .sheet(item: $editDivider) { t in ClPopupHost { DividerEditorSheet(server: server, target: t) { editDivider = nil } } }
        .sheet(item: $callsMove) { k in ClPopupHost { if let tr = tree { CallsMoveSheet(serverId: server.serverId, tree: tr, key: k.id) { callsMove = nil } } } }
        .sheet(isPresented: Binding(get: { createChannelIn != nil }, set: { if !$0 { createChannelIn = nil } })) { ClPopupHost {
            NavigationStack { ChannelCreateView(server: server, initialCategoryId: createChannelIn ?? nil, initialKind: createKind) { made in afterCreate(made) } }
        } }
        .sheet(isPresented: $createCallsCategory) { ClPopupHost { NavigationStack { CategoryCreateView(server: server, parentId: nil, layoutSupported: tree?.layoutSupported == true, startCalls: true) } } }
        .alert("Delete #\(deleteCh?.name ?? "")?", isPresented: Binding(get: { deleteCh != nil }, set: { if !$0 { deleteCh = nil } })) {
            Button("Delete channel", role: .destructive) { if let c = deleteCh { flowWrite("Couldn't delete #\(c.name). It's back in the list.") { try await Core.shared.engine.deleteChannel(serverId: sid, channelId: c.channelId); FlowSnack.shared.show("Deleted #\(c.name)") } }; deleteCh = nil }
            Button("Cancel", role: .cancel) { deleteCh = nil }
        } message: { Text("This channel will be permanently removed, with its messages and pins.") }
        .alert(deleteDiv?.label.map { "Delete the \"\($0)\" divider?" } ?? "Delete this divider?", isPresented: Binding(get: { deleteDiv != nil }, set: { if !$0 { deleteDiv = nil } })) {
            Button("Delete divider", role: .destructive) { if let d = deleteDiv { flowWrite("Couldn't delete that divider. It's back in the list.") { try await Core.shared.engine.deleteDivider(serverId: sid, dividerId: d.dividerId) } }; deleteDiv = nil }
            Button("Cancel", role: .cancel) { deleteDiv = nil }
        } message: { Text("Only the divider goes; channels stay where they are.") }
        .modifier(CategoryDeleteGate(serverId: sid, category: $deleteCat))
        .sheet(isPresented: Binding(get: { createCategory != nil }, set: { if !$0 { createCategory = nil } })) { ClPopupHost {
            NavigationStack { CategoryCreateView(server: server, parentId: createCategory ?? nil, layoutSupported: tree?.layoutSupported == true) }
        } }
        .task { tree = Core.shared.engine.serverChannelTree(serverId: sid); _ = try? await Core.shared.engine.refreshServerLayout(serverId: sid); tree = Core.shared.engine.serverChannelTree(serverId: sid) }
        .onReceive(Core.shared.events) { e in guard case .serversChanged = e else { return }; tree = Core.shared.engine.serverChannelTree(serverId: sid) }
        .flowSnackHost()
    }
    private struct MoveKey: Identifiable { let id: String }
    private func afterCreate(_ made: ChannelCreated) {
        Task { @MainActor in
            _ = try? await Core.shared.engine.refreshServerLayout(serverId: sid)
            // Something was not applied (or it could not be made private): land in its settings, saying what.
            if let msg = made.needsAccess, let ch = Core.shared.engine.serverLayout(serverId: sid)?.channels.first(where: { $0.channelId == made.id }) { fixBanner = msg; editChannel = ch; return }
            FlowSnack.shared.show("Created \(made.kind == "text" ? "#" : "")\(made.name)")
        }
    }
    /// A row's options (Android OrgRowSheet): settings, Add here, Move…, Make it a category, Delete.
    /// `top` = (tree, index) of a top-level text category, for Move up / Move down.
    @ViewBuilder private func catOptions(_ c: CategoryFfi, key: String, isSub: Bool, top: (ChannelTreeFfi, Int)? = nil) -> some View {
        Button { editCategory = c } label: { Label(isSub ? "Sub-category settings" : "Category settings", systemImage: "slider.horizontal.3") }
        let entries = createEntries(sid, "cat:\(c.categoryId)")
        if !entries.isEmpty { Menu { CreateMenuItems(entries: entries, act: acts) } label: { Label("Add here", systemImage: "plus") } }
        if let top, top.1 > 0 { Button { swapTop(top.0, top.1, top.1 - 1) } label: { Label("Move up", systemImage: "arrow.up") } }
        if let top, top.1 < top.0.categories.count - 1 { Button { swapTop(top.0, top.1, top.1 + 1) } label: { Label("Move down", systemImage: "arrow.down") } }
        if isSub {
            Button { moveKey = key } label: { Label("Move to…", systemImage: "arrow.up.arrow.down") }
            Button { flowWrite("Couldn't move ‘\(c.name)’.") { try await Core.shared.engine.moveSubcategoryToTop(serverId: sid, categoryId: c.categoryId) } } label: { Label("Make it a category", systemImage: "folder") }
        }
        Button(role: .destructive) { deleteCat = c } label: { Label(isSub ? "Delete sub-category" : "Delete category", systemImage: "trash") }
    }
    private func list(_ t: ChannelTreeFfi) -> some View {
        List {
            // The one-line helper is off by default (owner asked whether to keep it): flip organiseHelper.
            if organiseHelper { ClText("Drag ≡ to reorder inside a section; use Move to… to go elsewhere.", Cl.Roles.caption, tone: .tertiary).listRowBackground(Color.clear) }
            // Rows: the app's deep card colour and border hairlines (was the system grey).
            Section(header: ClText("Top of the list", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)) {
                ForEach(t.top, id: \.key) { row in ClTracked { leafRow(row, t, depth: 0) }}.onMove { from, to in move(t, keys: t.top.map(\.key), from: from, to: to) }.flowListRow()
            }
            ForEach(Array(t.categories.enumerated()), id: \.element.key) { i, sec in
                let rows = flat(sec)
                Section(header: HStack(spacing: 8) {
                    // A DIVIDER CATEGORY shows its divider look (desktop CategoryHeading).
                    if let st = sec.category.headerStyle { DividerVisual(style: st, label: sec.category.name, emoji: nil, color: sec.category.headerDrawColor, compact: true).frame(maxWidth: .infinity) }
                    else {
                        ClIconView(icon: .folder, size: 16, color: Cl.Colors.faint)
                        ClText(sec.category.name, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                        Spacer()
                    }
                    CreatePlusButton(serverId: sid, where_: "cat:\(sec.category.categoryId)", name: sec.category.name, act: acts, size: 18, frame: 44)
                    Menu {
                        catOptions(sec.category, key: sec.key, isSub: false, top: (t, i))
                    } label: { ClIconView(icon: .more, size: 18, color: Cl.Colors.muted).frame(width: 44, height: 44) }.accessibilityLabel("\(sec.category.name) options")
                }) {
                    if rows.isEmpty { ClText("Empty — use + to add, or Move to… a channel here", Cl.Roles.caption, tone: .tertiary).flowListRow() }
                    ForEach(rows, id: \.0) { _, depth, leaf, sub in ClTracked {
                        if let sub { subRow(sub, t) } else if let leaf { leafRow(leaf, t, depth: depth) }
                    }}
                    .onMove { from, to in move(t, keys: rows.map(\.0), from: from, to: to) }
                    .flowListRow()
                }
            }
            // The Calls block as the list draws it (core `callsRows`): Calls categories (ordinary or divider look),
            // Calls dividers and channels. Calls items move with "Move to…" (CallsMoveSheet).
            if !t.callsRows.isEmpty {
                Section(header: HStack(spacing: 8) {
                    ClText("Calls", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                    Spacer()
                    CreatePlusButton(serverId: sid, where_: "calls", name: "Calls", act: acts, size: 18, frame: 44)
                }) {
                    ForEach(t.callsRows, id: \.key) { r in ClTracked {
                        if let c = r.header {
                            HStack(spacing: 0) {
                                Menu { catOptions(c, key: r.key, isSub: false) } label: { CategoryHeading(cat: c, collapsed: false, rollup: nil, icon: ChannelIcons.all[c.iconName ?? ""] ?? .volume).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle()) }
                                CreatePlusButton(serverId: sid, where_: "cat:\(c.categoryId)", name: c.name, act: acts, size: 18, frame: 44)
                            }
                        } else if let d = r.divider {
                            Menu {
                                Button { editDivider = DividerEditTarget(container: d.container, containerName: nil, divider: d, calls: true) } label: { Label("Edit divider", systemImage: "pencil") }
                                Button { callsMove = OrgCallsMove(id: r.key) } label: { Label("Move to…", systemImage: "arrow.up.arrow.down") }
                                Button(role: .destructive) { deleteDiv = d } label: { Label("Delete divider", systemImage: "trash") }
                            } label: { DividerVisual(style: d.style, label: d.label, emoji: nil, color: d.drawColor, compact: true).padding(.leading, r.section != nil ? 20 : 0).frame(minHeight: 44) }
                        } else if let c = r.channel {
                            Button { editChannel = c } label: { FlowValueRow(title: c.name, sub: c.categoryId.map { id in "in " + placeLabel(Core.shared.engine.serverLayout(serverId: sid)?.categories ?? [], id) }, icon: .volume, chevron: true) }.buttonStyle(.plain)
                        }
                    }}.flowListRow()
                }
            }
        }
        // Flat rows like Android's Organise (round 2: the inset cards read as a settings page, not a list to arrange).
        .listStyle(.plain).scrollContentBackground(.hidden).flowPageChrome().environment(\.editMode, .constant(.active))
    }
    private func flat(_ sec: LayoutCategoryFfi) -> [(String, Int, LayoutLeafFfi?, LayoutSubFfi?)] {
        var out: [(String, Int, LayoutLeafFfi?, LayoutSubFfi?)] = []
        for i in sec.items {
            if let l = i.leaf { out.append((l.key, 0, l, nil)) }
            if let s = i.sub { out.append((s.key, 0, nil, s)); for l in s.items { out.append((l.key, 1, l, nil)) } }
        }
        return out
    }
    /// Owner 2026-11-20 (iPhone): "Tapping a channel also gives no options like it does on Android." A tap opens the
    /// row's options (Android OrgRowSheet: settings / Move to… / Delete); the ≡ handle still reorders, and a drag or a
    /// page swipe that starts on the row never opens it (a Menu opens on a tap only).
    private func leafRow(_ l: LayoutLeafFfi, _ t: ChannelTreeFfi, depth: Int) -> some View {
        Menu {
            if let c = l.channel {
                Button { editChannel = c } label: { Label("Channel settings", systemImage: "slider.horizontal.3") }
                Button { moveKey = l.key } label: { Label("Move to…", systemImage: "arrow.up.arrow.down") }
                Button(role: .destructive) { deleteCh = c } label: { Label("Delete channel", systemImage: "trash") }
            }
            if let d = l.divider {
                Button { editDivider = DividerEditTarget(container: d.container, containerName: nil, divider: d) } label: { Label("Edit divider", systemImage: "pencil") }
                Button { moveKey = l.key } label: { Label("Move to…", systemImage: "arrow.up.arrow.down") }
                Button(role: .destructive) { deleteDiv = d } label: { Label("Delete divider", systemImage: "trash") }
            }
        } label: {
            HStack(spacing: 10) {
                if let d = l.divider { DividerVisual(style: d.style, label: d.label, emoji: d.emoji, color: d.drawColor, compact: true) }
                else { ClIconView(icon: ChannelIcons.all[l.channel?.iconName ?? ""] ?? .hash, size: 18, color: Cl.Colors.faint); ClText(l.channel?.name ?? "", Cl.Roles.rowTitle) }
                Spacer()
            }
            .padding(.leading, CGFloat(depth) * 20).frame(minHeight: 44).contentShape(Rectangle())
        }
        .accessibilityAction(named: "Move to…") { moveKey = l.key }
    }
    private func subRow(_ s: LayoutSubFfi, _ t: ChannelTreeFfi) -> some View {
        HStack(spacing: 10) {
            Menu { catOptions(s.category, key: s.key, isSub: true) } label: {
                HStack(spacing: 10) {
                    if let g = ChannelIcons.all[s.category.iconName ?? ""] { ClIconView(icon: g, size: 18, color: Cl.Colors.muted) } else { Text(s.category.iconEmoji ?? "📁") }
                    VStack(alignment: .leading) { ClText(s.category.name, Cl.Roles.rowTitle); ClText("Sub-category · \(s.items.filter { $0.channel != nil }.count) channels", Cl.Roles.rowSub, tone: .tertiary) }
                    Spacer()
                }
                .frame(minHeight: 52).contentShape(Rectangle())
            }
            CreatePlusButton(serverId: sid, where_: "cat:\(s.category.categoryId)", name: s.category.name, act: acts, size: 18, frame: 44)
        }
        .accessibilityAction(named: "Move to…") { moveKey = s.key }
    }
    /// A native drag inside one section → the core planner: drop next to the row now at the destination.
    private func move(_ t: ChannelTreeFfi, keys: [String], from: IndexSet, to: Int) {
        guard let src = from.first else { return }
        let active = keys[src]
        let after = to > src
        let overIndex = after ? to - 1 : to
        guard overIndex >= 0, overIndex < keys.count, keys[overIndex] != active else { return }
        let over = keys[overIndex]
        guard Core.shared.engine.layoutDropAllowed(serverId: sid, active: active, over: over, after: after) else { FlowSnack.shared.show("It can't go there. Use Move to… for more places."); return }
        flowWrite("Couldn't move that. It's back where it was.") { _ = try await Core.shared.engine.applyLayoutDrop(serverId: sid, active: active, over: over, after: after) }
    }
    private func swapTop(_ t: ChannelTreeFfi, _ i: Int, _ j: Int) {
        var ids = t.categories.map(\.category.categoryId); ids.swapAt(i, j)
        flowWrite("Couldn't move that category.") { try await Core.shared.engine.reorderTopCategories(serverId: sid, ids: ids) }
    }
}

extension View {
    /// An Organise List row in the app's card colours.
    func flowListRow() -> some View { self.listRowBackground(Cl.Colors.abyss).listRowSeparator(.hidden).listRowInsets(EdgeInsets(top: 0, leading: 18, bottom: 0, trailing: 8)) }
}

/// "What these mean": every permission of a list with desktop's description (channel overrides and role permissions).
struct PermissionMeaningsSheet: View {
    let sections: [PermGroupFfi]
    var body: some View {
        NavigationStack {
            FlowForm { ForEach(sections, id: \.title) { sec in FlowSection(title: sec.title) { ForEach(sec.rows, id: \.bit) { r in VStack(alignment: .leading, spacing: 2) { ClText(r.label, Cl.Roles.rowTitle); ClText(r.description, Cl.Roles.caption, tone: .secondary) }.padding(.vertical, 4) } } } }
                .flowTitle("What these mean")
        }.presentationDetents([.medium, .large]).clPopupSurface()
    }
}

/// One permission inside a FlowSection card (channel overrides and role permissions): title (warm when
/// dangerous) with caption lines under it, the segmented control on the right, 48 pt minimum.
struct FlowPermRow<Captions: View, Control: View>: View {
    let title: String
    var danger = false
    @ViewBuilder var captions: () -> Captions
    @ViewBuilder var control: () -> Control
    @Environment(\.dynamicTypeSize) private var typeSize
    var body: some View {
        let texts = VStack(alignment: .leading, spacing: 2) {
            ClText(title, Cl.Roles.rowTitle, tone: danger ? .warm : .body)
            captions()
        }
        // Accessibility sizes: the fixed-size control used to leave the title a sliver and it broke mid-word
        // ("Administrat/or"). The control drops under the text, trailing, instead.
        if typeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 6) {
                texts
                control().frame(maxWidth: .infinity, alignment: .trailing)
            }.padding(.vertical, 6).frame(minHeight: 48)
        } else {
            HStack(spacing: 8) {
                texts
                Spacer(minLength: 4)
                control()
            }.frame(minHeight: 48)
        }
    }
}

/// Deny / Inherit / Allow as three icon buttons (Android's compact ✕ / — / ✓), 44 pt tall.
struct FlowTriSwitch: View {
    let value: Int
    let label: String
    var enabled = true
    let onPick: (Int) -> Void
    var body: some View {
        FlowPermSegments(value: value, label: label, enabled: enabled, options: [(-1, .close, "Deny", Cl.Colors.flash), (0, flowDashIcon, "Inherit", Cl.Colors.muted), (1, .check, "Allow", Cl.Colors.ok)], onPick: onPick)
    }
}

/// role-perms-look: a ROLE permission is on / off, so its control is the same segmented control with two
/// segments — — (not granted by this role, neutral like Inherit) and ✓ (granted, like Allow). No fake third state.
struct FlowOnOffSwitch: View {
    let isOn: Bool
    let label: String
    var enabled = true
    let onChange: (Bool) -> Void
    var body: some View {
        FlowPermSegments(value: isOn ? 1 : 0, label: label, enabled: enabled, options: [(0, flowDashIcon, "Off", Cl.Colors.muted), (1, .check, "On", Cl.Colors.ok)]) { onChange($0 > 0) }
    }
}

private let flowDashIcon = ClIcon(paths: [.init(d: "M6 12L18 12", fill: false, stroke: true)])

/// The permission screens' segmented control: 40 pt icon segments in one bordered surface; value 0 is neutral.
struct FlowPermSegments: View {
    let value: Int
    let label: String
    var enabled = true
    let options: [(Int, ClIcon, String, Color)]
    let onPick: (Int) -> Void
    var body: some View {
        HStack(spacing: 2) {
            ForEach(options.indices, id: \.self) { i in seg(options[i].0, options[i].1, options[i].2, options[i].3) }
        }
        .padding(2)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .opacity(enabled ? 1 : 0.45).allowsHitTesting(enabled)
        .accessibilityElement(children: .contain).accessibilityLabel(label)
    }
    private func seg(_ v: Int, _ icon: ClIcon, _ name: String, _ c: Color) -> some View {
        let on = value == v
        return Button { if !on { UISelectionFeedbackGenerator().selectionChanged(); onPick(v) } } label: {
            ClIconView(icon: icon, size: 16, color: on ? (v == 0 ? Cl.Colors.text : c) : Cl.Colors.faint)
                .frame(width: 40, height: 40)
                .background(on ? (v == 0 ? Cl.Colors.raise : c.opacity(0.16)) : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on && v != 0 ? c.opacity(0.6) : .clear, lineWidth: 1))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name).accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
    }
}
