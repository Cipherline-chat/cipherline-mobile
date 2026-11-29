import Combine
import SwiftUI

// Twin of Android ui/FriendsActivity.kt + ProfileActivityRow.kt + ActivityArt.kt + ActivitySettings.kt
// (social-activity lane): the Friends Activity tab (desktop FriendsActivityPanel), the profile's
// "Right now" rows (desktop ProfileActivityRow), the platform marks, and the Activity & Style
// pane's Activity group (listening status note, Spotify showcase, most played) + the Steam stats
// toggle. Every rule and word comes from the core (cl_sync::friend_activity).
// iOS: written blind — not compiled (the Mac build host is unreachable).

// MARK: - Marks (desktop PlatformLogo / platformLogoData, Simple Icons CC0 data)

struct PlatformLogo { let name: String; let color: UInt32?; let d: String; let under: String? }

let platformLogos: [String: PlatformLogo] = [
    "spotify": PlatformLogo(name: "Spotify", color: 0x1ED760, d: "M12 0C5.4 0 0 5.4 0 12s5.4 12 12 12 12-5.4 12-12S18.66 0 12 0zm5.521 17.34c-.24.359-.66.48-1.021.24-2.82-1.74-6.36-2.101-10.561-1.141-.418.122-.779-.179-.899-.539-.12-.421.18-.78.54-.9 4.56-1.021 8.52-.6 11.64 1.32.42.18.479.659.301 1.02zm1.44-3.3c-.301.42-.841.6-1.262.3-3.239-1.98-8.159-2.58-11.939-1.38-.479.12-1.02-.12-1.14-.6-.12-.48.12-1.021.6-1.141C9.6 9.9 15 10.561 18.72 12.84c.361.181.54.78.241 1.2zm.12-3.36C15.24 8.4 8.82 8.16 5.16 9.301c-.6.179-1.2-.181-1.38-.721-.18-.601.18-1.2.72-1.381 4.26-1.26 11.28-1.02 15.721 1.621.539.3.719 1.02.419 1.56-.299.421-1.02.599-1.559.3z", under: nil),
    "apple_music": PlatformLogo(name: "Apple Music", color: 0xFA243C, d: "M23.994 6.124a9.23 9.23 0 00-.24-2.19c-.317-1.31-1.062-2.31-2.18-3.043a5.022 5.022 0 00-1.877-.726 10.496 10.496 0 00-1.564-.15c-.04-.003-.083-.01-.124-.013H5.986c-.152.01-.303.017-.455.026-.747.043-1.49.123-2.193.4-1.336.53-2.3 1.452-2.865 2.78-.192.448-.292.925-.363 1.408-.056.392-.088.785-.1 1.18 0 .032-.007.062-.01.093v12.223c.01.14.017.283.027.424.05.815.154 1.624.497 2.373.65 1.42 1.738 2.353 3.234 2.801.42.127.856.187 1.293.228.555.053 1.11.06 1.667.06h11.03a12.5 12.5 0 001.57-.1c.822-.106 1.596-.35 2.295-.81a5.046 5.046 0 001.88-2.207c.186-.42.293-.87.37-1.324.113-.675.138-1.358.137-2.04-.002-3.8 0-7.595-.003-11.393zm-6.423 3.99v5.712c0 .417-.058.827-.244 1.206-.29.59-.76.962-1.388 1.14-.35.1-.706.157-1.07.173-.95.045-1.773-.6-1.943-1.536a1.88 1.88 0 011.038-2.022c.323-.16.67-.25 1.018-.324.378-.082.758-.153 1.134-.24.274-.063.457-.23.51-.516a.904.904 0 00.02-.193c0-1.815 0-3.63-.002-5.443a.725.725 0 00-.026-.185c-.04-.15-.15-.243-.304-.234-.16.01-.318.035-.475.066-.76.15-1.52.303-2.28.456l-2.325.47-1.374.278c-.016.003-.032.01-.048.013-.277.077-.377.203-.39.49-.002.042 0 .086 0 .13-.002 2.602 0 5.204-.003 7.805 0 .42-.047.836-.215 1.227-.278.64-.77 1.04-1.434 1.233-.35.1-.71.16-1.075.172-.96.036-1.755-.6-1.92-1.544-.14-.812.23-1.685 1.154-2.075.357-.15.73-.232 1.108-.31.287-.06.575-.116.86-.177.383-.083.583-.323.6-.714v-.15c0-2.96 0-5.922.002-8.882 0-.123.013-.25.042-.37.07-.285.273-.448.546-.518.255-.066.515-.112.774-.165.733-.15 1.466-.296 2.2-.444l2.27-.46c.67-.134 1.34-.27 2.01-.403.22-.043.442-.088.663-.106.31-.025.523.17.554.482.008.073.012.148.012.223.002 1.91.002 3.822 0 5.732z", under: "M4 3.5h16v17H4z"),
    "youtube_music": PlatformLogo(name: "YouTube Music", color: 0xFF0000, d: "M12 0C5.376 0 0 5.376 0 12s5.376 12 12 12 12-5.376 12-12S18.624 0 12 0zm0 19.104c-3.924 0-7.104-3.18-7.104-7.104S8.076 4.896 12 4.896s7.104 3.18 7.104 7.104-3.18 7.104-7.104 7.104zm0-13.332c-3.432 0-6.228 2.796-6.228 6.228S8.568 18.228 12 18.228s6.228-2.796 6.228-6.228S15.432 5.772 12 5.772zM9.684 15.54V8.46L15.816 12l-6.132 3.54z", under: "M0.5 12a11.5 11.5 0 1 0 23 0a11.5 11.5 0 1 0 -23 0"),
    "tidal": PlatformLogo(name: "TIDAL", color: nil, d: "M12.012 3.992L8.008 7.996 4.004 3.992 0 7.996 4.004 12l4.004-4.004L12.012 12l-4.004 4.004 4.004 4.004 4.004-4.004L12.012 12l4.004-4.004-4.004-4.004zM16.042 7.996l3.979-3.979L24 7.996l-3.979 3.979z", under: nil),
    "deezer": PlatformLogo(name: "Deezer", color: 0xA238FF, d: "M.693 10.024c.381 0 .693-1.256.693-2.807 0-1.55-.312-2.807-.693-2.807C.312 4.41 0 5.666 0 7.217s.312 2.808.693 2.808ZM21.038 1.56c-.364 0-.684.805-.91 2.096C19.765 1.446 19.184 0 18.526 0c-.78 0-1.464 2.036-1.784 5-.312-2.158-.788-3.536-1.325-3.536-.745 0-1.386 2.704-1.62 6.472-.442-1.932-1.083-3.145-1.793-3.145s-1.35 1.213-1.793 3.145c-.242-3.76-.874-6.463-1.628-6.463-.537 0-1.013 1.378-1.325 3.535C6.938 2.036 6.262 0 5.474 0c-.658 0-1.247 1.447-1.602 3.665-.217-1.291-.546-2.105-.91-2.105-.675 0-1.221 2.807-1.221 6.272 0 3.466.546 6.273 1.221 6.273.277 0 .537-.476.736-1.273.32 2.928.996 4.938 1.776 4.938.606 0 1.143-1.204 1.507-3.11.251 3.622.875 6.195 1.602 6.195.46 0 .875-1.023 1.187-2.677C10.142 21.6 11 24 12.004 24c1.005 0 1.863-2.4 2.235-5.822.312 1.654.727 2.677 1.186 2.677.728 0 1.352-2.573 1.603-6.195.364 1.906.9 3.11 1.507 3.11.78 0 1.455-2.01 1.775-4.938.208.797.46 1.273.737 1.273.675 0 1.22-2.807 1.22-6.273-.008-3.457-.553-6.272-1.23-6.272ZM23.307 10.024c.381 0 .693-1.256.693-2.807 0-1.55-.312-2.807-.693-2.807-.381 0-.693 1.256-.693 2.807s.312 2.808.693 2.808Z", under: nil),
    "soundcloud": PlatformLogo(name: "SoundCloud", color: 0xFF5500, d: "M23.999 14.165c-.052 1.796-1.612 3.169-3.4 3.169h-8.18a.68.68 0 0 1-.675-.683V7.862a.747.747 0 0 1 .452-.724s.75-.513 2.333-.513a5.364 5.364 0 0 1 2.763.755 5.433 5.433 0 0 1 2.57 3.54c.282-.08.574-.121.868-.12.884 0 1.73.358 2.347.992s.948 1.49.922 2.373ZM10.721 8.421c.247 2.98.427 5.697 0 8.672a.264.264 0 0 1-.53 0c-.395-2.946-.22-5.718 0-8.672a.264.264 0 0 1 .53 0ZM9.072 9.448c.285 2.659.37 4.986-.006 7.655a.277.277 0 0 1-.55 0c-.331-2.63-.256-5.02 0-7.655a.277.277 0 0 1 .556 0Zm-1.663-.257c.27 2.726.39 5.171 0 7.904a.266.266 0 0 1-.532 0c-.38-2.69-.257-5.21 0-7.904a.266.266 0 0 1 .532 0Zm-1.647.77a26.108 26.108 0 0 1-.008 7.147.272.272 0 0 1-.542 0 27.955 27.955 0 0 1 0-7.147.275.275 0 0 1 .55 0Zm-1.67 1.769c.421 1.865.228 3.5-.029 5.388a.257.257 0 0 1-.514 0c-.21-1.858-.398-3.549 0-5.389a.272.272 0 0 1 .543 0Zm-1.655-.273c.388 1.897.26 3.508-.01 5.412-.026.28-.514.283-.54 0-.244-1.878-.347-3.54-.01-5.412a.283.283 0 0 1 .56 0Zm-1.668.911c.4 1.268.257 2.292-.026 3.572a.257.257 0 0 1-.514 0c-.241-1.262-.354-2.312-.023-3.572a.283.283 0 0 1 .563 0Z", under: nil),
    "youtube": PlatformLogo(name: "YouTube", color: 0xFF0000, d: "M23.498 6.186a3.016 3.016 0 0 0-2.122-2.136C19.505 3.545 12 3.545 12 3.545s-7.505 0-9.377.505A3.017 3.017 0 0 0 .502 6.186C0 8.07 0 12 0 12s0 3.93.502 5.814a3.016 3.016 0 0 0 2.122 2.136c1.871.505 9.376.505 9.376.505s7.505 0 9.377-.505a3.015 3.015 0 0 0 2.122-2.136C24 15.93 24 12 24 12s0-3.93-.502-5.814zM9.545 15.568V8.432L15.818 12l-6.273 3.568z", under: "M8.8 7.4h7.6v9.2H8.8z"),
    "netflix": PlatformLogo(name: "Netflix", color: 0xE50914, d: "m5.398 0 8.348 23.602c2.346.059 4.856.398 4.856.398L10.113 0H5.398zm8.489 0v9.172l4.715 13.33V0h-4.715zM5.398 1.5V24c1.873-.225 2.81-.312 4.715-.398V14.83L5.398 1.5z", under: nil),
    "twitch": PlatformLogo(name: "Twitch", color: 0x9146FF, d: "M11.571 4.714h1.715v5.143H11.57zm4.715 0H18v5.143h-1.714zM6 0L1.714 4.286v15.428h5.143V24l4.286-4.286h3.428L22.286 12V0zm14.571 11.143l-3.428 3.428h-3.429l-3 3v-3H6.857V1.714h13.714Z", under: nil),
    "crunchyroll": PlatformLogo(name: "Crunchyroll", color: 0xFF5E00, d: "M2.909 13.436C2.914 7.61 7.642 2.893 13.468 2.898c5.576.005 10.137 4.339 10.51 9.819q.021-.351.022-.706C24.007 5.385 18.64.006 12.012 0S.007 5.36 0 11.988 5.36 23.994 11.988 24q.412 0 .815-.027c-5.526-.338-9.9-4.928-9.894-10.538Zm16.284.155a4.1 4.1 0 0 1-4.095-4.103 4.1 4.1 0 0 1 2.712-3.855 8.95 8.95 0 0 0-4.187-1.037 9.007 9.007 0 1 0 8.997 9.016q-.001-.847-.15-1.651a4.1 4.1 0 0 1-3.278 1.63Z", under: nil),
    "jellyfin": PlatformLogo(name: "Jellyfin", color: 0x00A4DC, d: "M12 .002C8.826.002-1.398 18.537.16 21.666c1.56 3.129 22.14 3.094 23.682 0C25.384 18.573 15.177 0 12 0zm7.76 18.949c-1.008 2.028-14.493 2.05-15.514 0C3.224 16.9 9.92 4.755 12.003 4.755c2.081 0 8.77 12.166 7.759 14.196zM12 9.198c-1.054 0-4.446 6.15-3.93 7.189.518 1.04 7.348 1.027 7.86 0 .511-1.027-2.874-7.19-3.93-7.19z", under: nil),
    "plex": PlatformLogo(name: "Plex", color: 0xEBAF00, d: "M4.5 1.5h6.2L18.5 12l-7.8 10.5H4.5L12.3 12z", under: nil),
]

