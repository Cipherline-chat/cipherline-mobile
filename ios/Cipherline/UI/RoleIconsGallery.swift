import SwiftUI

#if DEBUG
/// DEBUG only (compiled out of Release): role icons from canned data, because the shared dev API serves an old monorepo checkout without
/// the role-icon fields (docs/handoff/role-icons.md). `-page roleicons -screen members|profile|roles|editor|editor-none [-theme light|dark|hc-light]`.
private let gSid = "srv"

private func galleryPNG(_ color: UIColor, _ shape: Int) -> Data {
    UIGraphicsImageRenderer(size: CGSize(width: 128, height: 128)).pngData { c in
        color.setFill(); UIBezierPath(roundedRect: CGRect(x: 8, y: 8, width: 112, height: 112), cornerRadius: 28).fill()
        UIColor.white.setFill()
        if shape == 0 { UIBezierPath(ovalIn: CGRect(x: 34, y: 34, width: 60, height: 60)).fill() }
        else { let p = UIBezierPath(); p.move(to: CGPoint(x: 64, y: 26)); p.addLine(to: CGPoint(x: 100, y: 98)); p.addLine(to: CGPoint(x: 28, y: 98)); p.close(); p.fill() }
    }
}

private func gIcon(_ role: String, _ name: String, emoji: String? = nil, image: String? = nil) -> RoleIconFfi {
    RoleIconFfi(roleId: role, roleName: name, emoji: emoji, imageId: image, label: "\(name) role icon")
}
private func gMember(_ id: String, _ name: String, _ status: String, _ ic: RoleIconFfi?, game: String? = nil, owner: Bool = false) -> SrvMemberFfi {
    SrvMemberFfi(userId: id, username: name.lowercased(), discriminator: nil, nickname: nil, displayName: name, roleIds: [], color: nil, status: status, onMobile: false, game: game, isOwner: owner, isMe: false, mutedUntil: nil, isMuted: false, icon: ic)
}
private func gSrvRole(_ id: String, _ name: String, _ color: String?, _ ic: RoleIconFfi?) -> SrvRoleFfi { SrvRoleFfi(roleId: id, name: name, color: color, position: 1000, hoisted: false, icon: ic) }
private func gAdminRole(_ id: String, _ name: String, _ color: String?, _ ic: RoleIconFfi?) -> AdminRoleFfi {
    AdminRoleFfi(roleId: id, name: name, colorHex: color, position: 1000, permissions: "0", mentionable: false, hoisted: false, isEveryone: false, icon: ic)
}

