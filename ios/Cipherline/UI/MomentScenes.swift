import SwiftUI

// The 21 full-screen moments, drawn from desktop's beat sheets (`components/moments/views/*.tsx`: the phase windows in each doc
// comment, the shapes from their SVG, the paths from `styles/moment-*.css`). iOS twin of Android ui/MomentScenes.kt —
// WRITTEN BLIND (never compiled). Design units = desktop CSS px; origin = stage centre.

func momentScene(_ id: String, _ pen: Pen, _ m: MStage) {
    pen.at(0, m.exitDrop()) { p in
        p.fade(m.alive()) { p in
            switch id {
            case "self-friend": selfFriend(p, m)
            case "note-to-self": noteToSelf(p, m)
            case "echo-everyone": echoEveryone(p, m)
            case "self-ping": selfPing(p, m)
            case "wish": wish(p, m)
            case "volume-ceiling": volumeCeiling(p, m)
            case "friends-100": school(p, m)
            case "servers-10": reef(p, m)
            case "coffee": coffee(p, m)
            case "new-year": newYear(p, m)
            case "anniversary": anniversary(p, m)
            case "self-fan": selfFan(p, m)
            case "double-general": doubleGeneral(p, m)
            case "revolving-door": revolvingDoor(p, m)
            case "first-ban": firstBan(p, m)
            case "first-server": firstServer(p, m)
            case "call-100": call100(p, m)
            case "pi-day": piDay(p, m)
            case "leap-day": leapDay(p, m)
            case "nye-call": nyeCall(p, m)
            case "first-friend": firstFriend(p, m)
            default: break
            }
        }
    }
}

private func selfFriend(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, -m.W * 0.3, m.H * 0.2)
    let fly = eInOut(seg(t, 500, 1750))
    let fx = lerp(-m.W * 0.55, 0, eInOut(seg(t, 500, 1750)))
    let fy = lerp(m.H * 0.3, 10, eOut(seg(t, 500, 1750))) - 150 * sin(.pi * fly) * (1 - fly * 0.2)
    let flutter = sinD(t / 5) * 9 * (1 - fly)
    let land = seg(t, 1750, 2050)
    let squash = (land > 0.001 && land < 0.999) ? 1 + 0.12 * sinD(land * 180) : 1
    p.fade(clamp01(seg(t, 500, 700))) { p in
        p.at(fx, fy, rot: flutter, sx: 1 / max(0.9, squash), sy: squash) { p in
            let flapOpen = eInOut(seg(t, 2300, 2800))
            p.rr(-130, -84, 260, 168, 10, hexC("#D8CDB4"))
            if flapOpen > 0.5 { p.fillD("M-130 -84 L0 -170 L130 -84 Z", hexC("#CFC2A6")) }
            if t > 3950 {
                let kp = eOut(seg(t, 3950, 4350))
                var q = p; q.ctx.clip(to: Path(CGRect(x: -130, y: -260, width: 260, height: 180)))
                q.keys(m, 0, -84 + 48 - 62 * kp, 88, face: "happy", sway: false)
            }
            let lift = eInOut(seg(t, 2800, 3850)), unfold = eInOut(seg(t, 3000, 3850))
            if lift > 0 {
                p.at(0, -lift * 128) { p in
                    p.rr(-104, -58, 208, 118, 6, hexC("#FAF6EA"))
                    p.txt("To:", -40, 40, 15, hexC("#6B5B3E"), weight: 500, align: 2); p.txt("you", -34, 40, 17, hexC("#2A2418"), weight: 600, align: 1)
                    let ph = 58 * unfold
                    if ph > 4 {
                        p.rr(-104, -58, 208, ph, 6, .white)
                        p.fade(unfold) { p in
                            p.txt("FRIEND REQUEST", 0, -58 + ph * 0.3, 12, hexC("#8A7A58"))
                            p.txt("From:", -40, -58 + ph * 0.68, 15, hexC("#6B5B3E"), weight: 500, align: 2); p.txt("you", -34, -58 + ph * 0.68, 17, hexC("#2A2418"), weight: 600, align: 1)
                        }
                    }
                }
            }
            p.fillD("M-130 -20 L0 32 L130 -20 L130 74 Q130 84 120 84 L-120 84 Q-130 84 -130 74 Z", hexC("#EDE5D2"))
            p.ln(-130, 84, -12, 26, hexC("#D8CDB4"), 2); p.ln(130, 84, 12, 26, hexC("#D8CDB4"), 2)
            if flapOpen < 0.5 { p.fillD("M-130 -84 L0 16 L130 -84 Z", hexC("#E4DAC3")) }
            let sealA = seg(t, 2050, 2800)
            if sealA < 0.4 {
                let ss = sealA > 0 ? 1 + sealA * 2 : 1
                p.fade(1 - sealA / 0.4) { p in p.at(0, 14, sx: ss) { q in q.circ(0, 0, 17, MC_FLASH); q.ring(0, 0, 12, hexC("#C94A3F"), 2) } }
            }
            if sealA > 0.001 && sealA < 0.9 { for i in 0..<6 { let a = Double(i) * 60 + 15, d = 60 * eOut(sealA); p.fade(1 - sealA) { $0.circ(cosD(a) * d, 14 + sinD(a) * d, 4, MC_FLASH) } } }
        }
    }
    let sk = seg(t, 4400, 4900)
    if sk > 0 {
        p.fade(clamp01(sk * 3)) { p in
            let sc = lerp(1.9, 1, eOut(sk))
            p.at(0, m.H * 0.2 + 40, rot: -7, sx: sc) { p in
                let w = min(m.W - 60, 360.0)
                p.rrs(-w / 2, -30, w, 60, 12, MC_FLASH, 4)
                p.txt("You played yourself.", 0, 0, 28, MC_FLASH, weight: 600, align: 0, maxW: w - 24)
            }
        }
    }
}

