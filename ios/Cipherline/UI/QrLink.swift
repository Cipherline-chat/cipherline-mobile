import SwiftUI
import AVFoundation
import CoreImage.CIFilterBuiltins

// QR sign-in / device linking (device-trust lane, desktop qrSignInController / phoneLinkController).
// WRITTEN BLIND: not compiled (no Mac build from the dev box). Mirrors android/.../ui/QrLink.kt.

/// Pages opened from Settings → Devices (hosted by `DeviceTrustHost`).
final class LinkNav: ObservableObject {
    static let shared = LinkNav()
    @Published var scan = false
    @Published var invite = false
}

func linkErr(_ e: Error) -> String { errorText(e) }

/// QR modules are drawn locally — a server-rendered code could be swapped for one the server holds the key to.
struct QrCodeImage: View {
    let text: String
    var size: CGFloat = 240
    var body: some View {
        if let img = Self.make(text) {
            Image(uiImage: img).interpolation(.none).resizable().frame(width: size, height: size)
                .background(Color.white).clipShape(RoundedRectangle(cornerRadius: 12))
                .accessibilityLabel("Sign-in QR code")
        }
    }
    static func make(_ text: String) -> UIImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8); f.correctionLevel = "M"
        guard let out = f.outputImage?.transformed(by: CGAffineTransform(scaleX: 10, y: 10)),
              let cg = CIContext().createCGImage(out, from: out.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// Camera scanner (AVFoundation, QR only). Calls `onText` once per distinct decoded text.
struct QrScannerView: View {
    let onText: (String) -> Void
    @State private var denied = false
    @State private var authorized = false
    var body: some View {
        ZStack {
            if !authorized && !denied {
                // The capture session is only built once access is granted: a ScannerVC created while the permission prompt
                // is still up fails to attach its input and would stay blank after the person taps Allow.
                ClText("Allowing camera…", Cl.Roles.rowTitle)
            } else if denied {
                VStack(spacing: 10) {
                    ClText("Camera access is off", Cl.Roles.rowTitle)
                    ClText("Cipherline uses the camera only to read a sign-in code. Nothing is recorded or kept.", Cl.Roles.caption, tone: .secondary, align: .center)
                    ClText("Turn the camera on in Settings to scan, or go back and sign in another way.", Cl.Roles.caption, tone: .secondary, align: .center)
                    ClButton("Open settings", variant: .ghost, size: .sm) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }
                }.padding(20)
            } else {
                ScannerRepresentable(onText: onText).clipShape(RoundedRectangle(cornerRadius: 16))
                ClIconView(icon: .scan, size: 120, color: Cl.Colors.lume.opacity(0.7))
            }
        }
        .frame(height: 300).frame(maxWidth: .infinity)
        .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).stroke(Cl.Colors.border, lineWidth: 1))
        .task {
            let ok = await AVCaptureDevice.requestAccess(for: .video)
            authorized = ok; denied = !ok
        }
    }

    private struct ScannerRepresentable: UIViewControllerRepresentable {
        let onText: (String) -> Void
        func makeUIViewController(context: Context) -> ScannerVC { let v = ScannerVC(); v.onText = onText; return v }
        func updateUIViewController(_ vc: ScannerVC, context: Context) {}
    }

    final class ScannerVC: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        var onText: ((String) -> Void)?
        private let session = AVCaptureSession()
        private var last = ""
        override func viewDidLoad() {
            super.viewDidLoad()
            guard let dev = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: dev), session.canAddInput(input) else { return }
            session.addInput(input)
            let out = AVCaptureMetadataOutput()
            guard session.canAddOutput(out) else { return }
            session.addOutput(out)
            out.setMetadataObjectsDelegate(self, queue: .main)
            out.metadataObjectTypes = [.qr]
            let layer = AVCaptureVideoPreviewLayer(session: session)
            layer.videoGravity = .resizeAspectFill; layer.frame = view.bounds
            view.layer.addSublayer(layer)
        }
        override func viewDidLayoutSubviews() { super.viewDidLayoutSubviews(); view.layer.sublayers?.first?.frame = view.bounds }
        override func viewDidAppear(_ animated: Bool) { super.viewDidAppear(animated); DispatchQueue.global().async { self.session.startRunning() } }
        override func viewWillDisappear(_ animated: Bool) { super.viewWillDisappear(animated); session.stopRunning() }
        func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
            guard let t = (objects.first as? AVMetadataMachineReadableCodeObject)?.stringValue, t != last else { return }
            last = t; onText?(t)
        }
    }
}

