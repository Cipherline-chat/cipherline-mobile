import SwiftUI

#if DEBUG
/// DEBUG only (compiled out of Release): slowmode, age-restricted channels and gradient role colours from canned data, because the
/// shared dev API serves an old monorepo checkout without these fields (docs/handoff/desktop-gaps.md).
/// `-page desktopgaps -screen thread|rejected|gate|gate-error|list|settings|picker|members|profile|editor [-theme light|dark|hc-light]`.
private let dSid = "srv"
private let dPresets = ["#25E0C8", "#FF6B5E", "#5865F2", "#23CF65", "#F5A623", "#A855F7", "#EC4899", "#64748B"]

private func dChannel(_ id: String, _ name: String, unread: UInt32 = 0, slow: UInt32 = 0, age: Bool = false, gated: Bool = false) -> ChannelFfi {
    ChannelFfi(channelId: id, serverId: dSid, kind: "text", name: name, topic: nil, categoryId: nil, iconEmoji: nil, iconName: nil, latestEpoch: 1,
               unread: unread, mentions: 0, badgeCount: unread, badgeQuiet: false, permissions: 0, slowmodeSeconds: slow, ageRestricted: age, ageGated: gated)
}
private func dMember(_ id: String, _ name: String, _ status: String, _ c: String?, _ s: String?) -> SrvMemberFfi {
    SrvMemberFfi(userId: id, username: name.lowercased(), discriminator: nil, nickname: nil, displayName: name, roleIds: [], color: c, status: status, onMobile: false,
                 game: nil, isOwner: false, isMe: false, mutedUntil: nil, isMuted: false, icon: nil, secondaryColor: s)
}
private func dRole(_ id: String, _ name: String, _ c: String?, _ s: String?) -> SrvRoleFfi { SrvRoleFfi(roleId: id, name: name, color: c, position: 1000, hoisted: false, icon: nil, secondaryColor: s) }
private func dAdmin(_ id: String, _ name: String, _ c: String?, _ s: String?) -> AdminRoleFfi {
    AdminRoleFfi(roleId: id, name: name, colorHex: c, position: 1000, permissions: "0", mentionable: false, hoisted: false, isEveryone: false, icon: nil, secondaryHex: s)
}
private let dMod = ChannelModerationFfi(slowmodeSeconds: 30, effectiveSeconds: 30, exempt: false, chip: "30s", chipTitle: "Slowmode: 30 seconds between messages", ageRestricted: true, ageGated: false)

private struct DMessage: View {
    let name: String; let primary: String?; let secondary: String?; let text: String; let time: String
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            ClAvatar(id: name, name: name, size: 36, surface: Cl.Colors.abyss)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    RoleNameText(text: name, role: Cl.Roles.rowTitle, solid: ClTheme.nameColor(primary) ?? Cl.Colors.text, primary: primary, secondary: secondary)
                    ClText(time, Cl.Roles.caption, tone: .tertiary)
                }
                ClText(text, Cl.Roles.body)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14).padding(.vertical, 6)
    }
}

private struct DThread: View {
    var undelivered = false
    @State private var dialog = false
    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "# after-dark", subtitle: "Native Test Server", onBack: {}, titleTrailing: AnyView(ModerationChips(m: dMod))) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    DMessage(name: "Aria", primary: "#25e0c8", secondary: "#a855f7", text: "Slowmode is on for a bit, keep it chill", time: "9:41 PM")
                    DMessage(name: "Bo", primary: "#ff6b5e", secondary: nil, text: "noted", time: "9:42 PM")
                    DMessage(name: "Cleo Gradient Long Name", primary: "#f5a623", secondary: "#ec4899", text: "gradient roles look nice", time: "9:42 PM")
                    DMessage(name: "Dev", primary: nil, secondary: nil, text: undelivered ? "hey all (not delivered)" : "hey all", time: "9:43 PM")
                }.padding(.top, 8)
            }
            SlowmodeStrip(leftMs: 22_400)
            HStack(spacing: 6) {
                ClIconView(icon: .plus, size: 20, color: Cl.Colors.muted).frame(width: 44, height: 44)
                ClText("brb, one sec", Cl.Roles.body).frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 14).padding(.vertical, 11)
                    .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 22)).overlay(RoundedRectangle(cornerRadius: 22).strokeBorder(Cl.Colors.border, lineWidth: 1.5))
                ClIconView(icon: .emoji, size: 20, color: Cl.Colors.muted).frame(width: 44, height: 44)
                SlowmodeSendChip(leftMs: 22_400)
            }
            .padding(.horizontal, 8).padding(.vertical, 6).background(Cl.Colors.abyss)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .onAppear { if undelivered { DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { dialog = true } } }
        .confirmationDialog("Message not delivered", isPresented: $dialog, titleVisibility: .visible) {
            Button("Retry") {}; Button("Discard", role: .destructive) {}; Button("Copy Text") {}
        } message: { Text("\u{201C}hey all\u{201D}\nSlowmode: wait 0:23") }
    }
}