private func noteToSelf(_ p: Pen, _ m: MStage) {
    let t = m.t
    let sw = seg(t, 0, 700)
    p.fade(sw * (1 - seg(t, 3000, 3600))) { p in
        for row in 0...1 {
            let y = 150 + Double(row) * 20, ph = t / 900 + Double(row)
            var d = "M\(-m.W * 0.6) \(y)"
            for i in 0..<9 { d += " Q\(-m.W * 0.6 + Double(i) * 150 + 75) \(y + (i % 2 == 0 ? -1.0 : 1.0) * 22 * sin(ph)) \(-m.W * 0.6 + Double(i + 1) * 150) \(y)" }
            p.strokeD(d, MC_LUME.opacity(row == 0 ? 0.55 : 0.25), row == 0 ? 4 : 3)
        }
    }
    let up = eOut(seg(t, 500, 1700)), sink = eInOut(seg(t, 2500, 3300))
    let by = lerp(m.H * 0.3, 120, up) + 70 * sink + sinD(t / 3) * 6 * up * (1 - sink)
    if sink < 1 {
        p.fade(1 - sink) { p in
            p.at(0, by, rot: sinD(t / 4) * 4 * (1 - sink)) { p in
                let b = "M-12 -80 L12 -80 L12 -42 Q39 -28 39 6 L39 70 Q39 82 27 82 L-27 82 Q-39 82 -39 70 L-39 6 Q-39 -28 -12 -42 Z"
                p.fillD(b, MC_LUME.opacity(0.16)); p.strokeD(b, MC_LUME.opacity(0.75), 3)
                if t < 2300 { p.rr(-21, 2, 42, 64, 6, hexC("#F6F1E4")) }
                let pop = seg(t, 2000, 2500)
                if pop < 1 && pop > 0 { p.at(0, -80 - 70 * eOut(pop), rot: 25 * pop) { q in q.fade(1 - pop * 0.6) { $0.rr(-13, -12, 26, 24, 5, hexC("#B8865A")) } } }
                if t < 2000 { p.at(0, -90) { $0.rr(-13, -12, 26, 24, 5, hexC("#B8865A")) } }
            }
        }
    }
    let slide = eOut(seg(t, 2300, 3200)), unroll = eInOut(seg(t, 2800, 3600))
    if slide > 0 {
        let ny = lerp(40, -10, slide), nw = lerp(26, min(m.W - 50, 340), unroll)
        p.at(0, ny) { p in
            p.rr(-nw / 2, -80, nw, 190, 6, hexC("#F6F1E4"))
            p.rr(-nw / 2 - 7, -86, 14, 202, 7, hexC("#B8865A")); p.rr(nw / 2 - 7, -86, 14, 202, 7, hexC("#B8865A"))
            p.fade(unroll) { p in
                p.txt("Dear me,", 0, -36, 24, hexC("#6B4A2E"), weight: 600, align: 0, maxW: nw - 40)
                p.txt("Message delivered.", 0, 8, 22, hexC("#2A2418"), weight: 500, align: 0, maxW: nw - 40)
            }
            let pk = eOut(seg(t, 4300, 4800))
            if pk > 0 { p.fade(pk) { $0.txt("Read receipt: also you.", 0, 62 + 8 * (1 - pk), 22, MC_FLASH, weight: 600, align: 0, maxW: nw - 36) } }
        }
    }
}

private func echoEveryone(_ p: Pen, _ m: MStage) {
    let t = m.t
    let ground = seg(t, 0, 700)
    p.fade(ground) { p in p.rr(-m.W, 50, m.W * 2, 400, 0, hexC("#3A3052").opacity(0.35)); p.ln(-m.W, 50, m.W, 50, hexC("#B89A66").opacity(0.5), 2) }
    let words: [(String, Double)] = [("@everyone", 500), ("\u{2026}everyone", 1500), ("\u{2026}one", 2500)]
    for (i, w) in words.enumerated() {
        let k = eOut(seg(t, w.1, w.1 + 600)); if k <= 0 { continue }
        let out = i < 2 ? 1 - 0.55 * seg(t, words[i + 1].1, words[i + 1].1 + 600) : 1
        p.fade(k * out * (1 - Double(i) * 0.25)) { $0.txt(w.0, 0, -150 + Double(i) * 62 + 8 * (1 - k), 54 - Double(i) * 8, MC_TEXT, weight: 600, align: 0, maxW: m.W - 40) }
    }
    let tw = seg(t, 900, 4600)
    if tw > 0.001 && tw < 0.999 {
        let x = lerp(-m.W / 2 - 60, m.W / 2 + 60, tw), y = 20 - abs(sin(tw * 5 * .pi)) * 70
        let c = hexC("#B89A66")
        p.at(x, y, rot: tw * 900) { p in
            p.ring(0, 0, 40, c, 3.2)
            p.strokeD("M-36 -10 Q0 -42 36 -8 Q10 40 -32 12 Q-10 -20 26 -20 Q38 16 0 36 Q-28 20 -20 -16", c, 3)
            p.strokeD("M-26 -24 Q16 -4 20 32 M30 -24 Q-6 0 -22 30", hexC("#9C7F4F"), 3)
        }
        for i in 0..<3 { let dd = frac(tw * 3 + Double(i) * 0.33); p.fade(1 - dd) { $0.circ(x - 30 - dd * 50 - Double(i) * 14, 52 - dd * 18, 5 - dd * 3, c) } }
    }
    for (i, a0) in [2100.0, 3500.0].enumerated() {
        let k = seg(t, a0, a0 + 900)
        if k > 0.001 && k < 0.999 { p.fade(sin(k * .pi)) { $0.txt("chirp.", i == 0 ? -m.W * 0.28 : m.W * 0.26, 20 - 34 * k, 16, MC_MUTED, weight: 500) } }
    }
    p.punch(m, "It\u{2019}s just you in here.", 0, 120, 3600, 30, MC_LUME, maxW: m.W - 36)
}