private func fmtCode(_ c: String) -> String { c.count == 6 ? String(c.prefix(3)) + " " + String(c.dropFirst(3)) : c }

private struct CodeBox: View {
    let code: String
    var body: some View {
        Text(fmtCode(code)).font(.system(size: 40, weight: .bold, design: .monospaced)).tracking(4).foregroundColor(Cl.Colors.lume)
            .frame(maxWidth: .infinity).padding(.vertical, 18)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
    }
}

private struct ChoiceCard: View {
    let title: String; let body_: String; let icon: ClIcon; let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 12) {
                ClIconView(icon: icon, size: 24, color: Cl.Colors.lume)
                VStack(alignment: .leading, spacing: 4) { ClText(title, Cl.Roles.rowTitle); ClText(body_, Cl.Roles.caption, tone: .secondary) }
                Spacer(minLength: 0)
            }
            .padding(16).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
        }.buttonStyle(.plain)
    }
}

// ── NEW device: sign in with a QR code (A16) / scan a signed-in device's invite (A17) ───────────

struct QrSignInView: View {
    let onBack: () -> Void
    let onSignedIn: () -> Void
    @State private var mode: String?            // nil = choose | show | scan
    @State private var shown: ShownLinkFfi?
    @State private var progress: LinkProgressFfi?
    @State private var error: String?
    @State private var remaining = 0
    @State private var busy = false
    @State private var switchAsk = false
    private var engine: ClEngine { Core.shared.engine }

    private func cancel() { engine.linkCancel(); shown = nil; progress = nil; mode = nil; error = nil }

    private func start(_ m: String, qr: String? = nil) {
        mode = m; error = nil; progress = nil; shown = nil; busy = true
        Task {
            do {
                let s = m == "show" ? try await engine.linkBeginShowQr() : try await engine.linkJoinInvite(qrText: qr ?? "")
                shown = s; remaining = Int(s.expiresInS)
            } catch { self.error = linkErr(error) }
            busy = false
        }
    }

