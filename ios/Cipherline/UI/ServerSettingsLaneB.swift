import SwiftUI
import PhotosUI

// Audit lane B's settings tabs (desktop ServerSettingsModal: Members, Invites, Emojis, Bans, Audit
// Log). Lane A's settings shell (ServerSettings) hosts these tabs. Every tab is gated by the cached
// server access — a UX mirror; the server enforces.

struct SrvCard<Content: View>: View {
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 4) { content() }
            .frame(maxWidth: .infinity, alignment: .leading).padding(12)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
    }
}

// MARK: Members

/// Desktop MembersTab: search, then per member Mute / Kick / Ban (+ Transfer for the owner); roles and nickname through the member sheet.
struct ServerMembersTab: View {
    let serverId: String
    @ObservedObject private var core = Core.shared
    @State private var query = ""
    @State private var version = 0
    @State private var loading = true
    @State private var sheetFor: String?
    var body: some View {
        let _ = version
        let members = core.engine.srvMembersFlat(serverId: serverId, query: query)
        let roles = core.engine.srvRoles(serverId: serverId)
        let access = core.engine.srvAccess(serverId: serverId)
        let serverName = core.engine.servers()?.first { $0.serverId == serverId }?.name ?? "this server"
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ClInput(text: $query, placeholder: "Search members…")
                if loading && members.isEmpty { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(20) }
                ForEach(members, id: \.userId) { m in
                    Button { sheetFor = m.userId } label: {
                        SrvCard {
                            HStack(spacing: 10) {
                                ClAvatar(id: m.userId, name: m.username, size: 32)
                                VStack(alignment: .leading, spacing: 0) {
                                    ClText(m.username.isEmpty ? "Unknown User" : m.username, Cl.Roles.rowTitle, lines: 1)
                                    if let n = m.nickname { ClText("aka \(n)", Cl.Roles.caption, tone: .tertiary, lines: 1) }
                                    if m.isMuted, let u = m.mutedUntil { ClText("Muted until \(srvLocalDate(u, time: true))", Cl.Roles.caption, tone: .warm) }
                                    // Desktop MemberRoleChipRow: up to 3 role chips (colour dot, the role's own icon, name) + "+N".
                                    MemberRoleChips(serverId: serverId, roles: roles, roleIds: m.roleIds)
                                }
                                Spacer(minLength: 0)
                                if m.isOwner { ClChip(label: "Owner", tone: .warm, icon: .crown) }
                            }
                        }
                    }.buttonStyle(.plain)
                }
                if !loading && members.isEmpty { ClText("No members found.", Cl.Roles.caption, tone: .tertiary).padding(.vertical, 20) }
            }.padding(16)
        }
        .task {
            try? await core.engine.srvMembersRefresh(serverId: serverId, channelId: nil)
            _ = try? await core.engine.srvAccessRefresh(serverId: serverId)
            loading = false; version += 1
        }
        .onReceive(core.events) { e in if case .ownDataChanged(let slot) = e, slot == "server_members" { version += 1 } }
        .sheet(item: Binding(get: { sheetFor.flatMap { id in members.first { $0.userId == id } }.map { SrvSheetItem(id: $0.userId, member: $0) } }, set: { if $0 == nil { sheetFor = nil } })) { item in ClPopupHost {
            MemberSheet(serverId: serverId, serverName: serverName, m: item.member, access: access, tab: true).clFitSheet()   // content-sized (Android wraps)
        } }
    }
}

// MARK: Bans

struct ServerBansTab: View {
    let serverId: String
    @State private var bans: [SrvBanFfi]?
    @State private var error: String?
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                if let l = bans {
                    if l.isEmpty { ClText("No banned members.", Cl.Roles.body, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 28) }
                    ForEach(l, id: \.userId) { b in
                        SrvCard {
                            HStack(spacing: 10) {
                                VStack(alignment: .leading, spacing: 0) {
                                    ClText(b.name, Cl.Roles.rowTitle, lines: 1)
                                    if let r = b.reason { ClText("Reason: \(r)", Cl.Roles.caption, tone: .tertiary, lines: 2) }
                                    ClText(srvLocalDate(b.bannedAt), Cl.Roles.caption, tone: .tertiary)
                                }
                                Spacer(minLength: 0)
                                ClButton("Unban", variant: .ghost, size: .sm) {
                                    Task { do { try await Core.shared.engine.srvUnban(serverId: serverId, userId: b.userId); bans = bans?.filter { $0.userId != b.userId } } catch { self.error = errorText(error) } }
                                }
                            }
                        }
                    }
                } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(20) }
            }.padding(16)
        }
        .task { do { bans = try await Core.shared.engine.srvBans(serverId: serverId) } catch { self.error = errorText(error); bans = bans ?? [] } }
    }
}

