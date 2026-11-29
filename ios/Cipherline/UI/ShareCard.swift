import SwiftUI
import UIKit
import CoreImage.CIFilterBuiltins

// Twin of Android ui/ShareCard.kt + ShareProfileSheet (desktop ProfileShareDialog / utils/shareCard.ts): the share card
// (banner, avatar, name#tag, QR of your invite link) drawn on this device; Share image / Save image / Copy link.
// iOS: written blind — not compiled. Needs NSPhotoLibraryAddUsageDescription for "Save image".

enum ShareCard {
    static let w: CGFloat = 360, h: CGFloat = 588
    static func linkFor(_ code: String?) -> (url: String, label: String) {
        if let c = code, c.range(of: "^[A-Za-z0-9-]{4,32}$", options: .regularExpression) != nil { return ("https://cipherline.chat/ref/\(c)", "cipherline.chat/ref/\(c)") }
        return ("https://cipherline.chat", "cipherline.chat")
    }
    private static func mix(_ a: UIColor, _ b: UIColor, _ t: CGFloat) -> UIColor {
        var ar: CGFloat = 0, ag: CGFloat = 0, ab: CGFloat = 0, br: CGFloat = 0, bg: CGFloat = 0, bb: CGFloat = 0, x: CGFloat = 0
        a.getRed(&ar, green: &ag, blue: &ab, alpha: &x); b.getRed(&br, green: &bg, blue: &bb, alpha: &x)
        return UIColor(red: ar + (br - ar) * t, green: ag + (bg - ag) * t, blue: ab + (bb - ab) * t, alpha: 1)
    }
    private static func hex(_ s: String?) -> UIColor? { s.map { UIColor(Color(hexLoose: $0)) } }

