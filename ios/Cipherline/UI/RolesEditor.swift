import SwiftUI

private let presetColors = ["#25E0C8", "#FF6B5E", "#5865F2", "#23CF65", "#F5A623", "#A855F7", "#EC4899", "#64748B"]

func colorFromHex(_ hex: String?) -> Color? {
    guard let h = hex?.replacingOccurrences(of: "#", with: ""), let v = UInt32(h, radix: 16) else { return nil }
    return Color(red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
}

/// Desktop Roles tab (see Android RolesEditor.kt): the list (highest position first, @everyone
/// last) with "+ New"; per role Display, Permissions (own / via @everyone) and Members editors.
struct RolesPage: View {
    let server: ServerFfi
    var title = "Roles"
    var onBack: () -> Void = {}
    @ObservedObject private var core = Core.shared
    @State private var roles: [AdminRoleFfi]
    @State private var loaded: Bool
    @State private var failed: String?
    @State private var selectedId: String?
    @State private var newName: String?
    @State private var error: String?
    private let canManage: Bool

    init(server: ServerFfi, title: String = "Roles", onBack: @escaping () -> Void = {}) {
        self.server = server; self.title = title; self.onBack = onBack
        let r = Core.shared.engine.adminRoles(serverId: server.serverId)
        _roles = State(initialValue: r); _loaded = State(initialValue: !r.isEmpty)
        canManage = Core.shared.engine.serverSettingsAccess(serverId: server.serverId).roles
    }

    @State private var roleDirty = false
    @State private var askDiscard = false
    @State private var roleQuery = ""

    private func closeRole() { if roleDirty { askDiscard = true } else { selectedId = nil } }

    var body: some View {
        VStack(spacing: 0) {
        ClTopBar(title: title, subtitle: server.name, onBack: onBack) { EmptyView() }
        AdminPage {
            if let failed { ClText(failed, Cl.Roles.bodySm, tone: .careful) }
            if !loaded { ClText("Loading roles…", Cl.Roles.caption, tone: .tertiary) }
            ClText("Select a role to edit it", Cl.Roles.caption, tone: .tertiary)
            let draggable = roles.filter { !$0.isEveryone }
            // Role search (RoleSearchRule): over the threshold. Moving up / down stays on the whole list.
            if RoleSearchRule.show(roles.count) { RoleSearchField(count: roles.count, query: $roleQuery) }
            let shownRoles = RoleSearchRule.filter(roles, roleQuery, name: { $0.isEveryone ? "@everyone" : $0.name })
            if shownRoles.isEmpty && !roles.isEmpty { NoRolesMatch(query: roleQuery) }
            ForEach(shownRoles, id: \.roleId) { r in
                let idx = draggable.firstIndex { $0.roleId == r.roleId }
                HStack(spacing: 0) {
                    ClListRow(title: r.isEveryone ? "@everyone" : r.name, subtitle: r.isEveryone ? "Default role" : "Server role", chevron: true, onTap: { selectedId = r.roleId }) {
                        RoleRowLeading(serverId: server.serverId, role: r, reserve: roles.contains { $0.icon != nil })
                    }
                    if canManage, !r.isEveryone, let idx {
                        ClIconButton(icon: .chevronUp, label: "Move \(r.name) up", enabled: idx > 0) { move(r, idx - 1) }
                        ClIconButton(icon: .chevronDown, label: "Move \(r.name) down", enabled: idx < draggable.count - 1) { move(r, idx + 1) }
                    }
                }
            }
            if canManage {
                if newName == nil { ClButton("New", variant: .ghost, size: .sm, icon: .plus) { newName = "" } }
                else {
                    ClInput(text: Binding(get: { newName ?? "" }, set: { newName = String(plainText($0).prefix(50)) }), placeholder: "Role name…")
                    HStack(spacing: 8) {
                        ClButton("Create", size: .sm, enabled: !(newName ?? "").trimmingCharacters(in: .whitespaces).isEmpty) { create() }
                        ClButton("Cancel", variant: .ghost, size: .sm) { newName = nil }
                    }
                }
            } else { ClText("You don't have permission to manage roles. Showing them read-only.", Cl.Roles.caption, tone: .tertiary) }
            if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        // role-perms-look: a role's editor is its own pushed page (Android PushPage twin) drawn like the channel
        // permission pages. Back with unsaved permission changes asks first (Android G54).
        .clPush(item: Binding(get: { roles.first { $0.roleId == selectedId } }, set: { if $0 == nil { selectedId = nil } }), onHeldBack: { askDiscard = true }) { sel in
            RoleEditor(server: server, role: sel, all: roles, canManage: canManage, onBack: closeRole, onDeleted: { roleDirty = false; selectedId = nil }, onDirty: { roleDirty = $0 })
                .confirmationDialog("Discard changes?", isPresented: $askDiscard, titleVisibility: .visible) {
                    Button("Discard", role: .destructive) { roleDirty = false; selectedId = nil }
                } message: { Text("You have unsaved permission changes. They will be lost if you leave.") }
        }
        .task(id: server.serverId) {
            do { roles = try await core.engine.refreshAdminRoles(serverId: server.serverId); failed = nil } catch { failed = errorText(error) }
            loaded = true
        }
        .onReceive(core.events) { e in if case .serversChanged = e { roles = core.engine.adminRoles(serverId: server.serverId) } }
    }

    private func move(_ r: AdminRoleFfi, _ to: Int) {
        Task { do { try await core.engine.moveRole(serverId: server.serverId, roleId: r.roleId, toIndex: UInt32(max(0, to))) } catch { self.error = errorText(error) } }
    }

    private func create() {
        guard let n = newName else { return }
        Task {
            do { let r = try await core.engine.createRole(serverId: server.serverId, name: n); selectedId = r.roleId; newName = nil; error = nil }
            catch { self.error = errorText(error) }
        }
    }
}

private struct RoleEditor: View {
    let server: ServerFfi
    let role: AdminRoleFfi
    let all: [AdminRoleFfi]
    let canManage: Bool
    let onBack: () -> Void
    let onDeleted: () -> Void
    let onDirty: (Bool) -> Void
    @Environment(\.pageMotion) private var pageMotion
    @State private var name: String
    @State private var hex: String
    @State private var bits: UInt64
    @State private var error: String?
    @State private var saving = false
    @State private var confirmDelete = false
    @State private var meanings = false
    @State private var preview: Set<String> = []
    @State private var previewQuery = ""
    private let groups = permissionGroups()

    init(server: ServerFfi, role: AdminRoleFfi, all: [AdminRoleFfi], canManage: Bool, onBack: @escaping () -> Void, onDeleted: @escaping () -> Void, onDirty: @escaping (Bool) -> Void) {
        self.server = server; self.role = role; self.all = all; self.canManage = canManage; self.onBack = onBack; self.onDeleted = onDeleted; self.onDirty = onDirty
        _name = State(initialValue: role.name); _hex = State(initialValue: role.colorHex ?? ""); _bits = State(initialValue: UInt64(role.permissions) ?? 0)
    }

    private var sid: String { server.serverId }
    private var readOnlyDisplay: Bool { !canManage || role.isEveryone }
    private var everyoneBits: UInt64 { UInt64(all.first(where: \.isEveryone)?.permissions ?? "0") ?? 0 }
    private var ownBits: UInt64 { UInt64(role.permissions) ?? 0 }
    private var permsDirty: Bool { bits != ownBits }

    private func patch(_ f: @escaping () async throws -> Void) { Task { error = nil; do { try await f() } catch { self.error = errorText(error) } } }

    var body: some View {
        let nameDirty = name.trimmingCharacters(in: .whitespaces) != role.name && !name.trimmingCharacters(in: .whitespaces).isEmpty
        // dividers-roles (owner 2026-11-19): where every ON permission comes
        // from — computed by the core with the server's resolver (cl_sync::role_inheritance). A role inherits
        // only from @everyone; roles below pass nothing up; several roles combine (previewable).
        let lines = Dictionary(uniqueKeysWithValues: Core.shared.engine.rolePermissionLines(serverId: sid, roleId: role.roleId, draftBits: bits, preview: Array(preview)).map { ($0.bit, $0) })
        let others = all.filter { !$0.isEveryone && $0.roleId != role.roleId }.sorted { $0.position > $1.position }
        VStack(spacing: 0) {
            ClTopBar(title: role.name, subtitle: server.name, onBack: onBack) {
                ClIconButton(icon: .info, label: "What do these mean?") { meanings = true }
            }
            FlowForm {
                if !canManage { HStack(spacing: 8) { ClIconView(icon: .lock, size: 16, color: Cl.Colors.glow); ClText("You don't have permission to manage roles. Showing them read-only.", Cl.Roles.bodySm, tone: .warm) }.padding(.horizontal, 6) }
                // Desktop role hero: the role's icon beside its name; with none, the role's shield in its colour.
                FlowHeaderCard(name: role.name.hasPrefix("@") ? role.name : "@\(role.name)", line: role.isEveryone ? "Default role" : "Server role", icon: .shield, tint: colorFromHex(role.colorHex),
                               custom: role.icon.map { AnyView(RoleIconBadge(serverId: sid, icon: $0, size: 28)) })
                FlowSection(title: "Role Name", footer: role.isEveryone ? "@everyone is the default role and cannot be renamed." : nil) {
                    VStack(alignment: .leading, spacing: 8) {
                        ClInput(text: $name, placeholder: "role name", enabled: !readOnlyDisplay).onChange(of: name) { name = String(plainText($0).prefix(50)) }
                        if nameDirty && !readOnlyDisplay { ClButton("Save name", size: .sm) { patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: name.trimmingCharacters(in: .whitespaces), colorHex: nil, permissions: nil, mentionable: nil, hoisted: nil) } } }
                    }.padding(.vertical, 8)
                }
                if !role.isEveryone {
                    FlowSection(title: "Role Color", footer: role.colorHex.map { "Selected: \($0) · member names use the highest role's color" } ?? "No color") {
                        VStack(alignment: .leading, spacing: 10) {
                            FlowChipWrap(spacing: 10) {
                                Button { hex = ""; patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: "", permissions: nil, mentionable: nil, hoisted: nil) } } label: {
                                    Circle().strokeBorder(role.colorHex == nil ? Cl.Colors.text : Cl.Colors.borderStrong, lineWidth: 2).frame(width: 30, height: 30).overlay(ClText("∅", Cl.Roles.caption, tone: .tertiary))
                                }.buttonStyle(.plain).disabled(readOnlyDisplay).padding(.bottom, 8)
                                ForEach(presetColors, id: \.self) { c in
                                    let active = role.colorHex?.lowercased() == c.lowercased()
                                    Button { hex = c.lowercased(); patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: c, permissions: nil, mentionable: nil, hoisted: nil) } } label: {
                                        Circle().fill(colorFromHex(c)!).frame(width: 30, height: 30).overlay(Circle().strokeBorder(active ? Cl.Colors.text : Color.clear, lineWidth: 2))
                                    }.buttonStyle(.plain).disabled(readOnlyDisplay).padding(.bottom, 8)
                                }
                            }
                            ClInput(text: $hex, label: "Custom colour (#rrggbb)", placeholder: "#25e0c8", enabled: !readOnlyDisplay)
                            let valid = hex.trimmingCharacters(in: .whitespaces).range(of: "^#?[0-9a-fA-F]{6}$", options: .regularExpression) != nil
                            if !readOnlyDisplay && !hex.isEmpty && hex.lowercased() != role.colorHex?.lowercased() {
                                ClButton("Use this colour", size: .sm, enabled: valid) { patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: hex.trimmingCharacters(in: .whitespaces), permissions: nil, mentionable: nil, hoisted: nil) } }
                            }
                        }.padding(.vertical, 8)
                    }
                }
                // Gradient role colours (desktop RoleDisplayEditor "Gradient" card, hidden for @everyone): a second colour the names fade into.
                if !role.isEveryone { RoleGradientSection(serverId: sid, role: role, presets: presetColors, enabled: !readOnlyDisplay) { b in patch(b) } }
                // Desktop: the icon picker is hidden for @everyone (it cannot have one).
                if !role.isEveryone { RoleIconSection(serverId: sid, role: role, enabled: !readOnlyDisplay) }
                FlowSection(title: "Options") {
                    optionRow("Allow anyone to @mention this role", Binding(get: { role.mentionable }, set: { v in patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: nil, permissions: nil, mentionable: v, hoisted: nil) } }))
                    optionRow("Show members separately in the member list", Binding(get: { role.hoisted }, set: { v in patch { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: nil, permissions: nil, mentionable: nil, hoisted: v) } }))
                }
                if bits & 1 == 1 {
                    FlowSection(danger: true) {
                        VStack(alignment: .leading, spacing: 4) {
                            ClText("Administrator bypasses every other permission.", Cl.Roles.rowTitle, tone: .careful)
                            ClText("Members in this role can do anything in the server. Grant carefully.", Cl.Roles.caption, tone: .secondary)
                        }.padding(.vertical, 6)
                    }
                }
                if !role.isEveryone && !others.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        FlowLabel(text: "Preview a member who also has")
                        if RoleSearchRule.show(others.count) { RoleSearchField(count: others.count, query: $previewQuery) }
                        let shownOthers = RoleSearchRule.filter(others, previewQuery, name: { $0.name }, keep: { preview.contains($0.roleId) })
                        if shownOthers.isEmpty { NoRolesMatch(query: previewQuery) }
                        FlowChipWrap(spacing: 6) {
                            ForEach(shownOthers, id: \.roleId) { o in
                                let on = preview.contains(o.roleId)
                                let tint = colorFromHex(o.colorHex) ?? Cl.Colors.muted
                                // The channel pages' chip (FlowChip geometry) carrying the role's own colour.
                                Button { if on { preview.remove(o.roleId) } else { preview.insert(o.roleId) } } label: {
                                    HStack(spacing: 6) {
                                        if on { ClIconView(icon: .check, size: 13, color: tint, strokeWidth: 3) } else { Circle().fill(tint).frame(width: 8, height: 8) }
                                        ClText("@" + o.name, Cl.Roles.label, tone: on ? .body : .secondary, lines: 1)
                                    }
                                    .padding(.horizontal, 12).padding(.vertical, 9)
                                    .background(on ? tint.opacity(0.16) : Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                                    .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(on ? tint : Cl.Colors.border, lineWidth: on ? 1.5 : 1))
                                    .frame(minHeight: 48).contentShape(Rectangle())
                                }
                                .buttonStyle(.plain).accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
                            }
                        }
                        ClText(preview.isEmpty ? "Pick roles to see what someone holding them as well would get." : "Showing a member with @\(role.name)" + others.filter { preview.contains($0.roleId) }.map { " + @\($0.name)" }.joined() + ".", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 6)
                    }
                }
                ForEach(groups, id: \.title) { g in
                    let own = g.rows.filter { chipState(roleBits: bits, everyoneBits: everyoneBits, bit: $0.bit, isEveryoneRole: role.isEveryone).own }.count
                    let inherited = g.rows.filter { lines[$0.bit].map { $0.effective && !$0.own } == true }.count
                    // Section header like the channel pages (small uppercase title); the counts sit at its right end.
                    VStack(alignment: .leading, spacing: 6) {
                    let note = "\(own) on here" + (inherited > 0 ? " · \(inherited) inherited" : "")
                    // The title is never squeezed: at large text sizes the counts go under it.
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) {
                            FlowLabel(text: g.title).fixedSize()
                            Spacer(minLength: 8)
                            ClText(note, Cl.Roles.caption, tone: .tertiary, lines: 1).fixedSize().padding(.trailing, 6)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            FlowLabel(text: g.title)
                            ClText(note, Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 6)
                        }
                    }
                    FlowSection {
                        ForEach(g.rows, id: \.key) { row in
                            let st = chipState(roleBits: bits, everyoneBits: everyoneBits, bit: row.bit, isEveryoneRole: role.isEveryone)
                            // Row anatomy of the channel permission pages: title, the result in words (the danger
                            // warning stays on screen; where an ON permission comes from), the control on the right.
                            FlowPermRow(title: row.label, danger: row.danger) {
                                if row.danger { ClText(row.description, Cl.Roles.caption, tone: .careful) }
                                if let l = lines[row.bit] { SourceLine(line: l) }
                            } control: {
                                FlowOnOffSwitch(isOn: st.own, label: row.label, enabled: canManage) { _ in bits = togglePermissionBit(bits: bits, bit: row.bit) }
                            }
                        }
                    }
                    }
                }
                RoleMembers(serverId: sid, role: role, canManage: canManage, onError: { error = $0 })
                if canManage && !role.isEveryone {
                    FlowSection(danger: true) { Button { confirmDelete = true } label: { FlowValueRow(title: "Delete Role", icon: .delete, danger: true) }.buttonStyle(.plain) }
                }
                if !(permsDirty && canManage), let error { ClText(error, Cl.Roles.bodySm, tone: .careful).padding(.horizontal, 6) }
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        // The sticky save bar of the channel permission pages: count · Reset · Save, in the thumb zone.
        .safeAreaInset(edge: .bottom) { if permsDirty && canManage { saveBar } }
        .onChange(of: permsDirty) { onDirty($0) }
        // Swipe-back with unsaved permission changes: the page stack asks this at the moment the swipe commits (a live read of the
        // draft, not a flag pushed up through the parent's re-render) and springs back instead of closing.
        .onAppear { pageMotion?.holdProbe = { permsDirty && canManage } }
        .onDisappear { onDirty(false); pageMotion?.holdProbe = nil }
        .sheet(isPresented: $meanings) { PermissionMeaningsSheet(sections: groups) }
        .confirmationDialog("Delete \"\(role.name)\"?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete Role", role: .destructive) { Task { do { try await Core.shared.engine.deleteRole(serverId: sid, roleId: role.roleId); onDeleted() } catch { self.error = errorText(error) } } }
        } message: { Text("This role will be permanently removed and unassigned from all members.") }
    }

    private func optionRow(_ title: String, _ isOn: Binding<Bool>) -> some View {
        HStack(spacing: 12) {
            ClText(title, Cl.Roles.rowTitle, tone: readOnlyDisplay ? .tertiary : .body).frame(maxWidth: .infinity, alignment: .leading)
            ClToggle(isOn: isOn, enabled: !readOnlyDisplay).environment(\.clRowLabel, title)
        }
    }

    @ViewBuilder private var buttons: some View {
        ClButton("Reset", variant: .ghost, enabled: !saving) { bits = ownBits }
        ClButton(saving ? "Saving…" : "Save", enabled: !saving, loading: saving) {
            saving = true; error = nil
            Task { do { try await Core.shared.engine.updateRole(serverId: sid, roleId: role.roleId, name: nil, colorHex: nil, permissions: bits, mentionable: nil, hoisted: nil) } catch { self.error = errorText(error) }; saving = false }
        }
    }

    private var saveBar: some View {
        let changes = (bits ^ ownBits).nonzeroBitCount
        return FlowBottomBar {
            VStack(alignment: .leading, spacing: 6) {
                if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                let count = ClText("\(changes) change\(changes == 1 ? "" : "s")", Cl.Roles.bodySm, tone: .secondary, lines: 1).fixedSize()
                // At large text sizes the count takes its own line instead of squeezing the buttons.
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { count; Spacer(); buttons }
                    VStack(alignment: .leading, spacing: 6) { count; HStack(spacing: 8) { Spacer(); buttons } }
                }
            }
        }
    }
}

