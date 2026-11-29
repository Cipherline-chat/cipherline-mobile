import SwiftUI

/// CHAT-129 (iOS twin of DmProfileCard.kt — written blind): the DM info card — desktop's DmProfileCard in
/// the right-hand panel. Banner (their picture, else their theme), avatar with decoration + presence,
/// name and tag, presence line, badges, custom status, the "right now" activity row, bio and local time.
/// A tap anywhere on the card opens the full profile, which has the rest.
struct DmProfileCard: View {
    let userId: String
    let fallbackName: String
    let openProfile: (String) -> Void
    // Seeded from the shared profile cache (ProfileCache, also behind the full profile page), revalidated underneath.
    @State private var profile: UserProfileFfi?
    @State private var extra: [String: Any]?
    @State private var failed = false
    @State private var attempt = 0
    @ObservedObject private var activity = FriendActivityStore.shared
    @ObservedObject private var core = Core.shared

    var body: some View { islandBody.clIsland() }   // app themes: a dark island (spec §4)
    @ViewBuilder private var islandBody: some View {
        let look = CosmeticLook(extra)
        VStack(alignment: .leading, spacing: 0) {
            ZStack(alignment: .top) {
                // ios-profile item 1: the shared banner view (placeholder = their theme, then the picture, animated or not).
                ProfileBannerArt(bannerId: profile?.bannerId, themePrimary: profile?.themePrimary, themeAccent: profile?.themeAccent)
                ProfileEffectLayer(effect: look.effect, opts: look.effectOpts, tintHex: look.tintHex, keepsake: keepsakeImage(effect: look.effect, opts: look.effectOpts, fallback: Avatars.shared.cached(userId)))
            }
            .frame(height: 84).clipped()
            VStack(alignment: .leading, spacing: 6) {
                Button { openProfile(userId) } label: {
                    DecoratedAvatar(id: userId, name: profile?.username ?? fallbackName, size: 70, look: look, status: profile.flatMap { presence($0.status) }, onMobile: profile?.onMobile == true, ring: ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent)?.ring ?? ClDark.Colors.surface)
                        .padding(3).background(ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent)?.ring ?? ClDark.Colors.surface, in: Circle())
                }
                .buttonStyle(.plain).accessibilityLabel("Open \(profile?.username ?? fallbackName)'s profile")
                .offset(y: -34).padding(.bottom, -34)
                if failed {
                    HStack { ClText("Couldn\u{2019}t load the profile. ", Cl.Roles.caption, tone: .secondary); ClButton("Try again", variant: .link, size: .sm) { attempt += 1 } }
                } else if let p = profile {
                    body(for: p)
                } else {
                    ClText(fallbackName, Cl.Roles.title, lines: 1)
                    ClText("Loading profile\u{2026}", Cl.Roles.caption, tone: .tertiary)
                }
            }
            .padding(.horizontal, 14).padding(.bottom, 10)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // profile-polish #5: the theme fills the card (tinted gradient) with a true-colour frame (desktop themeCardStyle).
        .background { if let l = ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent) { ProfileGradient(top: l.from, bottom: l.to) } else { ClDark.Colors.surface } }
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay {
            if let l = ProfileLook(primary: profile?.themePrimary, accent: profile?.themeAccent) { RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(LinearGradient(colors: [l.primary, l.accent], startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 2) }
            else { RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(ClDark.Colors.border, lineWidth: 1) }
        }
        // ios-chrome-pass E (owner 2026-11-20): "I want to be able to tap anywhere" — the whole card opens the full profile, not just
        // the picture and the name. Inner controls (badge medallions, Try again) are Buttons and keep their own taps.
        .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .onTapGesture { openProfile(userId) }
        .accessibilityAction(named: Text("Open profile")) { openProfile(userId) }
        .task(id: "\(userId)|\(attempt)") { await load() }
        .onReceive(core.events) { e in
            switch e { case .friendsChanged, .conversationsChanged: if profile != nil { Task { try? await Task.sleep(nanoseconds: 1_500_000_000); attempt += 1 } }; default: break }
        }
    }

    private func plainBadges(_ p: UserProfileFfi, richEmpty: Bool) -> [String] {
        var plain: [String] = []
        if p.isPro { plain.append("Pro" + (p.proSince.map { " \u{00B7} since \(monthLabel($0))" } ?? "")) }
        if richEmpty { plain += p.badges }
        if let l = p.level, l > 0 { plain.append("Level \(l)") }
        return plain
    }
    private static func localTime(in zone: TimeZone) -> String {
        A11yClock.time(Date(), zone: zone)   // Settings → Accessibility → Time format
    }
    @ViewBuilder private func body(for p: UserProfileFfi) -> some View {
        Button { openProfile(userId) } label: {
            HStack(spacing: 8) {
                ClText(p.username, Cl.Roles.title, lines: 1)
                if let d = p.discriminator { ClText("#" + String(format: "%04d", d), Cl.Roles.monoStrong, tone: .tertiary) }
            }
        }.buttonStyle(.plain)
        // Desktop ProfilePresence: shaped dot + bold coloured label, or "Last seen …" when offline.
        if !p.status.isEmpty {
            let live = ["online", "away", "dnd"].contains(p.status)
            ClPresenceLine(status: clPresenceOf(p.status), onMobile: p.onMobile, lastSeen: live || p.lastSeenAt == nil ? nil : presenceLabel(p),
                           backing: ProfileLook(primary: p.themePrimary, accent: p.themeAccent)?.ring ?? ClDark.Colors.surface)
        }
        let rich = (extra?["badges"] as? [[String: Any]]) ?? []
        // ui-3 #1: small badge icons only; a tap says what each one is.
        BadgeMedallionRow(level: p.level.map { Int($0) }, isPro: p.isPro, proSince: p.proSince, plain: rich.isEmpty ? p.badges : [], rich: rich, size: 22, hit: 36)
            .padding(.leading, -7)
        if p.customStatusText != nil || p.customStatusEmoji != nil {
            HStack(spacing: 8) {
                if let e = p.customStatusEmoji, !e.hasPrefix("cl:") { ClText(e, Cl.Roles.body) }
                if let t = p.customStatusText { ClText(t, Cl.Roles.body, lines: 2) }
            }
            .padding(10).frame(maxWidth: .infinity, alignment: .leading).background(ClDark.Colors.raise, in: RoundedRectangle(cornerRadius: 12))
        }
        if let a = activity.get(p.userId) {
            HStack(spacing: 10) {
                Image(systemName: a.kind == "watching" ? "tv" : "music.note").foregroundStyle(ClDark.Colors.ok)
                VStack(alignment: .leading, spacing: 0) { ClText(a.line, Cl.Roles.body, lines: 1); ClText(a.detail, Cl.Roles.caption, tone: .tertiary, lines: 1) }
            }
            .padding(10).frame(maxWidth: .infinity, alignment: .leading).background(ClDark.Colors.raise, in: RoundedRectangle(cornerRadius: 12))
        }
        if let bio = p.bio, !bio.trimmingCharacters(in: .whitespaces).isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                ClText("About me", Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                ClText(bio, Cl.Roles.body, lines: 6)
            }
        }
        if let tz = p.timeZone, let zone = TimeZone(identifier: tz) {
            HStack(spacing: 8) { ClIconView(icon: .clock, size: 14, color: ClDark.Colors.muted); ClText("\(Self.localTime(in: zone)) local time", Cl.Roles.caption, tone: .secondary) }
        }
    }

    private func load() async {
        failed = false
        let cache = ProfileCache.shared
        if let c = cache.peek(userId) { profile = c.profile; extra = c.extra }
        if attempt == 0, cache.fresh(cache.peek(userId)) {
            // fresh enough: no fetch
        } else {
            // ui-4: profile + raw card in one request (stored by the core for the next open).
            if let e = await cache.fetch(userId) {
                profile = e.profile
                if let x = e.extra { extra = x }
            } else if profile == nil { failed = true; return }
        }
    }

    private func presence(_ s: String) -> ClPresence? {
        clPresenceOf(s)
    }

    private func presenceLabel(_ p: UserProfileFfi) -> String {
        switch p.status {
        case "online", "away", "dnd": return clPresenceOf(p.status).label + (p.onMobile ? " · on mobile" : "")
        case "": return ""
        default:
            guard let iso = p.lastSeenAt else { return "Offline" }
            let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return "Offline" }
            let mins = Int(Date().timeIntervalSince(d) / 60)
            if mins < 1 { return "Last seen just now" }
            if mins < 60 { return "Last seen \(mins)m ago" }
            if mins < 24 * 60 { return "Last seen \(mins / 60)h ago" }
            if mins < 7 * 24 * 60 { return "Last seen \(mins / (24 * 60))d ago" }
            return "Last seen " + d.formatted(.dateTime.month(.abbreviated).day())
        }
    }

    private func monthLabel(_ ym: String) -> String {
        let p = DateFormatter(); p.dateFormat = "yyyy-MM"
        guard let d = p.date(from: ym) else { return ym }
        return d.formatted(.dateTime.month(.abbreviated).year())
    }
}