private func selfPing(_ p: Pen, _ m: MStage) {
    let t = m.t
    let homeY = m.H * 0.3
    let appear = eBack(seg(t, 0, 500)), trip = seg(t, 500, 2900)
    func pos(_ k: Double) -> (Double, Double, Double) {
        let up = homeY + 20
        let kx = [0.0, -40, 40, 120, 0], ky = [8.0, -up * 0.9, -up, -up * 0.9, 0], kr = [0.0, -20, 160, 340, 720], kk = [0.0, 0.4, 0.5, 0.6, 1]
        var i = 0; while i < 3 && k > kk[i + 1] { i += 1 }
        let f = eInOut((k - kk[i]) / (kk[i + 1] - kk[i]))
        return (lerp(kx[i], kx[i + 1], f), lerp(ky[i], ky[i + 1], f), lerp(kr[i], kr[i + 1], f))
    }
    for tr in 0...1 {
        let lag = 0.04 + Double(tr) * 0.04
        if trip > lag && trip < 1 { let (x, y, r) = pos(trip - lag); p.fade((1 - trip) * 0.6) { q in q.at(x, homeY + y, rot: r) { $0.circ(0, 0, 36, MC_LUME.opacity(tr == 0 ? 0.35 : 0.18)) } } }
    }
    let (dx, dy, dr) = trip > 0 ? pos(trip) : (0, 8, 0)
    let land = seg(t, 2900, 3250)
    let sq = (land > 0.001 && land < 0.999) ? 1 + 0.3 * sinD(land * 180) : 1
    let sc = t < 500 ? appear : 1
    p.at(dx, homeY + dy, rot: dr, sx: sc * sq, sy: sc / (sq > 1 ? 1.2 : 1)) { p in
        p.circ(0, 0, 38, MC_LUME)
        p.at(0, 0, rot: -dr) { $0.txt("@", 0, 2, 42, MC_ABYSS, weight: 600) }
    }
    for r in 0...1 { let k = seg(t, 2900 + Double(r) * 180, 4000 + Double(r) * 180); if k > 0.001 && k < 0.999 { p.fade(1 - k) { $0.ring(0, homeY, 40 * (1 + k * 1.6), MC_LUME, 3) } } }
    p.pill(m, [("Ping!", true), (" \u{2026}it was you.", false)], homeY - 90, 2950)
}

private func wish(_ p: Pen, _ m: MStage) {
    let t = m.t
    let x0 = -m.W * 0.48, y0 = m.top + m.H * 0.13, x1 = m.W * 0.44, y1 = m.top + m.H * 0.35
    let glints: [(Double, Double)] = [(-28, -30), (-14, -26), (0, -22), (14, -18), (28, -14)]
    for (i, g) in glints.enumerated() {
        let k = seg(t, 850 + Double(i) * 300, 850 + Double(i) * 300 + 1800); if k <= 0 || k >= 1 { continue }
        let a = k < 0.15 ? k / 0.15 : 1 - (k - 0.15) / 0.85 * 0.9
        p.fade(a) { $0.circ(m.vw * g.0, m.vh * g.1 + 26 * k, 6 * (k < 0.15 ? 1.4 * k / 0.15 : 1.4 - k), hexC("#FFE9AA")) }
    }
    let f = seg(t, 0, 2500)
    if f > 0 && f < 1 {
        let mv = f < 0.2 ? 0 : eInOut((f - 0.2) / 0.8)
        let x = lerp(x0, x1, mv), y = lerp(y0, y1, mv)
        let a = f < 0.2 ? f / 0.2 : (f > 0.9 ? (1 - f) / 0.1 : 1)
        let tail = t < 500 ? 0 : lerp(0.05, 1, eOut(seg(t, 500, 1100))) * (1 - 0.4 * seg(t, 1100, 2500))
        p.fade(a) { p in
            p.at(x, y, rot: 10) { p in
                let tl = 460 * tail
                p.ctx.fill(Path(CGRect(x: -tl, y: -5, width: tl, height: 10)), with: .linearGradient(Gradient(colors: [MC_GLOW.opacity(0), hexC("#FFE9AA").opacity(0.55), hexC("#FFF6D6")]), startPoint: CGPoint(x: -tl, y: 0), endPoint: .zero))
                p.at(0, 0, rot: 300 * f, sx: f < 0.2 ? 0.3 + f / 0.2 * 0.7 : 1) { q in
                    q.fillD("M0 -34 L6.8 -6.8 L34 0 L6.8 6.8 L0 34 L-6.8 6.8 L-34 0 L-6.8 -6.8 Z", hexC("#FFF6D6")); q.circ(0, 0, 10, MC_GLOW)
                }
            }
        }
    }
    p.pill(m, [("11:11", true), (" \u{2014} make a wish.", false)], -m.H * 0.04, 2100, size: 26)
}

private func volumeCeiling(_ p: Pen, _ m: MStage) {
    let t = m.t
    let peek = eOut(seg(t, 0, 500)), pop = eBack(seg(t, 500, 950)), duck = eInOut(seg(t, 5300, 5900))
    let baseY = m.H * 0.3
    let y = baseY + 90 * (1 - max(peek * 0.5, pop)) + 140 * duck
    let trem = (t > 800 && t < 5300) ? sinD(t * 1.5) * 2.2 : 0
    for i in 0...2 { for side in [-1.0, 1.0] {
        let k = frac((t - 800) / 1100 + Double(i) * 0.33); if t < 800 || t > 3000 { continue }
        p.fade((1 - k) * 0.9) { q in q.at(side * (95 + k * 70), y - 20) { $0.strokeD(side < 0 ? "M10 -34 Q-10 0 10 34" : "M-10 -34 Q10 0 -10 34", MC_GLOW, 5) } }
    } }
    p.at(trem, y, sx: 1.36) { p in
        p.at(-55, -46) { k in
            k.ln(46, 54, 46, 74, MC_LUME, 13); k.ln(64, 54, 64, 74, MC_LUME, 13)
            k.strokeD("M30 54 Q10 50 14 30 Q16 20 24 22", MC_LUME, 13); k.strokeD("M80 54 Q100 50 96 30 Q94 20 86 22", MC_LUME, 13)
            k.fillD("M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z", MC_LUME)
            k.strokeD("M37 33 L45 37 L37 41", MC_ABYSS, 3.5); k.strokeD("M73 33 L65 37 L73 41", MC_ABYSS, 3.5); k.strokeD("M48 46 Q55 42 62 46", MC_ABYSS, 3.5)
        }
    }
    p.pill(m, [("200%", true), (" is the ceiling.", false)], y - 150, 1300)
}