private func hexColor(_ v: UInt32) -> Color { Color(red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255) }

/// A 24x24-viewBox path drawn at `size`.
private struct Shape24: Shape {
    let d: String
    var evenOdd = false
    func path(in rect: CGRect) -> Path { svgPath(d).applying(CGAffineTransform(scaleX: rect.width / 24, y: rect.height / 24)) }
}

struct PlatformLogoMark: View {
    let logo: PlatformLogo
    let size: CGFloat
    @Environment(\.clIsland) private var island
    var body: some View {
        ZStack {
            if let u = logo.under { Shape24(d: u).fill(Color.white) }
            // A one-colour logo (no brand colour) takes the text colour of where it sits: Dark's inside a profile card.
            Shape24(d: logo.d).fill(logo.color.map(hexColor) ?? ClTheme.here(island: island).tokens.colorsText)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct MusicNoteGlyph: View {
    let size: CGFloat; let color: Color
    var body: some View {
        Canvas { ctx, sz in
            let k = sz.width / 24
            ctx.scaleBy(x: k, y: k)
            ctx.fill(svgPath("M9 5.6 20 3v3.4L9 9z"), with: .color(color))
            ctx.fill(Path(roundedRect: CGRect(x: 8, y: 6, width: 2, height: 11.4), cornerRadius: 1), with: .color(color))
            ctx.fill(Path(roundedRect: CGRect(x: 19, y: 3.4, width: 2, height: 11.2), cornerRadius: 1), with: .color(color))
            for (cx, cy) in [(6.4, 17.6), (17.4, 14.8)] as [(CGFloat, CGFloat)] {
                var e = Path(ellipseIn: CGRect(x: -3.4, y: -2.7, width: 6.8, height: 5.4))
                e = e.applying(CGAffineTransform(rotationAngle: -18 * .pi / 180).concatenating(CGAffineTransform(translationX: cx, y: cy)))
                ctx.fill(e, with: .color(color))
            }
        }
        .frame(width: size, height: size).accessibilityHidden(true)
    }
}

struct WatchingGlyph: View {
    let size: CGFloat; let color: Color
    var body: some View {
        Canvas { ctx, sz in
            let k = sz.width / 24
            ctx.scaleBy(x: k, y: k)
            for (x, deg, cx) in [(9.6, -40.0, 10.5), (12.6, 40.0, 13.5)] as [(CGFloat, Double, CGFloat)] {
                var r = Path(roundedRect: CGRect(x: x - cx, y: 1.45 - 3.75, width: 1.8, height: 4.6), cornerRadius: 0.9)
                r = r.applying(CGAffineTransform(rotationAngle: deg * .pi / 180).concatenating(CGAffineTransform(translationX: cx, y: 3.75)))
                ctx.fill(r, with: .color(color))
            }
            ctx.fill(svgPath("M4.5 6h15A2.5 2.5 0 0 1 22 8.5v9a2.5 2.5 0 0 1-2.5 2.5h-15A2.5 2.5 0 0 1 2 17.5v-9A2.5 2.5 0 0 1 4.5 6zm5.5 4.2v5.6a.6.6 0 0 0 .9.5l4.6-2.8a.6.6 0 0 0 0-1l-4.6-2.8a.6.6 0 0 0-.9.5z"), with: .color(color), style: FillStyle(eoFill: true))
        }
        .frame(width: size, height: size).accessibilityHidden(true)
    }
}

struct ControllerGlyph: View {
    let size: CGFloat; let color: Color
    var body: some View {
        Canvas { ctx, sz in
            let k = sz.width / 32
            ctx.translateBy(x: 0, y: (sz.height - 24 * k) / 2)
            ctx.scaleBy(x: k, y: k)
            ctx.fill(svgPath("M8.5 3.2 C3.8 3.2 1.5 7.2 1.1 13 C0.9 17.5 3 20.8 6 20.8 C8.3 20.8 9.5 18.8 10.4 17 L21.6 17 C22.5 18.8 23.7 20.8 26 20.8 C29 20.8 31.1 17.5 30.9 13 C30.5 7.2 28.2 3.2 23.5 3.2 Z"), with: .color(color))
            let hole = Color(red: 0.04, green: 0.06, blue: 0.09).opacity(0.55)
            ctx.fill(Path(roundedRect: CGRect(x: 6.2, y: 10.5, width: 6, height: 2), cornerRadius: 0.5), with: .color(hole))
            ctx.fill(Path(roundedRect: CGRect(x: 8.2, y: 8.5, width: 2, height: 6), cornerRadius: 0.5), with: .color(hole))
            for (x, y) in [(24, 8.5), (27, 11.5), (21, 11.5), (24, 14.5)] as [(CGFloat, CGFloat)] { ctx.fill(Path(ellipseIn: CGRect(x: x - 1.25, y: y - 1.25, width: 2.5, height: 2.5)), with: .color(hole)) }
        }
        .frame(width: size, height: size).accessibilityHidden(true)
    }
}

struct BlockGlyph: View {
    let size: CGFloat; let color: Color
    var body: some View {
        ZStack {
            Shape24(d: "M12 2.5 20.5 7 12 11.5 3.5 7z").fill(color.opacity(0.95))
            Shape24(d: "M3.5 8.2 11.2 12.3v9L3.5 17z").fill(color.opacity(0.6))
            Shape24(d: "M20.5 8.2 12.8 12.3v9l7.7-4.3z").fill(color.opacity(0.35))
        }.frame(width: size, height: size).accessibilityHidden(true)
    }
}

/// The platform's logo when there is one, else the note / the TV / the controller.
struct ActivitySourceIcon: View {
    let kind: String; let source: String?; let size: CGFloat
    var tint: Color? = nil
    @Environment(\.clIsland) private var island
    var body: some View {
        let tint = self.tint ?? ClTheme.readableIcon(ClTheme.here(island: island).tokens.colorsOk, island: island)
        if let s = source, let logo = platformLogos[s] { PlatformLogoMark(logo: logo, size: size) }
        else if kind == "watching" { WatchingGlyph(size: size, color: tint) }
        else if kind == "game" || kind == "playing" { ControllerGlyph(size: size, color: tint) }
        else { MusicNoteGlyph(size: size, color: tint) }
    }
}

/// Equaliser bars (still under Reduce Motion).
struct EqBars: View {
    let color: Color
    @ClReduceMotion private var still
    var body: some View {
        TimelineView(.animation(paused: still)) { tl in
            let t = still ? 0.35 : tl.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.9) / 0.9
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(0..<3, id: \.self) { i in
                    let phase = (t + Double(i) * 0.33).truncatingRemainder(dividingBy: 1)
                    let h = still ? 9 * (0.5 + 0.2 * Double(i)) : 9 * (0.35 + 0.65 * abs(sin(phase * .pi)))
                    Capsule().fill(color).frame(width: 2, height: h)
                }
            }.frame(width: 10, height: 9, alignment: .bottom)
        }
        .accessibilityHidden(true)
    }
}

// MARK: - Friends Activity tab (desktop FriendsActivityPanel)

@MainActor
final class FriendActivityModel: ObservableObject {
    @Published private(set) var view: FriendActivityFfi?
    private var bag = Set<AnyCancellable>()
    private var timer: AnyCancellable?
    init() {
        reload()
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in
            switch e {
            case .friendsChanged, .voiceStateChanged, .serversChanged: self?.reload()
            case let .live(name, _) where name == "friend_activity:changed": self?.reload()
            default: break
            }
        }.store(in: &bag)
        timer = Timer.publish(every: 30, on: .main, in: .common).autoconnect().sink { [weak self] _ in self?.reload() }
    }
    func reload() {
        let offset = Int32(TimeZone.current.secondsFromGMT() / 60)
        view = Core.shared.engine.friendActivity(tzOffsetMin: offset)
    }
}

