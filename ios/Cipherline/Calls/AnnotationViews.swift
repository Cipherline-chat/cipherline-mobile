import SwiftUI
import LiveKit

// Twin of Android calls/annotation/AnnotationUi.kt (desktop AnnotationOverlay / AnnotationRequestButton / AnnotationToolbar /
// AnnotationRequestsDock / AnnotationRequestsMenu). iOS: WRITTEN BLIND — not compiled.

private let minStep = 0.0015
private let glowLayers: [(CGFloat, Double)] = [(2.8, 0.07), (1.95, 0.14), (1.4, 0.26)]

private func hexColor(_ s: String) -> Color {
    let v = UInt64(s.dropFirst(), radix: 16) ?? 0xFFFFFF
    return Color(red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255)
}

func annotationKey(_ tile: CallRoom.Tile, me: String) -> String {
    annotTrackKey(identity: tile.isLocal ? me : tile.id, source: tile.isShare ? AnnotationTransport.sourceShare : AnnotationTransport.sourceCamera)
}

/// Strokes over one video; drawing only on the fullscreen surface, when granted and armed (never on your own video).
struct AnnotationLayer: View {
    @ObservedObject var transport: AnnotationTransport
    let key: String
    let frame: CGSize
    let fit: Bool
    let mirror: Bool
    @State private var active: (id: String, x: Double, y: Double, at: Date)?

    var body: some View {
        let st = transport.state()
        let owner = String(key.split(separator: "|").first ?? "")
        let drawing = transport.surfaceTrack == key && st.enabled && owner != st.me && transport.session.isGranted(track: key, identity: st.me)
        let onlyBy: String? = key.hasSuffix("|\(AnnotationTransport.sourceShare)") && owner != st.me && transport.overlayCaptured(owner) ? st.me : nil
        GeometryReader { geo in
            TimelineView(.animation(paused: !(st.tracksWithStrokes.contains(key) || drawing))) { _ in
                Canvas { ctx, size in
                    guard let r = annotContentRect(boxW: size.width, boxH: size.height, videoW: frame.width, videoH: frame.height, cover: !fit) else { return }
                    let scale = CGFloat(min(2, max(0.75, r.width / 960)))
                    for s in transport.strokes(key, onlyBy: onlyBy) {
                        let p = s.points
                        guard p.count >= 2 else { continue }
                        var path = Path()
                        func pt(_ i: Int) -> CGPoint {
                            let x = mirror ? 1 - Double(p[i]) : Double(p[i])
                            return CGPoint(x: r.x + x * r.width, y: r.y + Double(p[i + 1]) * r.height)
                        }
                        path.move(to: pt(0))
                        if p.count == 2 { path.addLine(to: CGPoint(x: pt(0).x + 0.01, y: pt(0).y)) }
                        else { for i in stride(from: 2, to: p.count, by: 2) { path.addLine(to: pt(i)) } }
                        let w = CGFloat(s.width) * scale
                        let c = hexColor(s.color)
                        for (wm, am) in glowLayers { ctx.stroke(path, with: .color(c.opacity(s.alpha * am)), style: StrokeStyle(lineWidth: w * wm, lineCap: .round, lineJoin: .round)) }
                        ctx.stroke(path, with: .color(c.opacity(s.alpha)), style: StrokeStyle(lineWidth: w, lineCap: .round, lineJoin: .round))
                        ctx.stroke(path, with: .color(Color.white.opacity(s.alpha * 0.55)), style: StrokeStyle(lineWidth: max(1, w * 0.42), lineCap: .round, lineJoin: .round))
                    }
                }
            }
            .contentShape(Rectangle())
            .allowsHitTesting(drawing)
            .gesture(DragGesture(minimumDistance: 0).onChanged { v in
                guard drawing, let r = annotContentRect(boxW: geo.size.width, boxH: geo.size.height, videoW: frame.width, videoH: frame.height, cover: !fit) else { return }
                var x = (v.location.x - r.x) / r.width; let y = (v.location.y - r.y) / r.height
                if mirror { x = 1 - x }
                if let a = active {
                    let cx = min(max(x, 0), 1), cy = min(max(y, 0), 1)
                    let stale = Date().timeIntervalSince(a.at) >= 0.75
                    if !stale && (cx - a.x) * (cx - a.x) + (cy - a.y) * (cy - a.y) < minStep * minStep { return }
                    if transport.append(key, a.id, cx, cy) { active = (a.id, cx, cy, Date()) }
                    else if let id = transport.begin(key, cx, cy) { active = (id, cx, cy, Date()) } else { active = nil }
                } else if (0 ... 1).contains(x) && (0 ... 1).contains(y), let id = transport.begin(key, x, y) {
                    active = (id, x, y, Date())
                    if !transport.penDown { transport.penDown = true }
                }
            }.onEnded { _ in
                if let a = active { transport.end(key, a.id) }
                active = nil
                transport.penDown = false
            })
        }
    }
}