private func school(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, 0, 0)
    let colors = [MC_LUME, hexC("#3BEAD6"), hexC("#12B79F"), MC_GLOW, MC_BLUE]
    let spin = (t - 500) / 1000 * 14
    let scatter = eIn(seg(t, 7800, 8500))
    let sc = min(1, m.W / 520) * 1.05
    for i in 0..<100 {
        let ring = i % 3
        let a0 = Double(i) * 3.6 + Double(ring) * 1.2
        let r = (190 + Double(ring) * 38) * sc
        let d = 500 + Double((i * 37) % 23) * 22
        let arrive = eOut(seg(t, d, d + 1900)); if arrive <= 0 { continue }
        let a = a0 + spin * (1 - 0.8 * seg(t, 2900, 6800)) + (1 - arrive) * 170
        let rad = lerp(max(m.W, m.H) * 0.8, r, arrive) + scatter * m.H
        let fs = (0.8 + Double((i * 13) % 5) * 0.1) * 1.3
        p.at(cosD(a) * rad, sinD(a) * rad * 0.92, rot: a + 90, sx: fs) { q in
            q.fade(arrive) { q in
                q.fillD("M0 -9 Q7 -2 4 8 L0 5 L-4 8 Q-7 -2 0 -9 Z", colors[(i * 7) % colors.count]); q.circ(0, -4, 1.1, MC_ABYSS)
            }
        }
    }
    p.punch(m, "100", 0, -22, 2400, 88, MC_LUME)
    p.punch(m, "friends. That\u{2019}s officially a school.", 0, 52, 2700, 26, MC_TEXT, maxW: m.W - 30)
}

private func reef(_ p: Pen, _ m: MStage) {
    let t = m.t
    let shapes = ["M30 120 L30 70 Q30 50 16 40 L16 18 M30 70 Q30 52 44 44 L44 10 M16 40 L6 30 M44 44 L56 34", "M30 120 L30 30 M30 80 L12 60 L12 36 M30 64 L48 46 L48 22 M30 46 L40 30", "M30 120 Q28 90 20 76 Q10 60 14 40 M24 84 Q40 70 42 50 Q44 34 36 20 M42 56 Q54 48 52 34"]
    let cols = [MC_LUME, MC_FLASH, MC_GLOW, MC_BLUE, MC_PINK]
    let sink = eInOut(seg(t, 7300, 8000))
    let floorY = m.bot + 20 + sink * 300
    for i in 0..<10 {
        let g = eOut(seg(t, 500 + Double(i) * 170, 500 + Double(i) * 170 + 900)); if g <= 0 { continue }
        let h = 0.75 + Double((i * 7) % 5) * 0.12
        let k = 1.5 * min(1, m.W / 480) * h
        p.at((-44 + Double(i) * 9.6) * m.vw, floorY, sx: k, sy: k * g) { q in q.at(-30, -120) { $0.strokeD(shapes[i % 3], cols[i % 5], 9) } }
    }
    for i in 0..<14 {
        let x = (-42 + Double(i) * 6.3) * m.vw, d = 500 + Double((i * 263) % 3400)
        let k = frac((t - d) / 2600); if t < d { continue }
        p.fade(sin(k * .pi) * 0.7) { $0.ring(x, floorY - k * m.H * 0.6, Double(8 + (i % 4) * 4) / 2, hexC("#BDEBFF"), 2) }
    }
    p.punch(m, "Ten servers.", 0, -50, 2400, 44, MC_TEXT)
    p.punch(m, "You\u{2019}ve built a reef.", 0, 8, 2750, 30, MC_LUME)
}

private func coffee(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, m.W * 0.3, -m.H * 0.1)
    let inK = eOut(seg(t, 500, 1900)), outK = eInOut(seg(t, m.exitAt, m.exitAt + m.exitDur))
    let x = lerp(m.W * 0.75, 0, inK) + outK * m.W * 0.6
    let bob = (t >= 1900 && t <= 6300) ? -6 - 6 * sinD(((t - 1900) / 1100) * 180 + 270) : 0
    p.at(x, -50 + bob, rot: lerp(-8, 0, inK) + outK * 6) { p in
        p.keys(m, 0, 0, 150, face: "happy")
        let off = eBack(seg(t, 1800, 2300))
        p.at(-80 - 14 * off, 52, rot: lerp(14, -6, off)) { p in
            for i in 0...2 {
                let k = frac((t - 600 - Double(i) * 500) / 1600); if t < 600 + Double(i) * 500 || t > 6300 { continue }
                p.fade(sin(k * .pi) * 0.7) { $0.strokeD("M\(8 + Double(i) * 12) \(10 - 26 * k) Q\(Double(i) * 12) \(-8 - 26 * k) \(8 + Double(i) * 12) \(-20 - 26 * k)", MC_TEXT, 3) }
            }
            p.at(-40, -35, sx: 1.25) { q in
                q.strokeD("M46 16 Q62 16 60 30 Q58 42 44 40", MC_TEXT, 6, round: false)
                q.fillD("M4 8 L48 8 L44 50 Q43 54 38 54 L14 54 Q9 54 8 50 Z", MC_TEXT)
                q.strokeD("M8 14 L44 14", hexC("#6B4A2E"), 5, round: false)
                q.fillD("M17 30 Q26 22 35 30 Q26 42 17 30", MC_LUME)
            }
        }
    }
    p.pill(m, [("Twelve hours straight. ", false), ("Coffee\u{2019}s on Keys.", true)], -m.H * 0.22, 2200, size: 22)
}

private func newYear(_ p: Pen, _ m: MStage) {
    let t = m.t
    let bursts: [(Double, Double, Color, Double)] = [(-26, -18, MC_LUME, 100), (22, -26, MC_GLOW, 850), (-6, -34, MC_PINK, 1600), (30, 4, MC_BLUE, 2300)]
    for (bx0, by0, c, d) in bursts {
        let bx = bx0 * m.vw, by = by0 * m.vh
        let rise = seg(t, d, d + 1000)
        if rise > 0.001 && rise < 0.999 { let e = eIn(rise); p.fade(1 - rise * 0.3) { $0.ring(bx + sinD(rise * 1080) * 6, lerp(m.bot, by, e), 8, c, 3) } }
        let k = seg(t, d + 1000, d + 3400)
        if k > 0 && k < 1 {
            let e = eOut(min(1, k * 2.2))
            for j in 0..<14 {
                let a = Double(j) * (360.0 / 14), r = 110 * e
                p.fade((1 - k) * (1 - k)) { q in
                    q.circ(bx + cosD(a) * r, by + sinD(a) * r + 70 * k * k, 5 * (1 - k * 0.5), c)
                    q.circ(bx + cosD(a) * r * 0.6, by + sinD(a) * r * 0.6 + 40 * k * k, 3, c)
                }
            }
            if k < 0.12 { p.fade(1 - k / 0.12) { $0.circ(bx, by, 40 * (k / 0.12), Color.white.opacity(0.6)) } }
        }
    }
    p.punch(m, "Happy New Year!", 0, 20, 1600, 46, MC_GLOW, maxW: m.W - 30)
    p.punch(m, "Fireworks, but underwater.", 0, 76, 2000, 26, MC_TEXT, maxW: m.W - 30)
}

