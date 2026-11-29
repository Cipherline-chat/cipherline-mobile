import UIKit

#if DEBUG
/// DEV ONLY (perf lane F, compiled out of Release): `-demo -media` puts real encrypted media into the demo database (core `dev_seed_media`):
/// six photos of different shapes as the newest messages of the demo chat, profile pictures for the top chats, and an icon for the perf server
/// (`CL_DEV_SEED_SERVER`). Stored exactly like received media (ciphertext in the media cache, keys in the encrypted database). Rendered once per
/// install (the core keeps what it stored; a re-seed with the same ids is a no-op).
enum DevMediaSeed {
    static var wanted: Bool { DevHooks.args.contains("-media") }
    private static let doneKey = "dev.media.seeded.v1"

    static func seedChat(_ e: ClEngine) {
        guard wanted, !UserDefaults.standard.bool(forKey: doneKey) else { return }
        let shapes: [(CGFloat, CGFloat)] = [(1600, 1200), (1200, 1600), (1200, 1200), (2000, 800), (900, 1600), (1600, 900)]
        let pictures = shapes.enumerated().map { i, s in DevSeedPictureFfi(bytes: photo(i, CGSize(width: s.0, height: s.1)), mime: "image/jpeg") }
        let users = ["demo-alice"] + (0..<16).map { "bulk-u\($0)" }
        let avatars = (0..<8).map { DevSeedPictureFfi(bytes: avatar($0), mime: "image/jpeg") }
        do {
            try e.devSeedMedia(conversationId: "demo-dm", pictures: pictures, avatarUsers: users, avatars: avatars, serverId: "", icon: nil)
            UserDefaults.standard.set(true, forKey: doneKey)
        } catch { DevPerf.mark("devMediaSeed failed \(error)") }
    }

    /// After the DEV server seed (it replaces the server row each launch): the icon again, with the key it was first stored under.
    static func seedServerIcon(_ e: ClEngine, serverId: String) {
        guard wanted else { return }
        try? e.devSeedMedia(conversationId: "demo-dm", pictures: [], avatarUsers: [], avatars: [], serverId: serverId,
                            icon: DevSeedPictureFfi(bytes: icon(), mime: "image/jpeg"))
    }

    private static let palette: [UIColor] = [.systemTeal, .systemOrange, .systemPurple, .systemGreen, .systemPink, .systemBlue, .systemYellow, .systemRed]

    private static func render(_ size: CGSize, _ draw: (CGContext, CGSize) -> Void) -> Data {
        let f = UIGraphicsImageRendererFormat(); f.scale = 1; f.opaque = true
        let img = UIGraphicsImageRenderer(size: size, format: f).image { ctx in draw(ctx.cgContext, size) }
        return img.jpegData(compressionQuality: 0.85) ?? Data()
    }

    private static func label(_ text: String, in rect: CGRect, size: CGFloat) {
        let p = NSMutableParagraphStyle(); p.alignment = .center
        let a: [NSAttributedString.Key: Any] = [.font: UIFont.boldSystemFont(ofSize: size), .foregroundColor: UIColor.white, .paragraphStyle: p]
        let s = NSAttributedString(string: text, attributes: a)
        let h = s.boundingRect(with: rect.size, options: .usesLineFragmentOrigin, context: nil).height
        s.draw(in: CGRect(x: rect.minX, y: rect.midY - h / 2, width: rect.width, height: h))
    }

    private static func photo(_ i: Int, _ size: CGSize) -> Data {
        render(size) { c, s in
            let a = palette[i % palette.count], b = palette[(i + 3) % palette.count]
            let g = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: [a.cgColor, b.cgColor] as CFArray, locations: [0, 1])!
            c.drawLinearGradient(g, start: .zero, end: CGPoint(x: s.width, y: s.height), options: [])
            for k in 0..<12 {
                UIColor.white.withAlphaComponent(0.12).setFill()
                let r = CGFloat(40 + (k * 37) % 160)
                c.fillEllipse(in: CGRect(x: CGFloat((k * 211) % Int(s.width)), y: CGFloat((k * 137) % Int(s.height)), width: r, height: r))
            }
            label("Photo \(i + 1)\n\(Int(s.width)) × \(Int(s.height))", in: CGRect(origin: .zero, size: s), size: min(s.width, s.height) / 7)
        }
    }

    private static func avatar(_ i: Int) -> Data {
        render(CGSize(width: 512, height: 512)) { c, s in
            palette[i % palette.count].setFill(); c.fill(CGRect(origin: .zero, size: s))
            UIColor.white.withAlphaComponent(0.25).setFill(); c.fillEllipse(in: CGRect(x: 96, y: 60, width: 320, height: 320))
            label("A\(i + 1)", in: CGRect(origin: .zero, size: s), size: 150)
        }
    }

    private static func icon() -> Data {
        render(CGSize(width: 512, height: 512)) { c, s in
            UIColor.systemIndigo.setFill(); c.fill(CGRect(origin: .zero, size: s))
            UIColor.systemMint.setFill(); c.fillEllipse(in: CGRect(x: 56, y: 56, width: 400, height: 400))
            label("PS", in: CGRect(origin: .zero, size: s), size: 200)
        }
    }
}
#endif