/// The Annotate control where the fullscreen viewer's square "fill" button was.
struct AnnotateButton: View {
    @ObservedObject var transport: AnnotationTransport
    let tile: CallRoom.Tile
    @State private var showAccess = false
    @State private var left: Int64 = 0

    var body: some View {
        let st = transport.state()
        let key = annotationKey(tile, me: st.me)
        Group {
            if tile.isLocal {
                let req = transport.visibleRequests().filter { $0.track == key }
                let grants = st.grants.first { $0.track == key }?.identities ?? []
                if !req.isEmpty || !grants.isEmpty {
                    pill("person.2", "\(req.isEmpty ? grants.count : req.count)", tint: req.isEmpty ? .white : ClDark.Colors.lume) { showAccess = true }
                        .sheet(isPresented: $showAccess) { ClPopupHost { AnnotationAccessSheet(transport: transport, key: key, isShare: tile.isShare) }.clIslandPresentation() }
                }
            } else if st.canRequest && tile.canRenderAnnotations {
                if transport.session.isGranted(track: key, identity: st.me) {
                    Button { transport.setEnabled(!st.enabled) } label: {
                        ZStack {
                            Circle().fill(st.enabled ? ClDark.Colors.lume : Color.white.opacity(0.16)).frame(width: 38, height: 38)
                            Image(systemName: st.enabled ? "xmark" : "pencil.line").foregroundColor(st.enabled ? ClDark.Colors.onLume : .white)
                        }.frame(width: 48, height: 48)
                    }
                    .accessibilityLabel(st.enabled ? "Stop drawing" : "Draw on this video")
                } else if st.outgoing.contains(key) {
                    pill("hourglass", "Asked to draw", tint: Color.white.opacity(0.7), enabled: false) {}
                } else if let i = st.cooldownTracks.firstIndex(of: key), st.cooldownLeftMs[i] > 0 {
                    let s = Int((st.cooldownLeftMs[i] + 999) / 1000)
                    pill("clock", "Ask again in \(s / 60):\(String(format: "%02d", s % 60))", tint: Color.white.opacity(0.55), enabled: false) {}
                } else {
                    pill("pencil.line", "Ask to draw", tint: .white) { transport.requestAccess(key) }
                }
            }
        }
    }

    private func pill(_ sf: String, _ label: String, tint: Color, enabled: Bool = true, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 6) { Image(systemName: sf).font(.system(size: 13, weight: .semibold)); Text(label).font(.system(size: 13.5, weight: .heavy)) }
                .foregroundColor(tint).padding(.horizontal, 12).padding(.vertical, 8)
                .background(Color.white.opacity(0.16), in: Capsule()).frame(minHeight: 48)
        }
        .disabled(!enabled)
    }
}

/// Always present over the fullscreen viewer: marks the drawing surface, auto-arms on approval, the colour toolbar, the dock.
struct AnnotationFullscreenLayer: View {
    @ObservedObject var transport: AnnotationTransport
    let tile: CallRoom.Tile?

    var body: some View {
        let st = transport.state()
        let key = tile.map { annotationKey($0, me: st.me) }
        let granted = key != nil && tile?.isLocal == false && transport.session.isGranted(track: key!, identity: st.me)
        VStack {
            AnnotationRequestsDock(transport: transport).padding(.top, 64)
            Spacer()
            if granted && st.enabled, let t = tile {
                if let s = transport.overlayState(t.id) {
                    Text(s == "choose" ? "Waiting for them to pick a screen" : "Not shown on their screen — others in the call still see it")
                        .font(.system(size: 12.5)).foregroundColor(Color.white.opacity(0.85)).padding(.horizontal, 12).padding(.vertical, 6).background(Color.black.opacity(0.55), in: Capsule())
                }
                AnnotationToolbar(transport: transport, color: st.color).padding(.bottom, 56)
                    .opacity(transport.penDown ? 0 : 1).allowsHitTesting(!transport.penDown)
                    .animation(.easeOut(duration: transport.penDown ? 0.09 : 0.18), value: transport.penDown)
            }
        }
        .onAppear { transport.surfaceTrack = key }
        .onChange(of: key) { k in transport.surfaceTrack = k; transport.setEnabled(false) }
        .onDisappear { transport.surfaceTrack = nil; transport.setEnabled(false) }
        .onChange(of: transport.version) { _ in
            if let k = key, granted, transport.consumeApproval(k) { transport.setEnabled(true) }
            if !granted && st.enabled { transport.setEnabled(false) }
        }
    }
}

