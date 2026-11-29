import Foundation

// Desktop achievements catalog, showcase maths and profile-link rules (twin of Android
// ui/Achievements.kt). iOS: written blind, not built.

struct Achievement: Identifiable { let id: String; let name: String; let description: String; let tier: String; let secret: Bool }
let achievements: [Achievement] = [
    Achievement(id: "msgs-10", name: "Message in a Bottle", description: "Send 10 messages.", tier: "bronze", secret: false),
    Achievement(id: "voice-10m", name: "Testing the Waters", description: "Spend 10 minutes in a call or voice channel.", tier: "bronze", secret: false),
    Achievement(id: "profile-custom", name: "New Face", description: "Customize your profile.", tier: "bronze", secret: false),
    Achievement(id: "verify-1", name: "Handshake", description: "Verify a safety number with a friend.", tier: "bronze", secret: false),
    Achievement(id: "voice-100h", name: "Deep Listener", description: "Spend 100 hours in calls and voice channels.", tier: "bronze", secret: false),
    Achievement(id: "voice-500h", name: "Abyssal Voice", description: "Spend 500 hours in calls and voice channels.", tier: "silver", secret: false),
    Achievement(id: "voice-2000h", name: "Foghorn", description: "Spend 2,000 hours in calls and voice channels.", tier: "gold", secret: false),
    Achievement(id: "marathon-call", name: "Marathon", description: "Stay connected to a single call for 6 hours straight.", tier: "silver", secret: false),
    Achievement(id: "host-8", name: "Full House", description: "Start a call that reaches 8 or more people at once.", tier: "silver", secret: false),
    Achievement(id: "crowd-20", name: "Packed Hall", description: "Be in a call with 20 or more people at once.", tier: "gold", secret: false),
    Achievement(id: "streak-30", name: "Regular", description: "Be active 30 days in a row (a message sent or time in a call).", tier: "bronze", secret: false),
    Achievement(id: "streak-100", name: "Tide Keeper", description: "Be active 100 days in a row.", tier: "silver", secret: false),
    Achievement(id: "streak-365", name: "Evergreen", description: "Be active 365 days in a row.", tier: "gold", secret: false),
    Achievement(id: "verify-5", name: "Trust Anchor", description: "Verify safety numbers with 5 friends.", tier: "bronze", secret: false),
    Achievement(id: "verify-15", name: "Chain of Trust", description: "Verify safety numbers with 15 friends.", tier: "silver", secret: false),
    Achievement(id: "verify-30", name: "Web of Trust", description: "Verify safety numbers with 30 friends.", tier: "gold", secret: false),
    Achievement(id: "servers-10", name: "Wanderer", description: "Send messages in 10 different servers.", tier: "silver", secret: false),
    Achievement(id: "msgs-5000", name: "Wordsmith", description: "Send 5,000 messages.", tier: "bronze", secret: false),
    Achievement(id: "msgs-50000", name: "Chronicler", description: "Send 50,000 messages.", tier: "gold", secret: false),
    Achievement(id: "eggs-30", name: "Egg Collector", description: "Find 30 easter eggs.", tier: "silver", secret: false),
    Achievement(id: "eggs-50", name: "Shell Shocked", description: "Find 50 easter eggs.", tier: "gold", secret: false),
    Achievement(id: "year-1", name: "Barnacle", description: "Be a member for one year.", tier: "bronze", secret: false),
    Achievement(id: "year-2", name: "Old Salt", description: "Be a member for two years.", tier: "gold", secret: false),
    Achievement(id: "game-200h", name: "Main Character", description: "Play a single game for 200 hours.", tier: "silver", secret: false),
    Achievement(id: "games-15", name: "Variety Pack", description: "Play 15 different games for at least an hour each.", tier: "bronze", secret: false),
    Achievement(id: "night-shift", name: "Night Shift", description: "Spend 10 hours in calls between 2 and 5 in the morning.", tier: "silver", secret: true),
    Achievement(id: "echo-chamber", name: "Echo Chamber", description: "Spend 3 hours alone in a call.", tier: "bronze", secret: true),
    Achievement(id: "fleet", name: "Fleet", description: "Be active on 3 different devices.", tier: "silver", secret: true),
]
func achievementById(_ id: String) -> Achievement? { achievements.first { $0.id == id } }