private func anniversary(_ p: Pen, _ m: MStage) {
    let t = m.t
    let lead = seg(t, 0, 600)
    if lead > 0.001 && lead < 0.999 && t < 500 { p.fade(sin(lead * .pi)) { $0.ring(0, lerp(m.H * 0.4, 60, lead) + sinD(t) * 4, 10, hexC("#BDEBFF"), 2.5) } }
    let up = eOut(seg(t, 500, 1500)), sink = eInOut(seg(t, 7800, 8500))
    let dy = (1 - up) * (m.H * 0.45) + sink * (m.H * 0.5)
    if up > 0 {
        p.at(-60, 30 + dy) { p in
            p.at(-80, -75) { q in
                let fk = seg(t, 1500, 6500)
                if fk > 0 && fk < 1 { let wob = sinD(t / 3) * 3; q.ring(80 + wob, 8 - 2 * sinD(t / 2), 7, hexC("#BDEBFF"), 2.5); q.circ(80 + wob, 8, 3, MC_GLOW) }
                else if fk >= 1 { q.ring(80, 8, 7, hexC("#BDEBFF"), 2.5) }
                for i in 0..<5 { let k = frac((t - 1600 - Double(i) * 600) / 2600); if t < 1600 || t > 6500 { continue }; q.fade(1 - k) { $0.ring(80 + sinD(k * 540 + Double(i) * 70) * 12, 4 - k * 120, Double(3 + i % 2), hexC("#BDEBFF"), 1.6) } }
                q.rr(76, 16, 8, 34, 3, MC_TEXT); q.rr(14, 50, 132, 44, 10, MC_PINK)
                q.fillD("M14 64 Q30 78 46 64 Q62 78 78 64 Q94 78 110 64 Q126 78 146 64 L146 60 L14 60 Z", MC_TEXT)
                q.rr(4, 90, 152, 52, 12, MC_LUME); q.circ(34, 116, 5, MC_GLOW); q.circ(80, 120, 5, MC_GLOW); q.circ(126, 116, 5, MC_GLOW); q.rr(0, 138, 160, 10, 5, MC_MUTED)
            }
        }
    }
    let kk = eBack(seg(t, 1200, 1800))
    if kk > 0 { p.keys(m, 80, 50 + dy + (1 - kk) * 90, 112, face: "happy", party: true, waveArm: (t >= 1800 && t <= 5000) ? 1 : 0) }
    p.punch(m, "Happy Cipherversary.", 0, -120, 1700, 38, MC_TEXT, maxW: m.W - 24)
    p.punch(m, "Thanks for sticking around.", 0, -70, 2150, 24, MC_GLOW, maxW: m.W - 24)
}

private func selfFan(_ p: Pen, _ m: MStage) {
    let t = m.t
    for i in 0..<12 {
        let x = (-260 + Double(i) * 47) * min(1, m.W / 520), d = Double((i * 311) % 3600)
        let k = frac((t - d) / 3200); if t < d { continue }
        p.fade(sin(k * .pi) * 0.85) { p in
            let y = m.bot - k * m.H * 0.75, xx = x + sinD(k * 540 + Double(i) * 40) * 14
            switch i % 3 {
            case 0: p.at(xx, y) { $0.fillD("M0 10 C-10 2 -12 -3 -9 -7 C-6 -11 -2 -9 0 -6 C2 -9 6 -11 9 -7 C12 -3 10 2 0 10 Z", MC_FLASH) }
            case 1: p.at(xx, y) { $0.fillD("M0 -12 L3 -4 L11 -4 L5 1 L7 9 L0 4 L-7 9 L-5 1 L-11 -4 L-3 -4 Z", MC_GLOW) }
            default: p.ring(xx, y, 9, MC_LUME, 3)
            }
        }
    }
    let up = eOut(seg(t, 500, 1300)), down = eInOut(seg(t, 6500, 7100))
    let ky = 50 + (1 - up) * m.H * 0.4 + down * m.H * 0.4
    p.keys(m, 0, ky, 140, face: "happy")
    let swing = eBack(seg(t, 1200, 1700))
    if swing > 0 {
        let wave = (t > 1700 && t < 4700) ? sinD((t - 1700) / 1500 * 360 * 1.5) * 18 : 0
        p.at(46, ky - 20, rot: -30 + 30 * swing + wave, sx: swing) { p in
            p.at(-11.5, -140) { q in
                q.rr(8, 10, 7, 138, 3.5, hexC("#C9A06A"))
                q.fillD("M15 16 L166 52 L15 88 Z", MC_FLASH); q.fillD("M15 16 L33 20.3 L33 83.7 L15 88 Z", MC_GLOW); q.strokeD("M15 16 L166 52 L15 88", hexC("#C94A3F"), 2)
                q.txt("#1 FAN", 90, 52, 19, MC_TEXT, weight: 600); q.circ(11.5, 9, 7, MC_GLOW)
            }
        }
    }
    p.pill(m, [("Your biggest fan. ", false), ("(It\u{2019}s you.)", true)], -m.H * 0.22, 2000, size: 22)
}

private func sign(_ p: Pen, _ m: MStage) {
    p.rr(-7, -50, 14, 100, 4, hexC("#5B6788")); p.rr(-85, -75, 170, 60, 14, hexC("#1C2542")); p.rrs(-85, -75, 170, 60, 14, hexC("#2A3558"), 3)
    p.txt("# general", 0, -45, 28, MC_TEXT, weight: 600)
}
private func doubleGeneral(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, 0, 0)
    let inK = eOut(seg(t, 500, 1500)), spring = eBack(seg(t, 1500, 1800)), out = eInOut(seg(t, m.exitAt, m.exitAt + m.exitDur))
    let gap = lerp(m.W * 0.75, 70, inK) + 24 * spring + out * 80
    let look = (t >= 1900 && t <= 3900) ? sinD((t - 1900) / 2000 * 360 * 2) * 6 : 0
    let shrug = (t > 3200 && t < 3900) ? -10 * sinD((t - 3200) / 700 * 180) : 0
    p.at(-gap, 40 + shrug, rot: look) { sign($0, m) }
    p.at(gap, 40 + shrug, rot: -look) { sign($0, m) }
    let bonk = seg(t, 1500, 2000); if bonk > 0.001 && bonk < 0.999 { p.fade(1 - bonk) { $0.txt("!", 0, -80 - bonk * 30, 64, MC_FLASH, weight: 600) } }
    p.pill(m, [("#general", true), (", meet ", false), ("#general", true), (".", false)], -m.H * 0.2, 2100, size: 24)
}

