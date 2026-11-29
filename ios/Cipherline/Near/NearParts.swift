import AVFoundation
import SwiftUI
import UIKit

// Shared pieces of the proximity sign-in screens: the glyphs the spec adds, the device pair, the Bluetooth / Wi-Fi check rows, hints, the calm
// state header, the scanner with the in-viewfinder "Allow camera" card, the code-screen capture guard. Twin of android/.../near/NearParts.kt.

/// Lucide (ISC) glyphs the spec adds; absolute M/L/C/Q/Z only (`parseIconPath`). Arcs are approximated with quadratics.
enum NearIcons {
    private static func i(_ d: String...) -> ClIcon { ClIcon(paths: d.map { .init(d: $0, fill: false, stroke: true) }) }
    static let bluetooth = i("M7 7L17 17L12 22L12 2L17 7L7 17")
    static let wifi = i("M2 8.82Q12 1.18 22 8.82", "M5 12.86Q12 7.14 19 12.86", "M8.5 16.43Q12 13.57 15.5 16.43", "M12 20L12.01 20")
    static let smartphone = i("M7 2L17 2C18.1 2 19 2.9 19 4L19 20C19 21.1 18.1 22 17 22L7 22C5.9 22 5 21.1 5 20L5 4C5 2.9 5.9 2 7 2Z", "M12 18L12.01 18")
    static let laptop = i("M4 6C4 5.45 4.45 5 5 5L19 5C19.55 5 20 5.45 20 6L20 16L4 16Z", "M2 20L22 20")
}

func platformIcon(_ platform: String?) -> ClIcon {
    if let p = platform?.lowercased(), ["android", "ios", "mobile", "phone"].contains(where: { p.contains($0) }) { return NearIcons.smartphone }
    return NearIcons.laptop
}
func platformName(_ platform: String?) -> String {
    switch platform?.lowercased() {
    case "android": return "Android"
    case "ios": return "iPhone"
    case "windows": return "Windows PC"
    case "mac", "macos": return "Mac"
    case "linux": return "Linux"
    case nil, "": return "Device"
    default: return platform ?? "Device"
    }
}

/// `**bold**` runs inside a string-table entry.
struct ClRich: View {
    let text: String
    var role: Cl.TypeRole = Cl.Roles.body
    var tone: ClTone = .secondary
    var align: TextAlignment = .leading
    var body: some View {
        let ui = UIFont(name: role.postScriptName, size: role.size) ?? .systemFont(ofSize: role.size)
        let extra = max(0, role.lineHeight - ui.lineHeight)
        let parts = text.components(separatedBy: "**")
        let bold = "Nunito-ExtraBold"
        let joined: Text = parts.enumerated().reduce(Text("")) { acc, e in
            e.offset % 2 == 1
                ? acc + Text(e.element).font(.custom(bold, size: role.size, relativeTo: .body)).foregroundColor(Cl.Colors.text)
                : acc + Text(e.element).font(.custom(role.postScriptName, size: role.size, relativeTo: .body)).foregroundColor(tone.color)
        }
        joined.lineSpacing(extra).padding(.vertical, extra / 2).multilineTextAlignment(align).fixedSize(horizontal: false, vertical: true)
    }
}

/// Two device glyphs joined by a dotted line (broken = refusal: grey, a gap in the line; no red, no warning icon).
struct DevicePair: View {
    let left: ClIcon
    let right: ClIcon
    var broken = false
    var live = false
    var body: some View {
        let tint = broken ? Cl.Colors.faint : Cl.Colors.lume
        HStack(spacing: 12) {
            glyph(left, tint)
            HStack(spacing: 6) {
                ForEach(0..<4, id: \.self) { i in
                    Circle().fill(broken && (i == 1 || i == 2) ? Color.clear : tint.opacity(live ? 0.8 : 0.5)).frame(width: 4, height: 4)
                }
            }
            glyph(right, tint)
        }
        .accessibilityHidden(true)
    }
    private func glyph(_ icon: ClIcon, _ tint: Color) -> some View {
        ClIconView(icon: icon, size: 26, color: tint).frame(width: 56, height: 56)
            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
    }
}

enum RowState { case trying, found, notFound, next, skipped }
struct CheckLine { let state: RowState; let line: String; let icon: ClIcon }