    var body: some View { bodyContent.modifier(HiddenFromCapture()) }   // L-14 (written blind)
    @ViewBuilder private var bodyContent: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Sign in with a QR code", onBack: { engine.linkCancel(); onBack() }) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 16) { content }.padding(.horizontal, 20).padding(.vertical, 16)
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .accountSwitchAlert(isPresented: $switchAsk, onConfirm: {
            busy = true
            Task {
                do { _ = try await confirmAccountSwitch(); onSignedIn() }
                catch { self.error = linkErr(error); shown = nil; progress = nil; mode = nil }
                busy = false
            }
        }, onCancel: {
            // Core drops the parked session; back to the QR screen.
            shown = nil; progress = nil; mode = nil; error = nil
            Task { await engine.cancelAccountSwitch() }
        })
        .task(id: shown?.linkId) {
            guard let s = shown else { return }
            var left = Int(s.expiresInS)
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000); left -= 2; remaining = max(0, left)
                if let p = try? await engine.linkPoll() {
                    progress = p
                    if ["confirm", "denied", "expired", "error"].contains(p.phase) { break }
                }
                if left <= 0 { progress = LinkProgressFfi(phase: "expired", code: nil, identity: nil, message: nil, locked: false, expiresInS: 0); engine.linkCancel(); break }
            }
        }
    }

    @ViewBuilder private var content: some View {
        let p = progress
        if p?.phase == "confirm", let id = p?.identity {
            let tag = id.username + (id.discriminator.map { "#" + String(format: "%04d", $0) } ?? "")
            ClText("Sign in as \(tag)?", Cl.Roles.title)
            ClText("\(id.approvedByDeviceName.isEmpty ? "Another device" : id.approvedByDeviceName) approved this sign-in. Continue only if this is your account.", Cl.Roles.body, tone: .secondary)
            if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
            ClButton("Continue as \(tag)", loading: busy, fullWidth: true) {
                busy = true
                Task {
                    do { try await engine.linkConfirm(); onSignedIn() }
                    catch {
                        // The held-back sign-in is parked in core: ask, never a generic error.
                        if isAccountSwitch(error) { switchAsk = true } else { self.error = linkErr(error) }
                        busy = false
                    }
                }
            }
            ClButton("This isn't my account", variant: .danger, enabled: !busy, fullWidth: true) { cancel() }
        } else if p?.phase == "denied" {
            ClText(p?.locked == true ? "Too many wrong codes. For your safety this code was cancelled." : "That sign-in was declined on the other device.", Cl.Roles.body, tone: .careful)
            ClButton("Try again", fullWidth: true) { cancel() }
        } else if p?.phase == "expired" {
            ClText("This code expired.", Cl.Roles.body, tone: .careful); ClButton("Try again", fullWidth: true) { cancel() }
        } else if p?.phase == "error" {
            ClText(p?.message ?? "Something went wrong.", Cl.Roles.body, tone: .careful); ClButton("Try again", fullWidth: true) { cancel() }
        } else if mode == nil {
            ClText("Use a device that's already signed in to your account.", Cl.Roles.body, tone: .secondary)
            ChoiceCard(title: "Show a code for another phone", body_: "On a phone that is already signed in, open Settings → Security & devices → Link a device → Scan, and point it at this one.", icon: .share) { start("show") }
            ChoiceCard(title: "Scan a code from your computer", body_: "On a signed-in computer, open Settings → Devices → Sign in on your phone, then scan the code it shows.", icon: .scan) { mode = "scan" }
        } else if mode == "scan" && shown == nil {
            ClText("Scan the code shown on your signed-in computer.", Cl.Roles.body, tone: .secondary)
            if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
            QrScannerView { text in if !busy { start("scan", qr: text) } }
            ClButton("Back", variant: .ghost, fullWidth: true) { mode = nil; error = nil }
        } else if let s = shown {
            if let qr = s.qrText {
                ClText("Scan this on a signed-in phone", Cl.Roles.title)
                ClText("On a phone that is already signed in: Settings → Security & devices → Link a device → Scan.", Cl.Roles.body, tone: .secondary)
                HStack { Spacer(); QrCodeImage(text: qr); Spacer() }
                ClText("Check the other device shows \(s.fingerprint)", Cl.Roles.caption, tone: .tertiary, align: .center)
            }
            if let code = p?.code ?? s.code {
                ClText(s.viaInvite ? "Type this code on your computer" : "Type this code on the other device", Cl.Roles.title)
                CodeBox(code: code)
                ClText("Only type it on a device you own. Never read it out to anyone.", Cl.Roles.caption, tone: .tertiary)
            }
            if p?.phase == "approving" { ClText("Approved — finishing up…", Cl.Roles.body, tone: .accent) }
            if p?.phase == "opening" { ClText("Signing you in…", Cl.Roles.body, tone: .accent) }
            ClText("Expires in \(remaining / 60):\(String(format: "%02d", remaining % 60))", Cl.Roles.caption, tone: .tertiary)
            ClButton("Cancel", variant: .ghost, fullWidth: true) { cancel() }
        } else {
            ClText("Starting…", Cl.Roles.body, tone: .secondary)
        }
    }
}

// ── APPROVER: scan a new device's code ─────────────────────────────────────────────────────────

struct LinkScanView: View {
    let onBack: () -> Void
    /// A code handed over by Settings' one scanner (profile-polish A1).
    var initial: String? = nil
    @State private var preview: ApproverPreviewFfi?
    @State private var code = ""
    @State private var totp = ""
    @State private var needTotp = false
    @State private var error: String?
    @State private var busy = false
    @State private var done = false
    @State private var denied = false
    private var engine: ClEngine { Core.shared.engine }