// MARK: Audit log

struct ServerAuditLogTab: View {
    let serverId: String
    @State private var entries: [SrvAuditFfi] = []
    @State private var loading = true
    @State private var more = false
    @State private var error: String?

    private func load(before: String?) {
        loading = true
        Task {
            do {
                let page = try await Core.shared.engine.srvAudit(serverId: serverId, before: before)
                if before == nil { entries = page } else { entries += page }
                more = page.count == 50
            } catch { self.error = errorText(error) }
            loading = false
        }
    }
    private func tone(_ t: String) -> ClTone { switch t { case "flash": return .careful; case "ok": return .ok; case "glow": return .warm; case "lume": return .accent; default: return .secondary } }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                ForEach(entries, id: \.id) { e in
                    SrvCard {
                        HStack(spacing: 8) { ClText(e.action, Cl.Roles.rowTitle, tone: tone(e.tone)); ClText(srvLocalDateTime(e.createdAt), Cl.Roles.caption, tone: .tertiary) }
                        ClText("actor: \(e.actor)" + (e.target.map { " · target: \($0)" } ?? ""), Cl.Roles.caption, tone: .secondary, lines: 2)
                    }
                }
                if entries.isEmpty && !loading { ClText("No audit log entries yet.", Cl.Roles.body, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 28) }
                if loading && entries.isEmpty { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(20) }
                if more { ClButton("Load more", variant: .ghost, loading: loading, fullWidth: true) { if let l = entries.last { load(before: l.createdAt) } } }
            }.padding(16)
        }
        .task { load(before: nil) }
    }
}

// MARK: Invites

/// Desktop InvitesTab: "Create Invite" with max uses / expiry, then every invite ever made —
/// expired and exhausted ones struck through — with a join log, copy and revoke.
struct ServerInvitesTab: View {
    let serverId: String
    @State private var invites: [SrvInviteFfi]?
    @State private var error: String?
    @State private var expiry: Int64 = 604800
    @State private var uses: Int64 = -1
    @State private var customExpiry = "1"
    @State private var customUnit = "days"
    @State private var customUses = "10"
    @State private var creating = false
    @State private var copied: String?
    @State private var openUses: String?
    @State private var useLog: [String: [SrvInviteUseFfi]] = [:]

    /// srv-settings #162: Who joined · Copy · Revoke — side by side when they fit, else stacked (three buttons overflowed a phone's line).
    @ViewBuilder private func inviteButtons(_ inv: SrvInviteFfi) -> some View {
            ClButton("Who joined", variant: .ghost, size: .sm, icon: .users) {
                openUses = openUses == inv.code ? nil : inv.code
                if useLog[inv.code] == nil { Task { useLog[inv.code] = (try? await Core.shared.engine.srvInviteUses(serverId: serverId, code: inv.code)) ?? [] } }
            }
            ClButton(copied == inv.code ? "Copied" : "Copy", variant: .ghost, size: .sm, icon: .copy) { UIPasteboard.general.string = inv.link; copied = inv.code }
            ClButton("Revoke", variant: .danger, size: .sm, icon: .trash) {
                Task { do { try await Core.shared.engine.srvInviteRevoke(serverId: serverId, code: inv.code); invites = invites?.filter { $0.code != inv.code } } catch { self.error = errorText(error) } }
            }
    }