private func revolvingDoor(_ p: Pen, _ m: MStage) {
    let t = m.t
    let show = seg(t, 0, 500)
    p.fade(show) { p in
        p.rr(-114, -110, 228, 256, 10, hexC("#1C2542").opacity(0.85)); p.rrs(-114, -110, 228, 256, 10, MC_BORDER, 4)
        p.fillD("M-120 -104 Q0 -150 120 -104 L120 -96 L-120 -96 Z", hexC("#243056"))
        p.rr(-8, -96, 16, 242, 0, hexC("#5B6788"))
        let spin = t < 1300 ? 0 : eInOut(seg(t, 1300, 3100)) * 360
        for i in 0...3 {
            let w = abs(cosD(spin + Double(i) * 90))
            p.ln(0, -90, 0, 130, hexC("#9AD9E8").opacity(0.5), 5)
            p.at(0, 20, sx: max(0.05, w), sy: 1) { $0.rr(-52, -110, 52, 220, 6, hexC("#BDEBFF").opacity(0.14)) }
        }
    }
    let inK = eInOut(seg(t, 500, 1500)), outK = eOut(seg(t, 2800, 3300))
    let kx = lerp(-m.W * 0.55, -20, inK) * (1 - outK) + lerp(-20, -m.W * 0.32, outK) * outK
    let wob = (t >= 3300 && t <= 4400) ? sinD((t - 3300) / 1100 * 720) * 8 : 0
    p.fade((t >= 1500 && t <= 2800) ? 0.25 : 1) { $0.keys(m, kx, 50, 110, face: "awake", sway: false, rot: wob) }
    if t >= 3300 && t <= 4400 { for i in 0...2 { let a = t / 3 + Double(i) * 120; p.fade(0.9) { $0.star4(kx + cosD(a) * 40, 5 + sinD(a) * 10, 8, MC_GLOW) } } }
    p.pill(m, [("Welcome back. ", false), ("That was quick.", true)], -m.H * 0.2, 3100, size: 24)
}

private func firstBan(_ p: Pen, _ m: MStage) {
    let t = m.t
    let show = seg(t, 0, 500)
    let fl = eInOut(seg(t, 1500, 3600))
    p.fade(show * (1 - 0.85 * seg(t, 3000, 3700))) { p in
        p.at(-100 + fl * 20, 20 - fl * 150) { q in
            q.circ(0, 0, 38, hexC("#1C2542")); q.circ(0, -9, 13, hexC("#5B6788"))
            q.fillD("M-23 26 Q0 -2 23 26 Q12 36 0 36 Q-12 36 -23 26 Z", hexC("#5B6788"))
            if t > 1450 { q.fade(eOut(seg(t, 1500, 1900))) { $0.ring(0, 0, 46, hexC("#BDEBFF"), 3); $0.circ(-14, -20, 6, Color.white.opacity(0.35)) } }
        }
    }
    p.fade(show) { $0.at(60, 70) { q in q.rr(-80, -14, 160, 34, 10, hexC("#6B4A2E")); q.rr(-70, -20, 140, 14, 7, hexC("#9A6E46")) } }
    let wind = eInOut(seg(t, 500, 1250)), bang = eIn(seg(t, 1250, 1450))
    let rot = lerp(lerp(-14, -62, wind), 6, bang)
    p.fade(show) { p in p.at(70, 50, rot: rot) { q in q.at(-212, -35) { g in g.rr(80, 27, 180, 16, 8, hexC("#9A6E46")); g.rr(0, 0, 80, 70, 12, hexC("#B8865A")); g.rr(0, 12, 80, 9, 0, MC_GLOW); g.rr(0, 49, 80, 9, 0, MC_GLOW) } } }
    let sh = seg(t, 1450, 2400)
    if sh > 0.001 && sh < 0.999 {
        for r in 0...1 { let k = clamp01(sh * 1.3 - Double(r) * 0.2); p.fade(1 - k) { $0.ring(60, 56, 20 + k * 150, MC_GLOW, 4) } }
        for i in 0..<8 { let a = Double(i) * 45 + 10, d = 20 + 90 * eOut(sh); p.fade(1 - sh) { $0.ring(60 + cosD(a) * d, 56 + sinD(a) * d - 10, 6, hexC("#BDEBFF"), 2) } }
    }
    p.pill(m, [("Justice has been served.", false)], -m.H * 0.18, 2600, size: 24)
}

private func firstServer(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, 0, 40)
    p.punch(m, "Your first server.", 0, -170, 2500, 30, MC_TEXT, maxW: m.W - 24)
    let rise = eOut(seg(t, 500, 1400))
    if rise > 0 {
        p.at(0, 70 + (1 - rise) * 90, sx: rise) { q in
            q.fillD("M-120 -14 Q-118 30 0 40 Q118 30 120 -14 Q0 20 -120 -14 Z", hexC("#7B5A3A"))
            q.ov(-120, -26, 240, 52, hexC("#F2D49B")); q.ov(-104, -18, 208, 36, hexC("#E7C58A").opacity(0.55))
        }
    }
    let drop = seg(t, 1200, 1900)
    if drop > 0 {
        let y = lerp(-240, 6, eIn(min(1, drop * 1.3)))
        let sq = drop > 0.75 ? 1 - 0.16 * sinD((drop - 0.75) / 0.25 * 180) : 1
        p.at(-30, y - 30, sx: 1 / sq, sy: sq) { $0.keys(m, 0, 0, 92, face: "happy", sway: drop >= 1) }
    }
    let pole = eOut(seg(t, 1900, 2400)), cloth = eOut(seg(t, 2300, 2800))
    if pole > 0 {
        p.at(40, 40) { q in
            q.rr(-2.5, -110 * pole, 5, 110 * pole, 2, hexC("#C9A06A"))
            if cloth > 0 {
                q.at(2, -108, sx: cloth, sy: 1) { c in
                    let wv = sinD(t / 3) * 5
                    c.fillD("M0 0 L70 \(wv) L58 22 L70 \(44 + wv) L0 44 Z", MC_LUME); c.circ(22, 22, 9, MC_ABYSS); c.rr(20, 16, 4, 14, 2, MC_LUME)
                }
            }
        }
    }
    let sg = eOut(seg(t, 2500, 3000))
    if sg > 0 { p.fade(sg) { $0.at(-110, 20) { q in q.rr(-3, -10, 6, 50, 3, hexC("#6B4A2E")); q.rr(-33, -50, 66, 44, 8, hexC("#B8865A")); q.rr(-29, -46, 58, 36, 5, hexC("#E7C593")); q.ln(0, -40, 0, -16, hexC("#6B4A2E"), 4) } } }
    p.pill(m, [("Population: 1.", false)], 150, 2900, size: 26)
}