    var body: some View { bodyContent.modifier(HiddenFromCapture()) }   // L-14 (written blind)
    @ViewBuilder private var bodyContent: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Scan a sign-in code", onBack: onBack) { EmptyView() }
            ScrollView { VStack(alignment: .leading, spacing: 14) { content }.padding(.horizontal, 20).padding(.vertical, 16) }
        }.background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: initial) {
            guard let text = initial, preview == nil else { return }
            busy = true
            do { let p = try await engine.linkScan(qrText: text); preview = p; needTotp = p.requires2fa } catch { self.error = linkErr(error) }
            busy = false
        }
    }

    @ViewBuilder private var content: some View {
        if done {
            ClText("Approved", Cl.Roles.title, tone: .ok)
            ClText("\(preview?.deviceLabel ?? "The device") is signing in to your account now.", Cl.Roles.body, tone: .secondary)
            ClButton("Done", fullWidth: true, action: onBack)
        } else if denied {
            ClText("Declined", Cl.Roles.title)
            ClText("That code was cancelled. The other device can never be approved with it.", Cl.Roles.body, tone: .secondary)
            ClButton("Done", fullWidth: true, action: onBack)
        } else if let pv = preview {
            // What is being approved, in plain words (owner ask): a NEW device signing in to THIS account.
            ClText("Sign a new device in to your account?", Cl.Roles.title)
            ClText("It says it is “\(pv.deviceLabel)”" + (pv.platform.map { " (\(platformLabel($0)))" } ?? "") + ". Check it shows \(pv.fingerprint).", Cl.Roles.body, tone: .secondary)
            ClText("Approving signs it in as you, right now, with access to your messages and calls. Only approve a device that is in your hands.", Cl.Roles.body, tone: .secondary)
            if pv.requiresCode {
                ClInput(text: Binding(get: { code }, set: { code = String($0.filter(\.isNumber).prefix(6)); error = nil }), label: "Code shown on that device", helper: "Six digits. It appears after you scan.", keyboard: .numberPad)
            }
            if needTotp { ClInput(text: Binding(get: { totp }, set: { totp = String($0.filter { $0.isLetter || $0.isNumber }.prefix(16)) }), label: "Authenticator code", helper: "Or a backup code.", keyboard: .numberPad) }
            if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
            ClButton("Approve", enabled: (!pv.requiresCode || code.count == 6) && (!needTotp || totp.count >= 6), loading: busy, fullWidth: true) {
                busy = true; error = nil
                Task {
                    do {
                        let r = try await engine.linkApprove(linkId: pv.linkId, code: code.isEmpty ? nil : code, totp: totp.count == 6 ? totp : nil, backup: totp.count > 6 ? totp : nil)
                        if r.ok { done = true } else {
                            if r.errorCode == "link_2fa_required" || r.errorCode == "link_2fa_invalid" { needTotp = true }
                            if r.errorCode == "link_locked" { preview = nil; error = "Too many wrong codes. That code was cancelled — ask for a new one." } else { error = r.message }
                        }
                    } catch { self.error = linkErr(error) }
                    busy = false
                }
            }
            ClButton("Not me — decline", variant: .danger, enabled: !busy, fullWidth: true) {
                busy = true
                Task { do { try await engine.linkDeny(linkId: pv.linkId); denied = true } catch { self.error = linkErr(error) }; busy = false }
            }
        } else {
            ClText("Point the camera at the code on the device you want to sign in.", Cl.Roles.body, tone: .secondary)
            if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
            QrScannerView { text in
                guard !busy else { return }
                busy = true; error = nil
                Task {
                    do { let p = try await engine.linkScan(qrText: text); preview = p; needTotp = p.requires2fa } catch { self.error = linkErr(error) }
                    busy = false
                }
            }
        }
    }
}

// ── APPROVER: this phone shows an invite code for a NEW device to scan ───────────────────────────

struct InviteShowView: View {
    let onBack: () -> Void
    @State private var shown: InviteShownFfi?
    @State private var prog: InviteProgressFfi?
    @State private var code = ""
    @State private var totp = ""
    @State private var error: String?
    @State private var busy = false
    @State private var phase = "starting"     // starting | active | approving | granted | done | ended
    @State private var attempt = 0
    @State private var joinedLabel: String?     // the `claimed` poll carries no label (the new device purged its session): keep the one `joined` had
    private var engine: ClEngine { Core.shared.engine }