private let recentCollapsed = 10

struct FriendsActivityList: View {
    let friendsLoaded: Bool
    let onAdd: () -> Void
    @StateObject private var model = FriendActivityModel()
    @State private var expanded = false

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 8) {
                if let v = model.view, v.loaded || friendsLoaded {
                    if v.friendCount == 0 {
                        ClEmptyState(title: "No friends to follow yet", body_: "Add a few friends and you’ll see their games, music and calls here.") {
                            ClButton("Add a Friend", size: .sm, icon: .addFriend, action: onAdd)
                        }
                    } else if v.activeCount == 0 && v.recent.isEmpty && v.today.isEmpty {
                        VStack(spacing: 8) {
                            ClEmptyState(title: "All quiet in the deep", body_: "When friends start a game, put on some music or hop into a call, it’ll surface here.") { EmptyView() }
                            ClText("Seen only on this device. Nothing here is stored on a server.", Cl.Roles.caption, tone: .tertiary, align: .center).padding(.horizontal, 24)
                        }.frame(maxWidth: .infinity)
                    } else {
                        content(v)
                    }
                } else {
                    head("Active now", count: nil, hint: nil)
                    ForEach(0..<3, id: \.self) { _ in ClTracked { skeleton }}
                }
            }
            .padding(.horizontal, 12)
            .padding(.bottom, 120)
        }
    }

    @ViewBuilder private func content(_ v: FriendActivityFfi) -> some View {
        head("Active now", count: v.activeCount > 0 ? Int(v.activeCount) : nil, hint: nil)
        if v.activeCount == 0 { ClText("Nobody’s in a game, a call or a song right now.", Cl.Roles.bodySm, tone: .tertiary).padding(.horizontal, 4) }
        ForEach(v.calls, id: \.id) { CallCardView(c: $0) }
        ForEach(v.solo, id: \.userId) { SoloCardView(c: $0) }
        head("Recent", count: nil, hint: "last 24h · this device")
        ForEach(v.today, id: \.userId) { a in
            RowShell(userId: a.userId, username: a.username, kind: "anniversary", spoken: "\(a.label) of friendship with \(a.username) today. Open profile", trailing: nil) {
                (Text(a.label).bold().foregroundColor(Cl.Colors.glow) + Text(" of friendship with ") + Text(a.username).bold().foregroundColor(Cl.Colors.text))
                    .font(.system(size: 13)).foregroundColor(Cl.Colors.muted).lineLimit(2)
                ClText("Today", Cl.Roles.caption, tone: .tertiary)
            }
        }
        if v.recent.isEmpty { ClText("What friends get up to while you’re here will show up here.", Cl.Roles.bodySm, tone: .tertiary).padding(.horizontal, 4) }
        ForEach(expanded ? v.recent : Array(v.recent.prefix(recentCollapsed)), id: \.id) { RecentRowView(e: $0) }
        if v.recent.count > recentCollapsed {
            ClButton(expanded ? "Show less" : "Show \(v.recent.count - recentCollapsed) more", variant: .ghost, size: .sm) { expanded.toggle() }.frame(maxWidth: .infinity)
        }
        ClText("Seen only on this device while Cipherline was open. Nothing here is stored on a server.", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 4).padding(.vertical, 6)
    }

    private func head(_ title: String, count: Int?, hint: String?) -> some View {
        HStack(spacing: 6) {
            ClText(title, Cl.Roles.sectionHeader, tone: .tertiary, uppercase: true)
            if let count { ClText("\(count)", Cl.Roles.badge, tone: .accent).padding(.horizontal, 6).padding(.vertical, 1).background(Cl.Colors.lume.opacity(0.15), in: RoundedRectangle(cornerRadius: 8)).accessibilityLabel("\(count) friends") }
            if let hint { ClText("· \(hint)", Cl.Roles.rowMeta, tone: .tertiary, lines: 1) }
        }
        .padding(.top, 14).padding(.horizontal, 4)
        .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }

    private var skeleton: some View {
        HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.surface).frame(width: 44, height: 44)
            VStack(alignment: .leading, spacing: 6) {
                RoundedRectangle(cornerRadius: 5).fill(Cl.Colors.surface).frame(width: 140, height: 10)
                RoundedRectangle(cornerRadius: 4).fill(Cl.Colors.surface).frame(width: 90, height: 8)
            }
        }.padding(4).accessibilityHidden(true)
    }
}

