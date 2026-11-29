import Foundation

/// scroll-perf: the stored `order_at` is always `yyyy-MM-ddTHH:mm:ss[.fraction]Z`; reading it directly is ~100x cheaper than an ISO8601DateFormatter, and the feed
/// parsed 2-3 of them per message on every rebuild. Epoch millis for that exact shape (UTC `Z`, year >= 1970, a real calendar date and time); nil for anything else,
/// which takes the formatter path above. Mirrors `fastIsoMs` in the Android client (`ui/Feed.kt`).
func fastIsoMs(_ s: String) -> Int64? {
    let b = Array(s.utf8)
    let n = b.count
    if n < 20 || b[n - 1] != 0x5A || b[4] != 0x2D || b[7] != 0x2D || b[10] != 0x54 || b[13] != 0x3A || b[16] != 0x3A { return nil }
    func d(_ i: Int, _ len: Int) -> Int {
        var v = 0
        for k in i..<(i + len) { let c = b[k]; if c < 0x30 || c > 0x39 { return -1 }; v = v * 10 + Int(c - 0x30) }
        return v
    }
    let y = d(0, 4), mo = d(5, 2), da = d(8, 2), h = d(11, 2), mi = d(14, 2), se = d(17, 2)
    if y < 1970 || mo < 1 || mo > 12 || da < 1 || h < 0 || h > 23 || mi < 0 || mi > 59 || se < 0 || se > 59 { return nil }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
    let dim: Int
    switch mo { case 2: dim = leap ? 29 : 28; case 4, 6, 9, 11: dim = 30; default: dim = 31 }
    if da > dim { return nil }
    var ms = 0
    if n != 20 {
        if b[19] != 0x2E || n - 21 < 1 || n - 21 > 9 { return nil }
        var scale = 100
        for k in 20..<(n - 1) {
            let c = b[k]; if c < 0x30 || c > 0x39 { return nil }
            if scale > 0 { ms += Int(c - 0x30) * scale; scale /= 10 }
        }
    }
    // days from civil (Howard Hinnant), y >= 1970
    let yy = mo <= 2 ? y - 1 : y
    let era = yy / 400
    let yoe = yy - era * 400
    let doy = (153 * (mo > 2 ? mo - 3 : mo + 9) + 2) / 5 + da - 1
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
    let days = Int64(era) * 146097 + Int64(doe) - 719468
    return (((days * 24 + Int64(h)) * 60 + Int64(mi)) * 60 + Int64(se)) * 1000 + Int64(ms)
}