    var body: some View { bodyContent.modifier(HiddenFromCapture()) }   // L-14 (written blind)
    @ViewBuilder private var bodyContent: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Sign in a new device", onBack: onBack) { EmptyView() }
            ScrollView { VStack(alignment: .leading, spacing: 14) { content }.padding(.horizontal, 20).padding(.vertical, 16) }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task(id: attempt) {
            phase = "starting"; error = nil; code = ""
            guard let s = try? await engine.inviteCreate() else { error = "Couldn’t start. Try again."; phase = "ended"; return }
            shown = s; phase = "active"
            var left = Int(s.expiresInS)
            while phase != "ended" && phase != "done" && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000); left -= 2
                if let p = try? await engine.invitePoll(inviteId: s.inviteId) {
                    prog = p
                    if let l = p.deviceLabel { joinedLabel = l }
                    switch p.state {
                    case "claimed": phase = "done"
                    case "denied": error = p.locked ? "Too many wrong codes. That code was cancelled." : "Declined."; phase = "ended"
                    case "expired": error = "This code expired."; phase = "ended"
                    case "granted": if phase == "approving" { phase = "granted" }
                    default: break
                    }
                }
                if left <= 0 && phase != "granted" { error = "This code expired."; phase = "ended" }
            }
        }
    }

    @ViewBuilder private var content: some View {
        let p = prog
        if phase == "done" {
            ClText("\(joinedLabel ?? "The device") is signed in.", Cl.Roles.title, tone: .ok); ClButton("Done", fullWidth: true, action: onBack)
        } else if phase == "ended" {
            ClText(error ?? "Something went wrong.", Cl.Roles.body, tone: .careful); ClButton("Show a new code", fullWidth: true) { attempt += 1 }
        } else if let s = shown {
            if p?.state == "joined" || phase == "approving" || phase == "granted" {
                ClText("\(p?.deviceLabel ?? "A device") wants to sign in", Cl.Roles.title)
                ClText("Type the six digits it is showing. If you don't see any, that isn't your device — decline.", Cl.Roles.body, tone: .secondary)
                if phase == "granted" { ClText("Approved — waiting for it to finish…", Cl.Roles.body, tone: .accent) } else {
                    ClInput(text: Binding(get: { code }, set: { code = String($0.filter(\.isNumber).prefix(6)); error = nil }), label: "Code on that device", keyboard: .numberPad)
                    if p?.requires2fa == true { ClInput(text: Binding(get: { totp }, set: { totp = String($0.filter { $0.isLetter || $0.isNumber }.prefix(16)) }), label: "Authenticator code", keyboard: .numberPad) }
                    if let e = error { ClText(e, Cl.Roles.bodySm, tone: .careful) }
                    ClButton("Approve", enabled: code.count == 6, loading: busy, fullWidth: true) {
                        busy = true; error = nil
                        Task {
                            do {
                                let r = try await engine.linkApprove(linkId: s.inviteId, code: code, totp: totp.count == 6 ? totp : nil, backup: totp.count > 6 ? totp : nil)
                                if r.ok { phase = "approving" } else { error = r.message }
                            } catch { self.error = linkErr(error) }
                            busy = false
                        }
                    }
                    ClButton("Not this device — decline", variant: .danger, enabled: !busy, fullWidth: true) {
                        busy = true
                        Task {
                            do { try await engine.linkDeny(linkId: s.inviteId); error = "Declined. That code can no longer sign anything in."; phase = "ended" } catch { self.error = linkErr(error) }
                            busy = false
                        }
                    }
                }
            } else {
                ClText("Scan this on the new device", Cl.Roles.title)
                ClText("On the new phone choose Sign in with a QR code → Scan a code.", Cl.Roles.body, tone: .secondary)
                HStack { Spacer(); QrCodeImage(text: s.qrText); Spacer() }
            }
        } else { ClText("Starting…", Cl.Roles.body, tone: .secondary) }
    }
}


/// Security L-14 (written blind): a pairing QR / six-digit code is blanked while the screen is recorded or mirrored, even with the
/// global "Hide from screenshots & recordings" switch off. (iOS offers no way to block a screenshot; CaptureShield covers the capture.)
struct HiddenFromCapture: ViewModifier {
    @State private var captured = UIScreen.main.isCaptured
    func body(content: Content) -> some View {
        content
            .overlay { if captured { Cl.Colors.abyss.ignoresSafeArea() } }
            .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in captured = UIScreen.main.isCaptured }
    }
}