let maxLevel = 10
func pointsForLevel(_ n: Int) -> Int { n == 1 ? 3 : n * n }
func showcaseSlots(_ level: Int) -> Int { 3 + [3, 6, 10].filter { level >= $0 }.count }
let showcaseBlocks = ["links", "games", "steam", "achievements", "most_played", "interests"]
let blockLabels = ["links": "Links", "games": "Favorite games", "steam": "Steam", "achievements": "Top achievements", "most_played": "Most played this week", "interests": "Interests"]

/// Whole years of friendship if today is the anniversary of `sinceIso`, else 0 (29 Feb counts on 28 Feb in common years).
func anniversaryYears(_ sinceIso: String?, now: Date = Date()) -> Int {
    guard let sinceIso, let t = ISO8601DateFormatter().date(from: sinceIso) ?? { let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f.date(from: sinceIso) }() else { return 0 }
    let c = Calendar.current
    let a = c.dateComponents([.year, .month, .day], from: t), n = c.dateComponents([.year, .month, .day], from: now)
    guard let ay = a.year, let am = a.month, var ad = a.day, let ny = n.year, let nm = n.month, let nd = n.day else { return 0 }
    let years = ny - ay
    if years < 1 { return 0 }
    let leap = (ny % 4 == 0 && ny % 100 != 0) || ny % 400 == 0
    if am == 2 && ad == 29 && !leap { ad = 28 }
    return nm == am && nd == ad ? years : 0
}