    private func load() async { do { invites = try await Core.shared.engine.srvInvites(serverId: serverId) } catch { self.error = errorText(error); invites = invites ?? [] } }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                SrvCard {
                    ClText("Create Invite", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                    InviteLimitPickers(expiry: $expiry, uses: $uses, customExpiry: $customExpiry, customUnit: $customUnit, customUses: $customUses)
                    ClButton("Generate", size: .sm, loading: creating) {
                        creating = true; error = nil
                        Task {
                            do { _ = try await Core.shared.engine.srvInviteCreate(serverId: serverId, expiresInSeconds: srvResolveExpiry(expiry, customExpiry, customUnit), maxUses: srvResolveUses(uses, customUses)) } catch { self.error = errorText(error) }
                            await load(); creating = false
                        }
                    }.padding(.top, 4)
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                ClText("All Invites" + ((invites?.isEmpty == false) ? " (\(invites!.count))" : ""), Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                if let l = invites {
                    if l.isEmpty { ClText("No active invites.", Cl.Roles.body, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 24) }
                    ForEach(l, id: \.code) { inv in
                        let dead = inv.state != "active"
                        SrvCard {
                            ClText("cipherline.chat/invite/\(inv.code)" + (dead ? "  ·  \(inv.state.capitalized)" : ""), Cl.Roles.rowSub, tone: dead ? .tertiary : .accent, lines: 1)
                            ClText("Created by \(inv.inviter) · \(inv.uses)\(inv.maxUses.map { "/\($0)" } ?? "") uses" + (inv.expiresAt.map { " · " + (inv.state == "expired" ? "Expired" : "Expires \(srvLocalDate($0))") } ?? "") + " · \(inv.createdAgo)", Cl.Roles.caption, tone: .tertiary)
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 8) { inviteButtons(inv) }
                                VStack(alignment: .leading, spacing: 8) { inviteButtons(inv) }
                            }
                            if openUses == inv.code {
                                if let log = useLog[inv.code] {
                                    if log.isEmpty { ClText("No one has joined via this invite yet.", Cl.Roles.caption, tone: .tertiary) }
                                    ForEach(Array(log.enumerated()), id: \.offset) { _, u in HStack { ClText(u.user, Cl.Roles.bodySm); Spacer(); ClText(u.ago, Cl.Roles.caption, tone: .tertiary) } }
                                } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary) }
                            }
                        }
                    }
                } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(20) }
            }.padding(16)
        }
        .task { await load() }
    }
}

// MARK: Emojis

/// Desktop EmojisTab: Add an emoji (JPG/PNG/WEBP/GIF up to 5 MB — the server crops to a 128 px
/// square, so nothing is resized here), the storage line, then every server emoji with inline
/// rename and delete.
struct ServerEmojisTab: View {
    let serverId: String
    @ObservedObject private var core = Core.shared
    @State private var version = 0
    @State private var access: ServerAccessFfi
    @State private var quota: SrvEmojiQuotaFfi?
    @State private var photos: [PhotosPickerItem] = []
    @State private var bulk: [Data]?
    @State private var pending: (data: Data, file: String)?
    @State private var name = ""
    @State private var uploading = false
    @State private var renaming: String?
    @State private var renameValue = ""
    @State private var error: String?

    init(serverId: String) { self.serverId = serverId; _access = State(initialValue: Core.shared.engine.srvAccess(serverId: serverId)) }

    private func loadQuota() { Task { quota = await core.engine.srvEmojiQuota(serverId: serverId) } }