private struct SoloCardView: View {
    let c: SoloCardFfi
    var body: some View {
        Button { ProfileNav.shared.open(c.userId) } label: {
            HStack(spacing: 12) {
                ZStack(alignment: .bottomTrailing) {
                    RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.surface).frame(width: 44, height: 44)
                        .overlay {
                            if c.kind == "game" {
                                if Core.shared.engine.gameRow(name: c.title).glyph == "block" { BlockGlyph(size: 24, color: Cl.Colors.lume) } else { ControllerGlyph(size: 26, color: Cl.Colors.lume) }
                            } else { ActivitySourceIcon(kind: c.kind, source: c.media?.source, size: 22) }
                        }
                    ClAvatar(id: c.userId, name: c.username, size: 22).padding(2).background(Cl.Colors.deep, in: Circle()).offset(x: 4, y: 4)
                }.frame(width: 50, height: 50, alignment: .topLeading)
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        ClText(c.username, Cl.Roles.rowTitle, lines: 1)
                        if c.kind != "game" { EqBars(color: Cl.Colors.ok) }
                        ClText(c.kindLabel, Cl.Roles.rowMeta, tone: .tertiary, lines: 1)
                    }
                    ClText(c.title, Cl.Roles.previewBody, lines: 1)
                    if let d = c.detail { ClText(d, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
                    if let a = c.also {
                        HStack(spacing: 5) { ActivitySourceIcon(kind: c.media?.kind ?? "listening", source: c.media?.source, size: 11); ClText(a, Cl.Roles.rowSub, tone: .secondary, lines: 1) }.padding(.top, 2)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(12).frame(minHeight: 64)
            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16))
            .overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore).accessibilityLabel(c.spoken)
    }
}