    static func render(name: String, tag: String?, url: String, urlLabel: String, primary: String?, accent: String?, avatar: UIImage?, banner: UIImage?, scale: CGFloat = 2) -> UIImage {
        let navy = UIColor(red: 0x13 / 255, green: 0x1a / 255, blue: 0x30 / 255, alpha: 1), abyss = UIColor(red: 0x0b / 255, green: 0x0f / 255, blue: 0x1e / 255, alpha: 1)
        let text = UIColor(red: 0xf4 / 255, green: 0xf7 / 255, blue: 1, alpha: 1), muted = UIColor(red: 0xa7 / 255, green: 0xb3 / 255, blue: 0xd4 / 255, alpha: 1)
        let lume = UIColor(red: 0x25 / 255, green: 0xe0 / 255, blue: 0xc8 / 255, alpha: 1), faint = UIColor(red: 0x5e / 255, green: 0x6b / 255, blue: 0x8f / 255, alpha: 1)
        let p = hex(primary), a = hex(accent)
        let from = p.map { mix(navy, $0, 0.18) } ?? navy, to = a.map { mix(navy, $0, 0.18) } ?? navy
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = scale
        return UIGraphicsImageRenderer(size: CGSize(width: w, height: h), format: fmt).image { rc in
            let c = rc.cgContext
            func font(_ s: CGFloat, _ weight: UIFont.Weight, mono: Bool = false) -> UIFont { mono ? .monospacedSystemFont(ofSize: s, weight: weight) : .systemFont(ofSize: s, weight: weight) }
            func draw(_ s: String, _ f: UIFont, _ col: UIColor, centerX: CGFloat? = nil, x: CGFloat = 0, baseline y: CGFloat) -> CGFloat {
                let attrs: [NSAttributedString.Key: Any] = [.font: f, .foregroundColor: col]
                let sz = (s as NSString).size(withAttributes: attrs)
                (s as NSString).draw(at: CGPoint(x: centerX.map { $0 - sz.width / 2 } ?? x, y: y - f.ascender), withAttributes: attrs)
                return sz.width
            }
            c.saveGState(); UIBezierPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerRadius: 26).addClip()
            let g = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: [from.cgColor, to.cgColor] as CFArray, locations: [0, 1])!
            c.drawLinearGradient(g, start: .zero, end: CGPoint(x: w * 0.4, y: h), options: [.drawsAfterEndLocation])
            let bh: CGFloat = 132
            if let banner { banner.drawAspectFill(in: CGRect(x: 0, y: 0, width: w, height: bh)) } else { abyss.setFill(); c.fill(CGRect(x: 0, y: 0, width: w, height: bh)) }
            let fade = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: [from.withAlphaComponent(0).cgColor, from.cgColor] as CFArray, locations: [0, 1])!
            c.drawLinearGradient(fade, start: CGPoint(x: 0, y: bh - 56), end: CGPoint(x: 0, y: bh), options: [])
            c.restoreGState()
            (p != nil ? (p!.withAlphaComponent(1)) : UIColor.white.withAlphaComponent(0.1)).setStroke()
            let frame = UIBezierPath(roundedRect: CGRect(x: 1, y: 1, width: w - 2, height: h - 2), cornerRadius: 25); frame.lineWidth = p != nil ? 2 : 1; frame.stroke()
            let av: CGFloat = 96, ax = w / 2, ay = bh
            from.setFill(); UIBezierPath(ovalIn: CGRect(x: ax - av / 2 - 6, y: ay - av / 2 - 6, width: av + 12, height: av + 12)).fill()
            c.saveGState(); UIBezierPath(ovalIn: CGRect(x: ax - av / 2, y: ay - av / 2, width: av, height: av)).addClip()
            if let avatar { avatar.drawAspectFill(in: CGRect(x: ax - av / 2, y: ay - av / 2, width: av, height: av)) } else {
                UIColor(red: 0x24 / 255, green: 0x30 / 255, blue: 0x56 / 255, alpha: 1).setFill(); c.fill(CGRect(x: ax - av / 2, y: ay - av / 2, width: av, height: av))
                _ = draw(String(name.prefix(1)).uppercased(), font(40, .semibold), text, centerX: ax, baseline: ay + 14)
            }
            c.restoreGState()
            let nf = font(26, .semibold), tf = font(14, .medium, mono: true)
            let tg = tag.map { "#\($0)" } ?? ""
            let nameW = (name as NSString).size(withAttributes: [.font: nf]).width, tagW = tg.isEmpty ? 0 : (tg as NSString).size(withAttributes: [.font: tf]).width + 8
            let nx = w / 2 - (nameW + tagW) / 2
            _ = draw(name, nf, text, x: nx, baseline: 230); if !tg.isEmpty { _ = draw(tg, tf, muted, x: nx + nameW + 8, baseline: 230) }
            // QR plate.
            let ps: CGFloat = 196, px = (w - ps) / 2, py: CGFloat = 254
            let plate = UIColor(red: 0xf4 / 255, green: 0xf7 / 255, blue: 1, alpha: 1)
            plate.setFill(); UIBezierPath(roundedRect: CGRect(x: px, y: py, width: ps, height: ps), cornerRadius: 18).fill()
            let f = CIFilter.qrCodeGenerator(); f.message = Data(url.utf8); f.correctionLevel = "M"
            if let out = f.outputImage, let cg = CIContext().createCGImage(out, from: out.extent) {
                let n = cg.width, quiet = 3, cell = (ps - 8) / CGFloat(n + quiet * 2), ox = px + 4 + CGFloat(quiet) * cell, oy = py + 4 + CGFloat(quiet) * cell
                var px8 = [UInt8](repeating: 0, count: n * n)
                let ctx = CGContext(data: &px8, width: n, height: n, bitsPerComponent: 8, bytesPerRow: n, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
                ctx?.draw(cg, in: CGRect(x: 0, y: 0, width: n, height: n))
                func dark(_ r: Int, _ col: Int) -> Bool { px8[r * n + col] < 128 }
                func finder(_ r: Int, _ col: Int) -> Bool { (r < 7 && col < 7) || (r < 7 && col >= n - 7) || (r >= n - 7 && col < 7) }
                abyss.setFill()
                for r in 0..<n { for col in 0..<n where dark(r, col) && !finder(r, col) { UIBezierPath(roundedRect: CGRect(x: ox + CGFloat(col) * cell + 0.35, y: oy + CGFloat(r) * cell + 0.35, width: cell - 0.7, height: cell - 0.7), cornerRadius: cell * 0.32).fill() } }
                for (r, col) in [(0, 0), (0, n - 7), (n - 7, 0)] {
                    let x = ox + CGFloat(col) * cell, y = oy + CGFloat(r) * cell
                    abyss.setFill(); UIBezierPath(roundedRect: CGRect(x: x, y: y, width: cell * 7, height: cell * 7), cornerRadius: cell * 2).fill()
                    plate.setFill(); UIBezierPath(roundedRect: CGRect(x: x + cell, y: y + cell, width: cell * 5, height: cell * 5), cornerRadius: cell * 1.4).fill()
                    abyss.setFill(); UIBezierPath(roundedRect: CGRect(x: x + cell * 2, y: y + cell * 2, width: cell * 3, height: cell * 3), cornerRadius: cell).fill()
                }
            }
            _ = draw("Scan to join me on Cipherline", font(15, .bold), text, centerX: w / 2, baseline: py + ps + 30)
            _ = draw(urlLabel, font(12.5, .medium, mono: true), lume, centerX: w / 2, baseline: py + ps + 52)
            _ = draw("Already on Cipherline? Add \(name)\(tg)", font(12.5, .semibold), muted, centerX: w / 2, baseline: h - 48)
            _ = draw("End-to-end encrypted messages and calls", font(11.5, .semibold), faint, centerX: w / 2, baseline: h - 26)
        }
    }
}