    var body: some View {
        let _ = version
        let list: [ServerEmojiFfi]? = core.engine.serverEmojis(serverId: serverId)
        let atLimit = (list?.count ?? 0) >= 1000
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                if access.tabEmojis {
                    SrvCard {
                        HStack(spacing: 0) {
                            ClText("Add an emoji", Cl.Roles.rowTitle)
                            SdInfoButton(about: "adding an emoji", text: "JPG, PNG, WEBP or GIF (animated too, up to 100 frames), up to 5 MB. Cropped to a square and shrunk to 128 px, so most take only a few KB of server storage. Pick several pictures at once to add them in one go.")
                        }
                        PhotosPicker(selection: $photos, matching: .images) {
                            ClText("Upload", Cl.Roles.actionItem, tone: .accent).padding(.vertical, 6)
                        }.disabled((quota?.full ?? false) || atLimit || uploading)
                        if let q = quota { ClText(q.line, Cl.Roles.caption, tone: .secondary); if q.full { ClText(q.fullMessage, Cl.Roles.caption, tone: .careful) } }
                        if atLimit { ClText("This server has reached its maximum of 1,000 custom emojis. Remove one you no longer use to add another.", Cl.Roles.caption, tone: .careful) }
                        else if (list?.count ?? 0) >= 950 { ClText("This server has \(list?.count ?? 0) custom emojis — close to the maximum of 1,000.", Cl.Roles.caption, tone: .tertiary) }
                        if let p = pending {
                            HStack(spacing: 8) {
                                if let ui = UIImage(data: p.data) { Image(uiImage: ui).resizable().scaledToFill().frame(width: 32, height: 32).clipShape(RoundedRectangle(cornerRadius: 6)) }
                                ClInput(text: Binding(get: { name }, set: { name = srvSanitizeEmojiName(raw: $0) }), placeholder: "emoji_name")
                            }
                            HStack(spacing: 8) {
                                ClButton(uploading ? "Uploading…" : "Add", size: .sm, enabled: !uploading, loading: uploading) {
                                    uploading = true; error = nil
                                    Task {
                                        do { try await core.engine.srvEmojiUpload(serverId: serverId, name: name, bytes: cleanImageBytes(bytes: p.data)); pending = nil } catch { self.error = errorText(error) }
                                        uploading = false; version += 1; loadQuota()
                                    }
                                }
                                ClButton("Cancel", variant: .ghost, size: .sm, enabled: !uploading) { pending = nil }
                            }
                        }
                    }
                }
                if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                if let list {
                    if list.isEmpty { ClText("No custom emojis yet.", Cl.Roles.body, tone: .tertiary, align: .center).frame(maxWidth: .infinity).padding(.vertical, 24) }
                    ForEach(list, id: \.emojiId) { e in
                        SrvCard {
                            HStack(spacing: 10) {
                                ServerEmojiImage(serverId: serverId, id: e.emojiId, name: e.name, size: 32)
                                if renaming == e.emojiId {
                                    ClInput(text: Binding(get: { renameValue }, set: { renameValue = srvSanitizeEmojiName(raw: $0) }))
                                    ClButton("Save", size: .sm) {
                                        Task { do { try await core.engine.srvEmojiRename(serverId: serverId, emojiId: e.emojiId, name: renameValue); renaming = nil; version += 1 } catch { self.error = errorText(error) } }
                                    }
                                    ClButton("Cancel", variant: .ghost, size: .sm) { renaming = nil }
                                } else {
                                    ClText(":\(e.name):", Cl.Roles.rowTitle, lines: 1)
                                    Spacer(minLength: 0)
                                    if access.tabEmojis {
                                        ClButton("Rename", variant: .ghost, size: .sm, icon: .edit) { renaming = e.emojiId; renameValue = e.name }
                                        ClButton(nil, variant: .ghost, size: .sm, icon: .trash, iconOnly: true, accessibilityLabel: "Delete :\(e.name):") {
                                            Task { do { try await core.engine.srvEmojiDelete(serverId: serverId, emojiId: e.emojiId); version += 1; loadQuota() } catch { self.error = errorText(error) } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else { ClText("Loading…", Cl.Roles.caption, tone: .tertiary).padding(20) }
            }.padding(16)
        }
        .task {
            _ = try? await core.engine.refreshServerEmojis(serverId: serverId)
            if let a = try? await core.engine.srvAccessRefresh(serverId: serverId) { access = a }
            version += 1; loadQuota()
        }
        .onReceive(core.events) { e in if case .ownDataChanged(let slot) = e, slot == "server_emojis" { version += 1 } }
        .onChange(of: photos) { items in
            guard !items.isEmpty else { return }
            photos = []
            Task {
                var datas: [Data] = []
                for it in items { if let d = try? await it.loadTransferable(type: Data.self) { datas.append(d) } }
                guard !datas.isEmpty else { error = "Couldn't read that file."; return }
                if datas.count > 1 {
                    // Bulk: first as many as there is room for (1,000 per server), with a plain-words notice for the rest.
                    let room = max(0, 1000 - (core.engine.serverEmojis(serverId: serverId).count))
                    let plan = bulkEmojiPlan(picked: UInt32(datas.count), remaining: UInt32(room), server: true)
                    error = plan.message
                    if plan.accept > 0 { bulk = Array(datas.prefix(Int(plan.accept))) }
                    return
                }
                let d = datas[0]
                if let problem = srvEmojiCheck(bytes: d, name: "emoji", taken: []) { error = problem; return }
                error = nil; pending = (d, "emoji"); name = "emoji"
            }
        }
        .sheet(isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } })) { ClPopupHost {
            if let pics = bulk {
                BulkEmojiSheet(
                    pictures: pics, existingNames: (core.engine.serverEmojis(serverId: serverId) ?? []).map { $0.name }, sanitize: { srvSanitizeEmojiName(raw: $0) },
                    prepare: { d in if let p = srvEmojiCheck(bytes: d, name: "emoji", taken: []) { throw BulkEmojiFailure(errorDescription: p) }; return d },
                    commit: { n, b in try await core.engine.srvEmojiUpload(serverId: serverId, name: n, bytes: cleanImageBytes(bytes: b)) },
                    onClose: { _ in bulk = nil; version += 1; loadQuota() })
            }
        } }
    }
}