private struct CallCardView: View {
    let c: FriendCallFfi
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.ok.opacity(0.12)).frame(width: 44, height: 44)
                    .overlay { ClIconView(icon: .volume, size: 20, color: Cl.Colors.ok) }
                    .overlay(alignment: .topTrailing) { Circle().fill(Cl.Colors.ok).frame(width: 8, height: 8).offset(x: -5, y: 5) }
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) { ClText(c.channelName, Cl.Roles.rowTitle, lines: 1); ClText("In a call", Cl.Roles.rowMeta, tone: .tertiary, lines: 1) }
                    ClText(c.serverName, Cl.Roles.rowSub, tone: .tertiary, lines: 1)
                }
            }
            .accessibilityElement(children: .combine)
            HStack(spacing: 8) {
                HStack(spacing: 0) {
                    ForEach(Array(c.friendIds.prefix(4)), id: \.self) { id in
                        let name = Core.shared.engine.userName(userId: id) ?? "Friend"
                        Button { ProfileNav.shared.open(id) } label: { ClAvatar(id: id, name: name, size: 28).frame(width: 40, height: 40) }
                            .buttonStyle(.plain).accessibilityLabel("\(name), in \(c.channelName). Open profile")
                    }
                }
                (Text(c.who).foregroundColor(Cl.Colors.text) + Text(c.others).foregroundColor(Cl.Colors.faint)).font(.system(size: 12, weight: .semibold)).lineLimit(2)
                Spacer(minLength: 0)
                if c.mine {
                    ClText("You’re here", Cl.Roles.rowMeta, tone: .ok).padding(.horizontal, 10).padding(.vertical, 6).background(Cl.Colors.ok.opacity(0.14), in: RoundedRectangle(cornerRadius: 10))
                } else {
                    ClButton("Join", size: .sm, accessibilityLabel: "Join \(c.channelName) in \(c.serverName)") {
                        if c.kind == "huddle" { CallManager.shared.joinHuddle(serverId: c.serverId, huddleId: c.channelId, callId: c.id, title: c.channelName) }
                        else { CallManager.shared.joinVoice(serverId: c.serverId, channelId: c.channelId, name: c.channelName) }
                    }
                }
            }
        }
        .padding(12)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.ok.opacity(0.25), lineWidth: 1))
        .onTapGesture { if c.mine { CallManager.shared.minimized = false } }
    }
}