private extension UIImage {
    func drawAspectFill(in r: CGRect) {
        let s = max(r.width / size.width, r.height / size.height), sw = size.width * s, sh = size.height * s
        draw(in: CGRect(x: r.midX - sw / 2, y: r.midY - sh / 2, width: sw, height: sh))
    }
}

struct ShareProfileSheet: View {
    let userId: String, username: String, discriminator: UInt32?, themePrimary: String?, themeAccent: String?, banner: UIImage?
    let onDone: () -> Void
    @State private var code: String?
    @State private var loaded = false
    @State private var card: UIImage?
    @State private var note: String?
    var body: some View {
        let tagText = discriminator.map { String(format: "%04d", $0) }
        let link = ShareCard.linkFor(code)
        VStack(spacing: 10) {
            ClText("Share your profile", Cl.Roles.modalTitle)
            ClText("Someone new scans the code and lands on your invite page; someone already here adds you by \(username)#\(tagText ?? ""). The card is drawn on this device.", Cl.Roles.body, tone: .secondary)
            if let card { Image(uiImage: card).resizable().scaledToFit().frame(maxWidth: 260).accessibilityLabel("Your profile card with an invite QR code") }
            else { ClText("Getting your link…", Cl.Roles.body, tone: .tertiary) }
            HStack(spacing: 8) {
                if let card { ShareLink(item: Image(uiImage: card), preview: SharePreview("Cipherline profile", image: Image(uiImage: card))) { Text("Share image") } }
                ClButton("Save image", variant: .ghost, enabled: card != nil) { if let card { UIImageWriteToSavedPhotosAlbum(card, nil, nil, nil); note = "Saved to Photos." } }
            }
            HStack(spacing: 8) {
                ClButton("Copy link", variant: .ghost, size: .sm, enabled: loaded) { UIPasteboard.general.string = link.url; note = "Link copied." }
            }
            if let note { ClText(note, Cl.Roles.caption, tone: .tertiary) }
        }
        .padding(16)
        .task {
            if let raw = try? await Core.shared.engine.apiJson(method: "GET", path: "/billing/referral", bodyJson: nil),
               let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] { code = j["referral_code"] as? String }
            loaded = true
            let l = ShareCard.linkFor(code)
            card = ShareCard.render(name: username, tag: tagText, url: l.url, urlLabel: l.label, primary: themePrimary, accent: themeAccent, avatar: Avatars.shared.cached(userId), banner: banner)
        }
    }
}