private func call100(_ p: Pen, _ m: MStage) {
    let t = m.t
    let y0 = -m.H * 0.22
    p.punch(m, "Your 100th call.", 0, y0 - 90, 2600, 26, MC_MUTED)
    let pop = eBack(seg(t, 0, 500))
    p.at(0, y0, sx: pop) { p in
        p.rr(-100, -58, 200, 116, 18, MC_DEEP); p.rrs(-100, -58, 200, 116, 18, MC_BORDER, 2)
        let h = t >= 2200 ? "1" : "0"
        let tt = t >= 2200 ? "0" : "9"
        let o = t >= 2200 ? "0" : ["7", "8", "9"][min(2, Int(floor(seg(t, 500, 2200) * 3)))]
        p.txt(h, -56, 0, 76, h == "1" ? MC_GLOW : MC_TEXT, weight: 600); p.txt(tt, 0, 0, 76, MC_TEXT, weight: 600); p.txt(o, 56, 0, 76, MC_TEXT, weight: 600)
    }
    let burst = seg(t, 2200, 2900)
    if burst > 0.001 && burst < 0.999 {
        p.fade(1 - burst) { $0.ring(0, y0, 60 + 100 * eOut(burst), MC_LUME, 3) }
        let cs = [MC_LUME, MC_GLOW, MC_PINK, MC_BLUE]
        for i in 0..<10 { let a = Double(i) * 36 + 12, d = 70 + 80 * eOut(burst); p.fade(1 - burst) { $0.circ(cosD(a) * d, y0 + sinD(a) * d, 4, cs[i % 4]) } }
    }
    let mic = eBack(seg(t, 2600, 3100))
    if mic > 0 {
        p.at(150, y0 + 4, rot: (t >= 3100 && t <= 3500) ? sinD((t - 3100) * 2) * 10 : 0, sx: mic) { q in
            q.at(-24, -30) { k in k.rr(16, 2, 16, 30, 8, MC_MUTED); k.strokeD("M8 26 Q8 44 24 44 Q40 44 40 26", MC_MUTED, 4.5); k.strokeD("M24 44 V54 M15 55 H33", MC_MUTED, 4.5); k.ln(6, 6, 42, 52, MC_FLASH, 6) }
        }
    }
    p.pill(m, [("100 calls. Somebody was on mute.", false)], y0 + 96, 2900, size: 22)
}

private func piDay(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, m.W * 0.35, 20)
    p.punch(m, "3/14, 1:59.", 0, -190, 2600, 28, MC_MUTED)
    let roll = eOut(seg(t, 500, 1900))
    let px = lerp(m.W * 0.75, 0, roll)
    let ringK = eOut(seg(t, 1800, 2400))
    if ringK > 0 {
        p.fade(ringK) { p in
            let pi = Array("3.14159265358979323846264338327950288419")
            let turn = (t - 1800) / 60000 * 360
            for (i, ch) in pi.enumerated() { let a = Double(i) * (360.0 / Double(pi.count)) - 90 + turn; let rr = 110 * lerp(1.4, 1, ringK); p.txt(String(ch), cosD(a) * rr, 20 + sinD(a) * rr, 17, MC_LUME, weight: 600) }
        }
    }
    p.at(px, 20, rot: -(1 - roll) * 540) { q in
        q.circ(0, 0, 62, hexC("#C2415A")); q.circ(0, 0, 40, hexC("#E0627C").opacity(0.55))
        let wedge = "M0 0 L23.7 -57.3 A62 62 0 1 0 57.3 -23.7 Z"
        q.fillD(wedge, hexC("#E3B26B")); q.dashD("M23.7 -57.3 A62 62 0 1 0 57.3 -23.7", hexC("#C98B3F"), 8, 9, 6)
    }
    let sl = eOut(seg(t, 2300, 3000))
    if sl > 0 { p.at(px + 70 * sl, 20 - 30 * sl) { q in q.fillD("M0 0 L23.7 -57.3 A62 62 0 0 1 57.3 -23.7 Z", hexC("#E3B26B")); q.dashD("M23.7 -57.3 A62 62 0 0 1 57.3 -23.7", hexC("#C98B3F"), 8, 9, 6) } }
    for i in 0...1 { let k = frac((t - 2300 - Double(i) * 600) / 1700); if t > 2300 { p.fade(sin(k * .pi) * 0.7) { $0.strokeD("M\(90 + Double(i) * 22) \(-30 - 34 * k) Q\(82 + Double(i) * 22) \(-48 - 34 * k) \(90 + Double(i) * 22) \(-62 - 34 * k)", MC_TEXT, 3) } } }
    let kk = eBack(seg(t, 1400, 2000)); if kk > 0 { p.keys(m, -100, 40 + (1 - kk) * 80, 104, face: "happy", waveArm: (t > 2000 && t < 5000) ? 1 : 0) }
    p.pill(m, [("Happy Pi Day. Keys brought pie.", false)], 150, 2600, size: 24)
}