private struct KindBadge: View {
    let kind: String
    var tint: Color {
        switch kind {
        case "online", "listening", "watching": return Cl.Colors.ok
        case "playing", "new_friend": return Cl.Colors.lume
        case "high_five", "anniversary": return Cl.Colors.glow
        default: return Cl.Colors.muted
        }
    }
    var body: some View {
        ZStack {
            Circle().fill(Cl.Colors.abyss).frame(width: 18, height: 18)
            Circle().fill(tint.opacity(0.22)).frame(width: 14, height: 14)
            switch kind {
            case "playing": ControllerGlyph(size: 11, color: tint)
            case "listening": MusicNoteGlyph(size: 10, color: tint)
            case "watching": WatchingGlyph(size: 10, color: tint)
            case "new_friend": ClIconView(icon: .addFriend, size: 10, color: tint)
            default: Shape24(d: kindPath).stroke(tint, style: StrokeStyle(lineWidth: 2.8 * 10 / 24, lineCap: .round, lineJoin: .round)).frame(width: 10, height: 10)
            }
        }.accessibilityHidden(true)
    }
    private var kindPath: String {
        switch kind {
        case "online": return "M12 2v10M18.4 6.6a9 9 0 1 1-12.77.04"
        case "status", "renamed": return "M13 21h8M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"
        case "avatar": return "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM7 9a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M21 15l-3.086-3.086a2 2 0 0 0-2.828 0L6 21"
        case "high_five": return "M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"
        default: return "M20 21v-8a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8M4 16s.5-1 2-1 2.5 2 4 2 2.5-2 4-2 2.5 2 4 2 2-1 2-1M2 21h20M7 8v3M12 8v3M17 8v3"
        }
    }
}

private struct RowShell<Body: View>: View {
    let userId: String; let username: String; let kind: String; let spoken: String
    let trailing: String?
    @ViewBuilder let content: () -> Body
    var body: some View {
        Button { ProfileNav.shared.open(userId) } label: {
            HStack(spacing: 12) {
                ZStack(alignment: .bottomTrailing) { ClAvatar(id: userId, name: username, size: 34); KindBadge(kind: kind).offset(x: 3, y: 3) }
                VStack(alignment: .leading, spacing: 1) { content() }
                Spacer(minLength: 0)
                if let trailing { ClText(trailing, Cl.Roles.timestamp, tone: .tertiary) }
            }
            .padding(.horizontal, 6).padding(.vertical, 6).frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore).accessibilityLabel(spoken)
    }
}

private struct RecentRowView: View {
    let e: ActivityEntryFfi
    var body: some View {
        RowShell(userId: e.userId, username: e.username, kind: e.kind, spoken: e.spoken, trailing: e.ago) {
            sentence.font(.system(size: 13)).foregroundColor(Cl.Colors.muted).lineLimit(2)
            let sub = [e.emoji.flatMap { $0.hasPrefix("cl:") ? nil : $0 }, e.sub].compactMap { $0 }.joined(separator: " ")
            if !sub.isEmpty { ClText(sub, Cl.Roles.rowSub, tone: .tertiary, lines: 1) }
        }
    }
    private var sentence: Text {
        if e.kind == "new_friend" { return Text("You and ") + Text(e.username).bold().foregroundColor(Cl.Colors.text) + Text(" are now friends") }
        var t = Text(e.username).bold().foregroundColor(Cl.Colors.text) + Text(" \(e.verb)")
        if let w = e.what { t = t + Text(" ") + Text(w).bold().foregroundColor(Cl.Colors.lume) }
        return t
    }
}

// MARK: - Profile "Right now" (desktop ProfileActivityRow, full variant)

@MainActor
final class ListeningArtCache: ObservableObject {
    static let shared = ListeningArtCache()
    @Published private(set) var images: [String: UIImage] = [:]
    private var asked = Set<String>()
    func load(userId: String, ref: String) {
        guard !asked.contains(ref) else { return }
        asked.insert(ref)
        Task {
            if let b = try? await Core.shared.engine.listeningArt(userId: userId, artRef: ref), let img = ImageGuard.image(b) {
                images[ref] = img
                if images.count > 60, let first = images.keys.first { images.removeValue(forKey: first) }
            }
        }
    }
}

private struct RightNowRow: Identifiable {
    let id = UUID()
    let kind, label, title: String
    let detail, source, glyph, url, linkLabel: String?
    let artRefs: [String]
    let listen: (String, String)?
    let startedAt: Int64?
    let durationMs: Int64?
}

/// "Right now": Playing (presence game, else verified Steam), then Listening to / Watching.
struct RightNowRows<Wrap: View>: View {
    let userId: String
    let offline: Bool
    let steamNow: SteamGameFfi?
    @ViewBuilder let wrap: (AnyView) -> Wrap
    @ObservedObject private var store = FriendActivityStore.shared

    var body: some View {
        let rows = makeRows()
        if !offline && !rows.isEmpty {
            wrap(AnyView(VStack(spacing: 8) { ForEach(rows) { RightNowRowView(r: $0) } }))
        }
    }

