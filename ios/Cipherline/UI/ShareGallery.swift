import SwiftUI
import UIKit

#if DEBUG
/// DEV ONLY (compiled out of Release): `-share-gallery <state>` shows the share sheet (Share/ShareSheetView.swift) in one of its states
/// for screenshots on the simulator. FIXTURE data (names, servers) except `live`, which (with `-demo -bulk`) lists the demo database's
/// real chats through the core's `shareTargets`. States: picking, link, search, picked, sending, failed, sent, background, signedout,
/// locked, live.
@MainActor
func shareGalleryScreen() -> AnyView? {
    guard let i = DevHooks.args.firstIndex(of: "-share-gallery"), i + 1 < DevHooks.args.count else { return nil }
    let state = DevHooks.args[i + 1]
    // `-light`: the theme the core resolves for a light phone (Sync with system → Light).
    if DevHooks.args.contains("-light") { ClTheme.show(ClTheme.resolve(themeBuiltin(id: "light"))) }
    let m = ShareModel(inExtension: true)
    m.onFinish = {}; m.onOpen = { _ in }
    func t(_ id: String, _ kind: String, _ title: String, server: String? = nil, user: String? = nil, at: Int64 = 1) -> ShareTargetFfi {
        ShareTargetFfi(id: id, kind: kind, title: title, serverId: server.map { "srv-" + $0 }, serverName: server, otherUserId: user, serverIcon: nil, activityMs: at)
    }
    let ada = t("c-ada", "dm", "Ada Lovelace", user: "u-ada", at: 9)
    let bo = t("c-bo", "dm", "Bo Chen", user: "u-bo", at: 8)
    let trip = t("c-trip", "group", "Weekend trip", at: 7)
    let me = t("c-me", "self", "Sam (You)", user: "u-me", at: 1)
    let gen = t("ch-gen", "channel", "general", server: "Book Club", at: 6)
    let photos = t("ch-photos", "channel", "photos", server: "Book Club", at: 3)
    let gGen = t("ch-ggen", "channel", "general", server: "Gamers", at: 5)
    let clips = t("ch-clips", "channel", "clips", server: "Gamers", at: 2)
    let all = ShareTargetsFfi(
        recent: [ada, gen, bo, gGen, trip],
        chats: [ada, bo, trip, t("c-cy", "dm", "Cy Okafor", user: "u-cy"), t("c-di", "dm", "Dina Park", user: "u-di"), me],
        servers: [ShareServerFfi(serverId: "srv-Book Club", name: "Book Club", iconAttachment: nil, channels: [gen, photos]),
                  ShareServerFfi(serverId: "srv-Gamers", name: "Gamers", iconAttachment: nil, channels: [gGen, clips])])
    func img(_ c: UIColor, _ c2: UIColor) -> UIImage {
        UIGraphicsImageRenderer(size: CGSize(width: 128, height: 128)).image { ctx in
            c.setFill(); ctx.fill(CGRect(x: 0, y: 0, width: 128, height: 128))
            c2.setFill(); ctx.cgContext.fillEllipse(in: CGRect(x: 30, y: 50, width: 90, height: 90))
        }
    }
    let file = URL(fileURLWithPath: "/dev/null")
    let pics = [ShareItem(url: file, name: "IMG_2041.HEIC", size: 2_400_000, mime: "image/heic", thumb: img(.systemTeal, .systemYellow)),
                ShareItem(url: file, name: "IMG_2042.HEIC", size: 1_900_000, mime: "image/heic", thumb: img(.systemIndigo, .systemPink)),
                ShareItem(url: file, name: "IMG_2043.MOV", size: 14_800_000, mime: "video/quicktime", thumb: img(.systemGreen, .systemOrange)),
                ShareItem(url: file, name: "IMG_2044.HEIC", size: 2_100_000, mime: "image/heic", thumb: img(.systemBlue, .white)),
                ShareItem(url: file, name: "IMG_2045.HEIC", size: 2_200_000, mime: "image/heic", thumb: img(.systemPurple, .systemYellow))]
    func ready(_ items: [ShareItem], text: String? = nil) {
        m.setContent(items: items, text: text)
        m.gate = .ready
        m.targets = all
    }
    switch state {
    case "link": ready([], text: "https://www.theverge.com/2026/11/25/encrypted-messaging-guide"); m.picked = [gen]
    case "search": ready(pics); m.query = "gen"
        m.targets = ShareTargetsFfi(recent: [], chats: [], servers: [ShareServerFfi(serverId: "srv-Book Club", name: "Book Club", iconAttachment: nil, channels: [gen]), ShareServerFfi(serverId: "srv-Gamers", name: "Gamers", iconAttachment: nil, channels: [gGen])])
    case "picked": ready(pics); m.picked = [ada, gen, trip]; m.message = "From Saturday 📸"
    case "limit": ready([ShareItem(url: file, name: "Holiday.MOV", size: 420_000_000, mime: "video/quicktime", thumb: img(.systemGreen, .systemOrange))])
        m.limitNote = "\"Holiday.MOV\" exceeds the 100 MB free-tier upload limit."; m.upgrade = true
    case "sending", "failed", "sent", "background":
        ready(Array(pics.prefix(3)))
        var a = ShareSendRow(target: ada), g = ShareSendRow(target: gen), tr = ShareSendRow(target: trip)
        a.ids = ["1", "2", "3"]; g.ids = ["4", "5", "6"]; tr.ids = ["7", "8", "9"]
        switch state {
        case "sending": a.statuses = ["sent", "sent", "sent"]; g.statuses = ["sent", "pending", "pending"]; g.progress = 0.45; tr.statuses = ["pending", "pending", "pending"]
        case "failed": a.statuses = ["sent", "sent", "sent"]; g.statuses = ["sent", "sent", "sent"]; tr.statuses = ["sent", "failed", "failed"]; tr.reason = "You can't send to this conversation any more."
        case "background": a.statuses = ["pending", "pending", "pending"]; g.statuses = a.statuses; tr.statuses = a.statuses; m.background = true
        default: a.statuses = ["sent", "sent", "sent"]; g.statuses = a.statuses; tr.statuses = a.statuses; m.sent = true
        }
        m.sends = [a, g, tr]
    case "signedout": m.gate = .signedOut
    case "locked": m.gate = .locked(biometric: true)
    case "live":
        m.setContent(items: Array(pics.prefix(2)), text: nil)
        m.ready(Core.shared.engine)
    default: ready(pics)
    }
    return AnyView(ShareSheetView(m: m).ignoresSafeArea(.keyboard))
}
#else
@MainActor func shareGalleryScreen() -> AnyView? { nil }
#endif