private func leapDay(_ p: Pen, _ m: MStage) {
    let t = m.t
    p.notice(m, 0, 0)
    let pop = eBack(seg(t, 0, 500)), flip = eInOut(seg(t, 1500, 2200))
    p.at(0, -20, sx: pop) { p in
        p.rr(-100, -115, 200, 230, 14, MC_TEXT); p.rr(-100, -115, 200, 44, 14, MC_FLASH)
        for i in 0...3 { p.circ(-66 + Double(i) * 44, -118, 6, MC_DEEP) }
        func page(_ num: String, _ sc: Double) { p.at(0, 0, sx: 1, sy: sc) { q in q.txt("FEBRUARY", 0, -48, 22, MC_FLASH, weight: 600); q.txt(num, 0, 30, 110, MC_ABYSS, weight: 600) } }
        if flip < 0.5 { page("28", 1 - flip * 2) } else { page("29", (flip - 0.5) * 2) }
        if flip >= 1 { for (i, s) in [(-98.0, -46.0), (98, -34), (-86, 60), (92, 70)].enumerated() { let k = seg(t, 1950 + Double(i) * 60, 2500 + Double(i) * 60); p.fade(sin(k * .pi)) { $0.star4(s.0, s.1 - 5, 11, MC_GLOW) } } }
    }
    let jump = seg(t, 2200, 3100)
    if jump > 0 {
        let x = lerp(-m.W * 0.6, -10, eInOut(jump)), y = lerp(60, -150, eOut(jump)) - 140 * sin(.pi * jump)
        let sq = jump > 0.85 ? 1 - 0.18 * sinD((jump - 0.85) / 0.15 * 180) : 1
        p.at(x, y - 25, sx: 1 / sq, sy: sq) { q in
            q.ov(-30, -15, 60, 30, hexC("#4ADE80")); q.ov(-19, -3, 38, 16, hexC("#B6F2C9"))
            q.circ(-14, -18, 11, hexC("#4ADE80")); q.circ(14, -18, 11, hexC("#4ADE80")); q.circ(-14, -19, 7, MC_TEXT); q.circ(14, -19, 7, MC_TEXT); q.circ(-13, -18, 3.4, MC_ABYSS); q.circ(15, -18, 3.4, MC_ABYSS)
            q.strokeD("M-12 -2 Q0 6 12 -2", hexC("#1F7A44"), 2.6)
        }
    }
    p.pill(m, [("Bonus day. Try not to waste it.", false)], 170, 2600, size: 24)
}

private func nyeCall(_ p: Pen, _ m: MStage) {
    let t = m.t
    let spots: [(Double, Double, Color, Double)] = [(-27, -26, MC_GLOW, 100), (25, -32, MC_PINK, 650), (-4, -38, MC_LUME, 1200), (32, -8, MC_TEXT, 1650), (-33, -6, MC_BLUE, 2050), (17, -21, MC_GLOW, 2450)]
    for (bx0, by0, c, d) in spots {
        let bx = bx0 * m.vw, by = by0 * m.vh * 0.8
        let rise = seg(t, d, d + 800)
        if rise > 0.001 && rise < 0.999 { let yy = lerp(m.H * 0.08, by, eIn(rise)); p.fade(1 - rise * 0.2) { $0.ln(bx, yy, bx, yy + 16, MC_TEXT, 4) } }
        let k = seg(t, d + 800, d + 2800)
        if k > 0 && k < 1 {
            let e = eOut(min(1, k * 2))
            for j in 0..<16 { let a = Double(j) * 22.5, r0 = 20 + 70 * e; p.fade(1 - k) { $0.ln(bx + cosD(a) * r0, by + sinD(a) * r0, bx + cosD(a) * (r0 + 22 * (1 - k)), by + sinD(a) * (r0 + 22 * (1 - k)), c, 3) } }
            for j in 0..<10 { let a = Double(j) * 36 + 18, r0 = 60 * e; p.fade((1 - k) * (1 - k)) { $0.circ(bx + cosD(a) * r0, by + sinD(a) * r0 + 90 * k * k, 3, c) } }
        }
    }
    let yr = eBack(seg(t, 1400, 2400))
    let cal = Calendar.current; let now = Date()
    let year = cal.component(.month, from: now) == 12 ? cal.component(.year, from: now) + 1 : cal.component(.year, from: now)
    if yr > 0 { p.fade(yr) { $0.txt(String(year), 0, -m.H * 0.08, 78, MC_GLOW, weight: 600) } }
    p.pill(m, [("Midnight, mid-call.", true), (" Happy New Year!", false)], m.H * 0.02, 2400, size: 22)
}

private func firstFriend(_ p: Pen, _ m: MStage) {
    let t = m.t
    let pal = [hexC("#25E0C8"), hexC("#3BEAD6"), hexC("#A8FFF1"), hexC("#5E8EE0"), hexC("#25E0C8"), hexC("#8FB8FF"), hexC("#3BEAD6"), MC_GLOW]
    let rk = seg(t, 0, 700); if rk > 0.001 && rk < 0.999 { p.fade(1 - rk) { $0.ring(0, 0, 20 + 260 * eOut(rk), MC_LUME, 4) } }
    let sc = min(m.W / 700, 1) * 1.6
    for i in 0..<48 {
        let ang = (Double(i) / 48) * 2 * .pi + Double((i * 37) % 11) / 30
        let dist = (i % 2 == 1 ? 170.0 : 250.0) + Double((i * 53) % 90)
        let d = 150 + Double(i % 6) * 22, dur = 2500 + Double((i * 71) % 600)
        let k = seg(t, d, d + dur); if k <= 0 || k >= 1 { continue }
        let fly = eOut(min(1, k * 3)), sink = (50 + Double((i * 29) % 70)) * k
        let x = cos(ang) * dist * 1.35 * fly * sc, y = (sin(ang) * dist * 0.95 - 20) * fly * sc + sink
        let c = pal[i % pal.count]
        p.fade(k < 0.6 ? 1 : 1 - (k - 0.6) / 0.4) { q in
            switch i % 3 {
            case 0: q.circ(x, y, Double(4 + (i % 4) * 2) / 2 + 1.5, c)
            case 1: q.ring(x, y, Double(10 + (i % 3) * 4) / 2, c, 1.8)
            default: q.at(x, y, rot: k * 200 * (i % 2 == 1 ? 1 : -1)) { $0.rr(-4, -2, 8 + Double(i % 2) * 2, 4, 1.5, c) }
            }
        }
    }
    let pop = eBack(seg(t, 150, 1100)), wave = seg(t, 350, 3300)
    if pop > 0 { p.keys(m, 0, -30 + (1 - pop) * 160, 120, face: "happy", waveArm: (wave > 0.001 && wave < 0.999) ? 1 : 0) }
    p.punch(m, "You made a friend.", 0, 90, 450, 34, MC_TEXT, maxW: m.W - 30)
    p.punch(m, "Say hi. Only they can read it.", 0, 138, 600, 20, MC_LUME, maxW: m.W - 30)
}