    private func makeRows() -> [RightNowRow] {
        var out: [RightNowRow] = []
        if let game = Core.shared.engine.liveGame(userId: userId) {
            let g = Core.shared.engine.gameRow(name: game)
            out.append(RightNowRow(kind: "playing", label: "Playing", title: game, detail: g.detail, source: "game", glyph: g.glyph, url: g.url, linkLabel: g.linkLabel, artRefs: g.artRefs, listen: nil, startedAt: nil, durationMs: nil))
        } else if let s = steamNow {
            out.append(RightNowRow(kind: "playing", label: "Playing", title: s.name, detail: "on Steam", source: "steam", glyph: nil, url: s.storeUrl, linkLabel: "Open \(s.name) on Steam", artRefs: s.artRefs, listen: nil, startedAt: nil, durationMs: nil))
        }
        if let h = store.get(userId)?.ffi {
            out.append(RightNowRow(kind: h.kind, label: h.label, title: h.track, detail: h.profileDetail, source: h.source, glyph: nil, url: h.linkUrl, linkLabel: h.linkLabel, artRefs: [], listen: h.artRef.map { (h.userId, $0) }, startedAt: h.startedAtMs, durationMs: h.durationMs))
        }
        return out
    }
}

private struct RightNowRowView: View {
    let r: RightNowRow
    @ObservedObject private var art = ListeningArtCache.shared
    /// Item 2 (owner: "the right now thing on people's profile is white and has white text"): this row sits inside the profile
    /// card, a dark island, where `ClText` paints Dark's text, but its card / well / icons read the theme (the surface is white
    /// in Light). Everything here now paints from the palette of where it sits.
    @Environment(\.clIsland) private var island
    var body: some View {
        let t = ClTheme.here(island: island).tokens
        let text = "\(r.label) \(r.title)" + (r.detail.map { " · \($0)" } ?? "")
        let spoken = r.url != nil ? (r.linkLabel.map { "\($0). \(text)" } ?? "\(text). Opens in your browser.") : text
        Button { if let u = r.url { openExternalLink(u) } } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10).fill(t.colorsDeep)
                    if r.kind == "playing" && !r.artRefs.isEmpty { IntegrationArtView(refs: r.artRefs, size: 56, radius: 10, fallback: "gamecontroller") }
                    else if r.kind == "playing" { if r.glyph == "block" { BlockGlyph(size: 28, color: ClTheme.readableIcon(t.colorsLume, island: island)) } else { ControllerGlyph(size: 30, color: ClTheme.readableIcon(t.colorsLume, island: island)) } }
                    else if let l = r.listen, let img = art.images[l.1] { Image(uiImage: img).resizable().scaledToFill() }
                    else { ActivitySourceIcon(kind: r.kind, source: r.source, size: 26) }
                }
                .frame(width: 56, height: 56).clipShape(RoundedRectangle(cornerRadius: 10))
                .onAppear { if let l = r.listen { art.load(userId: l.0, ref: l.1) } }
                VStack(alignment: .leading, spacing: 1) {
                    ClText(r.label, Cl.Roles.caption, tone: .tertiary, lines: 1)
                    ClText(r.title, Cl.Roles.bodyStrong, lines: 1)
                    if let d = r.detail { ClText(d, Cl.Roles.caption, tone: .secondary, lines: 1) }
                    if let s = r.startedAt, let d = r.durationMs, d > 0 { ProgressLine(startedAt: s, durationMs: d) }
                }
                Spacer(minLength: 0)
                if r.url != nil { ClIconView(icon: .external, size: 15, color: t.colorsFaint) }
            }
            .padding(10).frame(minHeight: 72)
            .background(t.colorsSurface, in: RoundedRectangle(cornerRadius: 14))
        }
        .buttonStyle(.plain).disabled(r.url == nil)
        .accessibilityElement(children: .ignore).accessibilityLabel(spoken)
    }
}

private func fmtMs(_ ms: Int64) -> String { let s = max(0, ms / 1000); return "\(s / 60):" + String(format: "%02d", s % 60) }

private struct ProgressLine: View {
    let startedAt: Int64; let durationMs: Int64
    @Environment(\.clIsland) private var island
    var body: some View {
        let t = ClTheme.here(island: island).tokens
        TimelineView(.periodic(from: .now, by: 1)) { tl in
            let now = Int64(tl.date.timeIntervalSince1970 * 1000)
            let at = min(durationMs, max(0, now - startedAt))
            VStack(spacing: 2) {
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(t.colorsBorder)
                        Capsule().fill(t.colorsOk).frame(width: g.size.width * CGFloat(at) / CGFloat(durationMs))
                    }
                }.frame(height: 4)
                HStack { ClText(fmtMs(at), Cl.Roles.monoSm, tone: .tertiary); Spacer(); ClText(fmtMs(durationMs), Cl.Roles.monoSm, tone: .tertiary) }.accessibilityHidden(true)
            }
            .padding(.top, 4)
            .accessibilityElement(children: .ignore).accessibilityLabel("\(fmtMs(at)) of \(fmtMs(durationMs))")
        }
    }
}

// MARK: - Settings → Activity & Style → Activity

struct ActivityGroup: View {
    @State private var mine: MyIntegrationsFfi?
    @State private var failed = false
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            // ios-profile item 8 (owner 2026-11-20): the "Listening status" card is gone — it was an info-only row (a phone cannot read
            // other apps' players; sharing is set per device on desktop). Friends' listening status is still SHOWN unchanged.
            if let m = mine, m.spotifyShowcase { SpotifyShowcaseCard(m: m) { mine = $0 } }
            if failed { ClText("Could not load your connections. Close Settings and open it again to retry.", Cl.Roles.caption, tone: .careful) }
            MostPlayedCard()
        }
        .task {
            do { mine = try await Core.shared.engine.myIntegrations() } catch { failed = true }
        }
    }
}