/// UX spec component 2: Bluetooth + Same Wi-Fi, each a tile, a title, one status line and a trailing state word (polite announcement).
struct ProximityCheck: View {
    let ble: CheckLine
    let lan: CheckLine
    var body: some View {
        VStack(spacing: 8) {
            CheckRow(title: NS.ckBle, row: ble)
            CheckRow(title: NS.ckLan, row: lan)
        }
    }
}

private struct CheckRow: View {
    let title: String
    let row: CheckLine
    @Environment(\.dynamicTypeSize) private var dts
    var body: some View {
        let active = row.state == .trying
        let stacked = dts >= .accessibility1   // spec §1: at >= 150 % text the state moves under the words
        let (word, tone): (String, ClTone) = {
            switch row.state {
            case .trying: return (NS.stTrying, .accent)
            case .found: return (NS.stOk, .ok)
            case .notFound: return (NS.stNo, .secondary)
            case .next: return (NS.stWait, .tertiary)
            case .skipped: return (NS.stSkip, .tertiary)
            }
        }()
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        HStack(spacing: 12) {
            if !stacked { SdTile(icon: row.icon, tone: row.state == .found || active ? .lume : .dim) }
            VStack(alignment: .leading, spacing: 0) {
                ClText(title, Cl.Roles.rowTitle)
                ClText(row.line, Cl.Roles.caption, tone: .secondary)
                if stacked { ClText(word, Cl.Roles.labelSm, tone: tone).padding(.top, 4) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !stacked { ClText(word, Cl.Roles.labelSm, tone: tone) }
        }
        .padding(12)
        .background(active ? Cl.Colors.lume.opacity(0.06) : Cl.Colors.deep, in: shape)
        .overlay(shape.strokeBorder(active ? Cl.Colors.lume.opacity(0.35) : Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title): \(word). \(row.line)")
    }
}

/// A `surface` row with a lume icon: how hints are drawn (never a yellow callout).
struct HintRow<Action: View>: View {
    let text: String
    var icon: ClIcon = .info
    @ViewBuilder var action: () -> Action
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                ClIconView(icon: icon, size: 18, color: Cl.Colors.lume)
                ClRich(text: text, role: Cl.Roles.bodySm, tone: .secondary).frame(maxWidth: .infinity, alignment: .leading)
            }
            action()
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}
extension HintRow where Action == EmptyView {
    init(text: String, icon: ClIcon = .info) { self.init(text: text, icon: icon) { EmptyView() } }
}

/// Calm full-width state page body: two device glyphs, title, body.
struct CalmHeader: View {
    let title: String
    var message: String?
    var broken = true
    var left: ClIcon = NearIcons.smartphone
    var right: ClIcon = NearIcons.laptop
    var body: some View {
        VStack(spacing: 12) {
            DevicePair(left: left, right: right, broken: broken)
            ClText(title, Cl.Roles.display, align: .center).padding(.top, 4).accessibilityAddTraits(.isHeader)
            if let message { ClRich(text: message, role: Cl.Roles.body, tone: .secondary, align: .center) }
        }.frame(maxWidth: .infinity)
    }
}

struct NearSpinner: View {
    let text: String
    var body: some View {
        VStack(spacing: 14) {
            ProgressView().progressViewStyle(.circular).tint(Cl.Colors.lume).scaleEffect(1.2)
            ClText(text, Cl.Roles.body, tone: .secondary, align: .center)
        }.frame(maxWidth: .infinity).padding(.top, 60)
    }
}

struct ProofLine: View {
    let proven: String
    var body: some View {
        HStack(spacing: 10) {
            ClIconView(icon: proven == "wifi" ? NearIcons.wifi : NearIcons.bluetooth, size: 18, color: Cl.Colors.lume)
            ClText(proven == "wifi" ? "Found on the same Wi‑Fi" : NS.apProofBle, Cl.Roles.bodyStrong).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(12).background(Cl.Colors.lume.opacity(0.08), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

/// One screen frame: abyss, the auth page's glow, an optional back button, a scrolling column. The code / check screens blank while recorded
/// (`HiddenFromCapture`, the existing QR screens' guard).
struct NearFrame<Content: View>: View {
    var onBack: (() -> Void)?
    var brand = false
    var secure = false
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(spacing: 0) {
            HStack { if let onBack { ClIconButton(icon: .back, label: "Back", action: onBack) }; Spacer() }
                .frame(height: onBack == nil ? 12 : 52).padding(.horizontal, 6)
            ScrollView {
                VStack(spacing: 14) {
                    if brand { NearBrand() }
                    content()
                }
                .padding(.horizontal, 22).padding(.vertical, 12).frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(ZStack {
            Cl.Colors.abyss
            RadialGradient(colors: [Cl.Colors.lume.opacity(0.10), .clear], center: .topTrailing, startRadius: 0, endRadius: 420)
        }.ignoresSafeArea())
        .modifier(NearCaptureGuard(on: secure))
    }
}

/// Logo + wordmark only (the sign-in prototype's brand row).
private struct NearBrand: View {
    var body: some View {
        HStack(spacing: 8) {
            Image("KeysMark").resizable().scaledToFit().frame(width: 30).accessibilityHidden(true)
            ClText("cipherline", Cl.Roles.display)
        }
        .frame(maxWidth: .infinity).accessibilityElement(children: .combine).accessibilityLabel("cipherline")
    }
}

/// Blank while the screen is recorded or mirrored (iOS cannot block a screenshot; this covers the capture), only on the code / check screens.
struct NearCaptureGuard: ViewModifier {
    let on: Bool
    func body(content: Content) -> some View { if on { content.modifier(HiddenFromCapture()) } else { content } }
}

// MARK: - The scanner with the in-viewfinder "Allow camera" card (spec A: no OS prompt on open)

func nearCameraAuth() -> NearCameraAuth {
    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .notDetermined: return .notDetermined
    case .restricted: return .restricted
    case .denied: return .denied
    case .authorized: return .authorized
    @unknown default: return .denied
    }
}

struct NearScanner: View {
    let onText: (String) -> Void
    @State private var cam = nearCameraAuth()
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        ZStack {
            switch cameraCard(cam) {
            case .scanner:
                ScannerBox(onText: onText).clipShape(shape)
                ClIconView(icon: .scan, size: 120, color: Cl.Colors.lume.opacity(0.7))
            case .allowCard:
                VStack(spacing: 10) {
                    ClIconView(icon: .camera, size: 34, color: Cl.Colors.muted)
                    ClText(NS.allowCamBody, Cl.Roles.bodySm, tone: .secondary, align: .center)
                    ClButton(NS.allowCamBtn, size: .sm) {
                        AVCaptureDevice.requestAccess(for: .video) { ok in DispatchQueue.main.async { cam = ok ? .authorized : .denied } }
                    }
                }.padding(20)
            case .off:
                VStack(spacing: 10) {
                    ClIconView(icon: .camera, size: 34, color: Cl.Colors.muted)
                    ClText(NS.camOffTitle, Cl.Roles.rowTitle, align: .center)
                    ClText(NS.camOffBody, Cl.Roles.bodySm, tone: .secondary, align: .center)
                    ClButton(NS.openSettings, variant: .ghost, size: .sm) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }
                }.padding(20)
            }
        }
        .frame(height: 300).frame(maxWidth: .infinity)
        .background(Cl.Colors.surface, in: shape)
        .overlay(shape.stroke(Cl.Colors.border, lineWidth: 1))
        .accessibilityElement(children: cameraCard(cam) == .scanner ? .ignore : .contain)
        .accessibilityLabel(cameraCard(cam) == .scanner ? NS.camA11y : "")
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in cam = nearCameraAuth() }   // back from Settings
    }

    private struct ScannerBox: UIViewControllerRepresentable {
        let onText: (String) -> Void
        func makeUIViewController(context: Context) -> QrScannerView.ScannerVC { let v = QrScannerView.ScannerVC(); v.onText = onText; return v }
        func updateUIViewController(_ vc: QrScannerView.ScannerVC, context: Context) {}
    }
}

#if DEBUG
/// DEBUG builds only: the simulator has no camera, so a code is pasted instead (the QR text is logged as `CL_NEAR_QR`).
struct DevPaste: View {
    let onText: (String) -> Void
    @State private var pasted = ""
    var body: some View {
        VStack(spacing: 8) {
            ClInput(text: $pasted, label: "DEV: paste code text", placeholder: "CLN1:…", plain: true)
            ClButton("Use pasted code", variant: .ghost, size: .sm, enabled: !pasted.trimmingCharacters(in: .whitespaces).isEmpty) { onText(pasted.trimmingCharacters(in: .whitespaces)) }
        }
    }
}
#endif