struct DesktopGapsGalleryView: View {
    let screen: String
    @State private var age = true
    var body: some View {
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            switch screen {
            case "thread": DThread()
            case "rejected": DThread(undelivered: true)
            case "gate": AgeGateView(channelName: "after-dark", onBack: {}, confirm: { try await Task.sleep(nanoseconds: 60_000_000_000) })
            case "gate-error": AgeGateView(channelName: "after-dark", onBack: {}, confirm: { throw NSError(domain: "cl", code: 1, userInfo: [NSLocalizedDescriptionKey: "Couldn\u{2019}t save that. Check your connection and try again."]) }, autoConfirm: true)
            case "list":
                VStack(alignment: .leading, spacing: 0) {
                    ClText("Text channels", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true).padding(.horizontal, 20).padding(.top, 16).padding(.bottom, 6)
                    TextChannelRowLabel(c: dChannel("1", "general", unread: 3)).padding(.horizontal, 6)
                    TextChannelRowLabel(c: dChannel("2", "after-dark", age: true, gated: true)).padding(.horizontal, 6)
                    TextChannelRowLabel(c: dChannel("3", "slow-lane", slow: 30)).padding(.horizontal, 6)
                    TextChannelRowLabel(c: dChannel("4", "nsfw-art-and-a-very-long-channel-name", unread: 12, age: true)).padding(.horizontal, 6)
                    Spacer()
                }
            case "settings":
                NavigationStack {
                    FlowForm {
                        FlowHeaderCard(name: "after-dark", line: "Text channel", icon: .hash)
                        ChannelModerationSection(slowmode: 30, ageRestricted: $age) { _ in }
                    }.flowTitle("#after-dark", "Channel settings")
                }
            case "picker":
                NavigationStack { SlowmodePickerList(current: 30) { _ in } }
            case "members":
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 4) {
                        ClText("Online — 3", memberGroupHeaderRole, tone: .tertiary, uppercase: true)
                        SrvMemberRow(serverId: dSid, m: dMember("1", "Aria", "online", "#25e0c8", "#a855f7")) {}
                        SrvMemberRow(serverId: dSid, m: dMember("2", "Cleo Gradient Long Display Name", "online", "#f5a623", "#ec4899")) {}
                        SrvMemberRow(serverId: dSid, m: dMember("3", "Bo", "dnd", "#ff6b5e", nil)) {}
                        ClText("Offline — 1", memberGroupHeaderRole, tone: .tertiary, uppercase: true).padding(.top, 12)
                        SrvMemberRow(serverId: dSid, m: dMember("4", "Fay", "offline", "#25e0c8", "#a855f7")) {}
                    }.padding(16)
                }
            case "profile":
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        MemberMiniProfile(serverId: dSid, m: dMember("1", "Aria", "online", "#25e0c8", "#a855f7"), p: nil,
                                          roles: [dRole("a", "Aurora", "#25E0C8", "#A855F7"), dRole("b", "Sunset", "#F5A623", "#EC4899"), dRole("c", "Solid", "#5865F2", nil), dRole("d", "Member", nil, nil)]) {}
                        VStack(alignment: .leading, spacing: 0) {
                            ClText("Server settings › Members chips", Cl.Roles.caption, tone: .tertiary)
                            MemberRoleChips(serverId: dSid, roles: [dRole("a", "Aurora", "#25E0C8", "#A855F7"), dRole("b", "Sunset", "#F5A623", "#EC4899"), dRole("c", "Solid", "#5865F2", nil)], roleIds: ["a", "b", "c"])
                        }
                        VStack(spacing: 8) {
                            ForEach([dAdmin("a", "Aurora", "#25e0c8", "#a855f7"), dAdmin("b", "Sunset", "#f5a623", "#ec4899"), dAdmin("c", "Solid", "#5865f2", nil)], id: \.roleId) { r in
                                ClListRow(title: r.name, subtitle: "Server role", chevron: true, onTap: {}) { RoleRowLeading(serverId: dSid, role: r) }
                            }
                        }
                    }.padding(16)
                }
            default: // editor
                NavigationStack {
                    FlowForm {
                        RoleGradientSection(serverId: dSid, role: dAdmin("a", "Aurora", "#25e0c8", "#a855f7"), presets: dPresets) { _ in }
                        RoleGradientSection(serverId: dSid, role: dAdmin("b", "Plain", "#5865f2", nil), presets: dPresets) { _ in }
                        RoleGradientSection(serverId: dSid, role: dAdmin("c", "No colour", nil, nil), presets: dPresets) { _ in }
                    }.flowTitle("Aurora", "Native Test Server")
                }
            }
        }
        .onAppear { if let t = UserDefaults.standard.string(forKey: "theme") { ClTheme.show(ClTheme.resolve(themeBuiltin(id: t))) } }
    }
}
#endif