private struct SpotifyShowcaseCard: View {
    let m: MyIntegrationsFfi
    let onSaved: (MyIntegrationsFfi) -> Void
    @State private var drafts: [String] = ["", "", ""]
    @State private var busy = false
    @State private var error: String?
    @State private var done: String?
    var body: some View {
        let filled = drafts.map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let bad = drafts.map { !$0.trimmingCharacters(in: .whitespaces).isEmpty && !Core.shared.engine.isSpotifyLink(raw: $0) }
        let invalid = bad.contains(true)
        let dirty = filled != m.spotifyLinks
        SdCard(title: "Spotify showcase", info: "Up to three public playlists or albums (Spotify: Share → Copy link). People open them from your profile; no Spotify account is connected.") {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(0..<3, id: \.self) { i in
                    HStack(spacing: 8) {
                        Group {
                            if drafts[i].trimmingCharacters(in: .whitespaces).isEmpty { MusicNoteGlyph(size: 15, color: Cl.Colors.faint) }
                            else if bad[i] { ClIconView(icon: .close, size: 15, color: Cl.Colors.flash) }
                            else { ClIconView(icon: .check, size: 15, color: Cl.Colors.ok) }
                        }.frame(width: 20)
                        TextField(i == 0 ? "https://open.spotify.com/playlist/…" : "Spotify link \(i + 1)", text: Binding(get: { drafts[i] }, set: { drafts[i] = String($0.prefix(300)); error = nil; done = nil }))
                            .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                            .padding(10).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 10))
                            .accessibilityLabel("Spotify link \(i + 1)")
                    }
                }
                if invalid { ClText("Use a link to a Spotify playlist or album, like open.spotify.com/playlist/…", Cl.Roles.caption, tone: .careful) }
                if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                if let done { ClText(done, Cl.Roles.caption, tone: .ok) }
                HStack(spacing: 8) {
                    ClButton(busy ? "Checking links" : "Save showcase", size: .sm, enabled: dirty && !invalid && !busy, loading: busy) { save(filled) }
                    if dirty && !busy { ClButton("Cancel", variant: .ghost, size: .sm) { reset() } }
                }
                if !m.spotifyLinks.isEmpty && !dirty {
                    ClText("On your profile:", Cl.Roles.caption, tone: .tertiary).padding(.top, 4)
                    ForEach(Array(zip(m.spotifyTitles, m.spotifyLinks)), id: \.1) { title, url in
                        HStack(spacing: 8) {
                            PlatformLogoMark(logo: platformLogos["spotify"]!, size: 16)
                            ClText(title, Cl.Roles.bodySm, lines: 1)
                            Spacer()
                            ClButton("Open", variant: .link, size: .sm, accessibilityLabel: "Open \(title) in Spotify") { openExternalLink(url) }
                        }
                    }
                }
            }
        }
        .onAppear { reset() }
    }
    private func reset() { drafts = (0..<3).map { $0 < m.spotifyLinks.count ? m.spotifyLinks[$0] : "" }; error = nil }
    private func save(_ links: [String]) {
        busy = true; error = nil; done = nil
        Task {
            do {
                let titles = try await Core.shared.engine.saveSpotifyShowcase(links: links)
                done = titles.isEmpty ? "Spotify showcase removed from your profile." : "Spotify showcase saved. It shows on your profile now."
                if let fresh = try? await Core.shared.engine.myIntegrations() { onSaved(fresh) }
            } catch {
                self.error = "\(error)".replacingOccurrences(of: "Failed: ", with: "")
            }
            busy = false
        }
    }
}

private struct MostPlayedCard: View {
    @State private var on: Bool?
    @State private var error: String?
    var body: some View {
        SdCard(title: "Most played", info: "Friends see your top three games of the last 7 days. Play time is counted by the desktop app; turning this off deletes what was shared.") {
            SdRow(title: "Show my most played games to friends", icon: .gamepad, tone: (on ?? false) ? .lume : .dim, first: true, enabled: on != nil) {
                ClToggle(isOn: Binding(get: { on ?? false }, set: { v in
                    on = v; error = nil
                    Task { do { try await Core.shared.engine.setMostPlayed(on: v) } catch { if !v { self.error = "Turned off. Deleting what was shared failed; your computer deletes it next time it starts." } } }
                }))
            }
            if let error { ClText(error, Cl.Roles.caption, tone: .warm).padding(.top, 6) }
        }
        .onAppear {
            let snap = Core.shared.engine.achSnapshot()
            on = ((try? JSONSerialization.jsonObject(with: Data(snap.utf8))) as? [String: Any])?["most_played"] as? Bool ?? false
        }
    }
}

/// Profile → Showcase → Steam: "Show Steam stats on my profile".
struct SteamStatsToggle: View {
    let myUserId: String
    @State private var avail: Bool?
    @State private var shown: Bool?
    @State private var busy = false
    @State private var error: String?
    var body: some View {
        Group {
            if avail == false {
                ClText("Steam stats (level, games, hours) are not switched on for this Cipherline server yet. Your verified Steam account still shows.", Cl.Roles.caption, tone: .tertiary)
            } else if avail == true {
                VStack(alignment: .leading, spacing: 4) {
                    SdRow(title: "Show Steam stats on my profile", info: "Your Steam level, games, hours and recent achievements, shown to whoever can see your links.", first: true, enabled: shown != nil && !busy) {
                        ClToggle(isOn: Binding(get: { shown ?? true }, set: { v in
                            guard !busy else { return }
                            busy = true; shown = v; error = nil
                            Task {
                                do { try await Core.shared.engine.setSteamStatsShown(show: v) } catch { shown = !v; self.error = "Could not save. Try again in a moment." }
                                busy = false
                            }
                        }))
                    }
                    if shown == false { ClText("Hidden. Only you can see your Steam stats preview, under Profile → Integrations.", Cl.Roles.caption, tone: .tertiary) }
                    if let error { ClText(error, Cl.Roles.caption, tone: .careful) }
                }
            }
        }
        .padding(.top, 8)
        .task {
            avail = (try? await Core.shared.engine.myIntegrations())?.steamData
            if avail == true { shown = ((try? await Core.shared.engine.steamCard(userId: myUserId, isSelf: true))?.statsHidden).map { !$0 } ?? true }
        }
    }
}