struct AnnotationToolbar: View {
    @ObservedObject var transport: AnnotationTransport
    let color: String
    var body: some View {
        HStack(spacing: 0) {
            ForEach(annotPalette(), id: \.self) { c in
                Button { transport.setColor(c) } label: {
                    Circle().fill(hexColor(c)).frame(width: c.caseInsensitiveCompare(color) == .orderedSame ? 26 : 22)
                        .overlay(Circle().stroke(c.caseInsensitiveCompare(color) == .orderedSame ? Color.white : Color.black.opacity(0.35), lineWidth: c.caseInsensitiveCompare(color) == .orderedSame ? 2.5 : 1))
                        .frame(width: 44, height: 44)
                }.accessibilityLabel("Colour \(c)")
            }
            Rectangle().fill(Color.white.opacity(0.15)).frame(width: 1, height: 22).padding(.horizontal, 4)
            Button { transport.setEnabled(false) } label: {
                ZStack { Circle().fill(ClDark.Colors.lume).frame(width: 34, height: 34); Image(systemName: "xmark").foregroundColor(ClDark.Colors.onLume) }.frame(width: 44, height: 44)
            }.accessibilityLabel("Stop drawing")
        }
        .padding(.horizontal, 6).background(Color.black.opacity(0.6), in: Capsule())
    }
}

/// The owner's Allow / Decline, wherever they are in the call.
struct AnnotationRequestsDock: View {
    @ObservedObject var transport: AnnotationTransport
    var body: some View {
        let rows = transport.visibleRequests()
        VStack(spacing: 6) {
            if rows.count > 1 { Text("\(rows.count) people want to draw").font(.system(size: 13.5, weight: .heavy)).foregroundColor(ClDark.Colors.lume) }
            ForEach(rows, id: \.identity) { r in
                let name = transport.nameOf(r.identity)
                HStack(spacing: 10) {
                    Image(systemName: "pencil.line").foregroundColor(ClDark.Colors.lume)
                    Text("\(name) wants to draw on \(r.track.hasSuffix("|screen_share") ? "your screen" : "your video")").font(.system(size: 14)).lineLimit(2)
                    Spacer(minLength: 0)
                    Button("Allow") { transport.grant(r.track, r.identity) }.font(.system(size: 13.5, weight: .heavy)).foregroundColor(ClDark.Colors.lume).frame(minHeight: 48)
                    Button { transport.deny(r.track, r.identity) } label: { Image(systemName: "xmark").frame(width: 48, height: 48) }
                        .accessibilityLabel("Decline \(name) — they can't ask again for a minute")
                }
                .padding(.leading, 12).background(ClDark.Colors.deep.opacity(0.96), in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(ClDark.Colors.lume.opacity(0.4)))
            }
        }
        .padding(.horizontal, 12).frame(maxWidth: 460)
    }
}

struct AnnotationAccessSheet: View {
    @ObservedObject var transport: AnnotationTransport
    let key: String
    let isShare: Bool
    var body: some View {
        let req = transport.visibleRequests().filter { $0.track == key }
        let grants = transport.state().grants.first { $0.track == key }?.identities ?? []
        List {
            if !req.isEmpty { Section("Asking to draw") { ForEach(req, id: \.identity) { r in
                HStack { Text(transport.nameOf(r.identity)); Spacer(); Button("Allow") { transport.grant(key, r.identity) }; Button("Decline") { transport.deny(key, r.identity) } }
            } } }
            if !grants.isEmpty { Section("Can draw") { ForEach(grants, id: \.self) { id in
                HStack { Text(transport.nameOf(id)); Spacer(); Button("Stop", role: .destructive) { transport.revoke(key, id) } }
            } } }
        }
        .navigationTitle(isShare ? "Drawing on your screen" : "Drawing on your video")
    }
}