/// Desktop RoleMembersEditor: members with the role (remove), then add from the rest (search).
private struct RoleMembers: View {
    let serverId: String
    let role: AdminRoleFfi
    let canManage: Bool
    let onError: (String) -> Void
    @ObservedObject private var core = Core.shared
    @State private var members: [RosterMemberFfi] = []
    @State private var query = ""

    private func label(_ m: RosterMemberFfi) -> String { m.nickname ?? m.username }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if role.isEveryone { FlowSection(title: "Members") { ClText("All members have @everyone", Cl.Roles.rowTitle) } }
            else {
                let with = members.filter { $0.roleIds.contains(role.roleId) }
                let without = members.filter { !$0.roleIds.contains(role.roleId) && (query.isEmpty || label($0).localizedCaseInsensitiveContains(query) || $0.username.localizedCaseInsensitiveContains(query)) }
                if with.isEmpty { FlowLabel(text: "Members with this role · 0") }
                else {
                    FlowSection(title: "Members with this role · \(with.count)") {
                        ForEach(with, id: \.userId) { m in
                            HStack { ClText(label(m), Cl.Roles.rowTitle, lines: 1); Spacer()
                                if canManage { ClButton("Remove", variant: .link, size: .sm) { assign(m, false) } } }
                        }
                    }
                }
                if canManage {
                    VStack(alignment: .leading, spacing: 8) {
                        ClSearchField(text: $query, placeholder: "Search members…")
                        if without.isEmpty { ClText(query.isEmpty ? "All members already have this role." : "No members match that search.", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 6) }
                        else {
                            FlowSection {
                                ForEach(Array(without.prefix(40)), id: \.userId) { m in
                                    HStack { ClText(label(m), Cl.Roles.rowTitle, lines: 1); Spacer()
                                        ClButton("Add", variant: .ghost, size: .sm) { assign(m, true) } }
                                }
                            }
                        }
                    }
                }
            }
        }
        .task(id: role.roleId) {
            members = core.engine.rosterMembers(serverId: serverId)
            try? await core.engine.refreshRoster(serverId: serverId)
            members = core.engine.rosterMembers(serverId: serverId)
        }
        .onReceive(core.events) { e in if case .serversChanged = e { members = core.engine.rosterMembers(serverId: serverId) } }
    }

    private func assign(_ m: RosterMemberFfi, _ on: Bool) {
        Task { do { try await core.engine.assignRole(serverId: serverId, userId: m.userId, roleId: role.roleId, assign: on) } catch { onError(errorText(error)) } }
    }
}