struct LinkRule { let label: String; let handle: String; let hosts: [String]; let path: String?; let atPrefix: Bool; let placeholder: String; let hint: String }
let linkPlatforms = ["x", "instagram", "tiktok", "youtube", "twitch", "github", "reddit", "spotify", "discord", "bluesky", "medal"]
let linksMax = 6
let linkRules: [String: LinkRule] = [
    "x": LinkRule(label: "X", handle: "^[A-Za-z0-9_]{1,15}$", hosts: ["x.com", "twitter.com", "mobile.twitter.com"], path: "^/([^/]+)/?$", atPrefix: true, placeholder: "@handle", hint: "1-15 letters, digits or _"),
    "instagram": LinkRule(label: "Instagram", handle: "^(?!\\.)(?!.*\\.\\.)[A-Za-z0-9._]{1,30}(?<!\\.)$", hosts: ["instagram.com"], path: "^/([^/]+)/?$", atPrefix: true, placeholder: "@handle", hint: "1-30 letters, digits, . or _"),
    "tiktok": LinkRule(label: "TikTok", handle: "^[A-Za-z0-9._]{2,24}$", hosts: ["tiktok.com"], path: "^/@([^/]+)/?$", atPrefix: true, placeholder: "@handle", hint: "2-24 letters, digits, . or _"),
    "youtube": LinkRule(label: "YouTube", handle: "^[A-Za-z0-9._-]{3,30}$", hosts: ["youtube.com", "m.youtube.com"], path: "^/@([^/]+)/?$", atPrefix: true, placeholder: "@handle", hint: "your @handle: 3-30 letters, digits, . _ or -"),
    "twitch": LinkRule(label: "Twitch", handle: "^[A-Za-z0-9_]{4,25}$", hosts: ["twitch.tv"], path: "^/([^/]+)/?$", atPrefix: true, placeholder: "username", hint: "4-25 letters, digits or _"),
    "github": LinkRule(label: "GitHub", handle: "^(?!.*--)[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$", hosts: ["github.com"], path: "^/([^/]+)/?$", atPrefix: false, placeholder: "username", hint: "1-39 letters, digits or single hyphens"),
    "reddit": LinkRule(label: "Reddit", handle: "^[A-Za-z0-9_-]{3,20}$", hosts: ["reddit.com", "old.reddit.com"], path: "^/(?:u|user)/([^/]+)/?$", atPrefix: false, placeholder: "username (without u/)", hint: "3-20 letters, digits, _ or -"),
    "spotify": LinkRule(label: "Spotify", handle: "^[A-Za-z0-9_.-]{1,40}$", hosts: ["open.spotify.com"], path: "^/user/([^/]+)/?$", atPrefix: false, placeholder: "user id or profile link", hint: "your Spotify user id"),
    "discord": LinkRule(label: "Discord", handle: "^[a-z0-9_.]{2,32}$", hosts: [], path: nil, atPrefix: false, placeholder: "username", hint: "your lowercase username (shown as text, never a link)"),
    "bluesky": LinkRule(label: "Bluesky", handle: "^(?=.{4,253}$)(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\\.)+[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$", hosts: ["bsky.app"], path: "^/profile/([^/]+)/?$", atPrefix: false, placeholder: "name.bsky.social", hint: "your lowercase handle"),
    "medal": LinkRule(label: "Medal", handle: "^[A-Za-z0-9_.-]{2,32}$", hosts: ["medal.tv"], path: "^/(?:u|users)/([^/]+)/?$", atPrefix: true, placeholder: "username or medal.tv link", hint: "2-32 letters, digits, . _ or -"),
]
private func matches(_ re: String, _ s: String) -> [String]? {
    guard let r = try? NSRegularExpression(pattern: re), let m = r.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) else { return nil }
    return (0..<m.numberOfRanges).map { Range(m.range(at: $0), in: s).map { String(s[$0]) } ?? "" }
}
func parseLinkInput(_ platform: String, _ raw: String) -> String? {
    guard let rule = linkRules[platform] else { return nil }
    var s = raw.trimmingCharacters(in: .whitespaces)
    if s.isEmpty || s.count > 200 { return nil }
    if matches("^[A-Za-z][A-Za-z0-9+.-]*:", s) != nil || s.hasPrefix("//") {
        guard let pathRe = rule.path, let u = URL(string: s.hasPrefix("//") ? "https:" + s : s), ["http", "https"].contains(u.scheme ?? ""), u.user == nil, u.port == nil, var host = u.host?.lowercased() else { return nil }
        if host.hasPrefix("www.") { host = String(host.dropFirst(4)) }
        guard rule.hosts.contains(host), let m = matches(pathRe, u.path), m.count > 1, let d = m[1].removingPercentEncoding else { return nil }
        s = d
    } else if rule.atPrefix && s.hasPrefix("@") { s = String(s.dropFirst()) }
    return matches(rule.handle, s) != nil ? s : nil
}
func displayHandle(_ platform: String, _ handle: String) -> String { linkRules[platform]?.atPrefix == true ? "@" + handle : handle }
func profileLinkUrl(_ platform: String, _ handle: String) -> URL? {
    guard let rule = linkRules[platform], matches(rule.handle, handle) != nil, let h = handle.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) else { return nil }
    let u: String? = switch platform {
    case "x": "https://x.com/\(h)"; case "instagram": "https://www.instagram.com/\(h)/"; case "tiktok": "https://www.tiktok.com/@\(h)"
    case "youtube": "https://www.youtube.com/@\(h)"; case "twitch": "https://www.twitch.tv/\(h)"; case "github": "https://github.com/\(h)"
    case "reddit": "https://www.reddit.com/user/\(h)"; case "spotify": "https://open.spotify.com/user/\(h)"; case "bluesky": "https://bsky.app/profile/\(h)"
    case "medal": "https://medal.tv/u/\(h)"; default: nil }
    return u.flatMap(URL.init(string:))
}
func steamProfileUrl(_ id: String) -> URL { URL(string: matches("^7656119\\d{10}$", id) != nil ? "https://steamcommunity.com/profiles/\(id)" : "https://steamcommunity.com/")! }