struct RoleIconsGalleryView: View {
    let screen: String
    var body: some View {
        let mod = gIcon("mod", "Moderator", emoji: "🛡️"), art = gIcon("art", "Artist", image: "img-art"), pro = gIcon("pro", "Pro", image: "img-pro"), vip = gIcon("vip", "VIP", emoji: "💎")
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            switch screen {
            case "members":
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 4) {
                        ClText("Moderators — 2", memberGroupHeaderRole, tone: .tertiary, uppercase: true)
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("1", "Aria Long Display Name For Truncation", "online", mod, owner: true)) {} }
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("2", "Bo", "online", mod, game: "Hades")) {} }
                        ClText("Artists — 1", memberGroupHeaderRole, tone: .tertiary, uppercase: true).padding(.top, 12)
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("3", "Cleo", "away", art)) {} }
                        ClText("Online — 2", memberGroupHeaderRole, tone: .tertiary, uppercase: true).padding(.top, 12)
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("4", "Dev", "online", nil)) {} }
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("5", "Eli", "dnd", vip)) {} }
                        ClText("Offline — 2", memberGroupHeaderRole, tone: .tertiary, uppercase: true).padding(.top, 12)
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("6", "Fay", "offline", pro)) {} }
                        ClTracked { SrvMemberRow(serverId: gSid, m: gMember("7", "Gus", "offline", nil)) {} }
                    }.padding(16)
                }
            case "profile":
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        MemberMiniProfile(serverId: gSid, m: gMember("1", "Aria", "online", mod), p: nil,
                                          roles: [gSrvRole("mod", "Moderator", "#25E0C8", mod), gSrvRole("art", "Artist", "#A855F7", art), gSrvRole("plain", "Member", nil, nil), gSrvRole("vip", "VIP", "#F5A623", vip)]) {}
                        SrvFlow {
                            ForEach([gSrvRole("mod", "Moderator", "#25E0C8", mod), gSrvRole("art", "Artist", "#A855F7", art), gSrvRole("plain", "Member", nil, nil), gSrvRole("vip", "VIP", "#F5A623", vip), gSrvRole("pro", "Pro", "#0EA5A4", pro)], id: \.roleId) { r in
                                let c = r.color.flatMap(Color.init(hex:))
                                HStack(spacing: 6) {
                                    Circle().fill(c ?? Color.white.opacity(0.35)).frame(width: 8, height: 8)
                                    if let ic = r.icon { RoleIconBadge(serverId: gSid, icon: ic, size: 13, decorative: true) }
                                    ClText(r.name, Cl.Roles.caption, color: c ?? ClDark.Colors.text.opacity(0.8))
                                }.padding(.horizontal, 10).padding(.vertical, 5).background((c ?? .white).opacity(c != nil ? 0.12 : 0.06), in: Capsule())
                            }
                        }.clIsland().padding(14).background(ClDark.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
                    }.padding(16)
                }
            case "chips":
                let all = [SrvRoleFfi(roleId: "mod", name: "Moderator", color: "#25E0C8", position: 5000, hoisted: false, icon: mod), SrvRoleFfi(roleId: "art", name: "Artist", color: "#A855F7", position: 4000, hoisted: false, icon: art),
                           SrvRoleFfi(roleId: "vip", name: "VIP", color: "#F5A623", position: 3000, hoisted: false, icon: vip), SrvRoleFfi(roleId: "pro", name: "Pro", color: "#0EA5A4", position: 2000, hoisted: false, icon: pro),
                           SrvRoleFfi(roleId: "plain", name: "Member", color: nil, position: 1000, hoisted: false, icon: nil)]
                VStack(spacing: 10) {
                    ForEach([("Aria", ["mod", "art", "vip", "pro", "plain"]), ("Bo", ["art", "plain"]), ("Cleo", ["plain"]), ("Dev", [])], id: \.0) { n, ids in
                        SrvCard { VStack(alignment: .leading, spacing: 0) { ClText(n, Cl.Roles.rowTitle); MemberRoleChips(serverId: gSid, roles: all, roleIds: ids) } }
                    }
                    Spacer()
                }.padding(16)
            case "roles":
                VStack(spacing: 8) {
                    ForEach([gAdminRole("mod", "Moderator", "#25E0C8", mod), gAdminRole("art", "Artist", "#A855F7", art), gAdminRole("plain", "Member", nil, nil), gAdminRole("vip", "VIP", "#F5A623", vip)], id: \.roleId) { r in
                        ClTracked { ClListRow(title: r.name, subtitle: "Server role", chevron: true, onTap: {}) { RoleRowLeading(serverId: gSid, role: r, reserve: true) } }
                    }
                    Spacer()
                }.padding(16)
            default:
                ScrollView {
                    FlowForm {
                        RoleIconSection(serverId: gSid, role: gAdminRole("mod", "Moderator", "#25E0C8", screen == "editor" ? mod : screen == "editor-image" ? art : nil), enabled: true)
                        RoleIconSection(serverId: gSid, role: gAdminRole("vip", "VIP", "#F5A623", vip), enabled: false)
                    }
                }
            }
        }
        .onAppear {
            RoleIcons.shared.seed(gSid, "art", "img-art", galleryPNG(UIColor(red: 0.49, green: 0.23, blue: 0.93, alpha: 1), 0))
            RoleIcons.shared.seed(gSid, "pro", "img-pro", galleryPNG(UIColor(red: 0.05, green: 0.65, blue: 0.64, alpha: 1), 1))
            if let t = UserDefaults.standard.string(forKey: "theme") { ClTheme.show(ClTheme.resolve(themeBuiltin(id: t))) }
        }
    }
}
#endif