/// Under a permission: where it is ON from when this role doesn't set it itself — the channel page's caption
/// (same type, same green, one line) in the channel page's words (core `describe_reason`): "Allowed by @everyone",
/// "Allowed by @Helper role", "Allowed by Administrator" (owner 2026-11-19). Nothing when this role sets it, or when it is off.
func roleSourceCaption(_ l: RolePermLineFfi) -> String? {
    if l.own || !l.effective { return nil }
    func at(_ n: String) -> String { n.hasPrefix("@") ? n : "@" + n }
    switch l.source {
    case "everyone": return "Allowed by @everyone"
    case "role": return l.sourceName.map { "Allowed by \(at($0)) role" }
    case "admin": return "Allowed by Administrator"
    default: return nil
    }
}

private struct SourceLine: View {
    let line: RolePermLineFfi
    var body: some View {
        if let text = roleSourceCaption(line) { ClText("✓ " + text, Cl.Roles.caption, tone: .ok, lines: 1) }
    }
}

/// The role list row's leading mark: the colour dot, then (desktop role dropdown) the role's own icon at 14 px; decorative, the name is the row
/// title. `reserve`: some role in the list has an icon, so a role without one keeps the slot and every title lines up.
struct RoleRowLeading: View {
    let serverId: String
    let role: AdminRoleFfi
    var reserve = false
    @ScaledMetric(relativeTo: .body) private var slot: CGFloat = 14
    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(roleSwatch(colorFromHex(role.colorHex), role.secondaryHex, fallback: Cl.Colors.faint)).frame(width: 14, height: 14)
            if let ic = role.icon { RoleIconBadge(serverId: serverId, icon: ic, size: 14, decorative: true) }
            else if reserve { Color.clear.frame(width: min(slot, 28), height: 14) }
        }
    }
}
