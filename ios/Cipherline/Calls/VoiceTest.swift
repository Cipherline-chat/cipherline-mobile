import AVFoundation
import SwiftUI

/// Settings > Voice & Video test tools (mirrors Android calls/VoiceTest.kt). Written without a Mac
/// build. Nothing starts on its own: mic and camera are live only between Start and Stop, and
/// leaving the pane stops both.
struct MicTest: View {
    let inputPct: Double
    let gateOn: Bool
    let thresholdDb: Double
    @StateObject private var meter = MicMeter()
    @State private var denied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            GeometryReader { g in
                let frac = { (db: Double) in CGFloat(max(0, min(1, (db + 80) / 80))) }
                ZStack(alignment: .leading) {
                    Capsule().fill(Cl.Colors.abyss)
                    Capsule().fill(!gateOn || meter.db >= thresholdDb ? Cl.Colors.lume : Cl.Colors.faint).frame(width: g.size.width * frac(meter.db))
                    if gateOn { Rectangle().fill(Cl.Colors.flash).frame(width: 2).offset(x: g.size.width * frac(thresholdDb)) }
                }
            }
            .frame(height: 14).clipShape(Capsule())
            .accessibilityLabel(meter.running ? "Microphone level \(Int(meter.db)) decibels" : "Microphone level meter, not running")
            // srv-settings #162: side by side only while both labels fit on one line, else stacked full width.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { testButtons(fill: false) }
                VStack(spacing: 8) { testButtons(fill: true) }
            }
            if meter.running {
                HStack {
                    VStack(alignment: .leading, spacing: 0) {
                        ClText("Listen to mic", Cl.Roles.body)
                        ClText("Hear yourself while testing. Use headphones, or it will echo.", Cl.Roles.caption, tone: .tertiary)
                    }
                    Spacer()
                    ClToggle(isOn: $meter.listen)
                }
            }
            ClText(denied ? "Microphone access is off. Allow it in Settings to test."
                   : !meter.running ? "Speak into your phone to see your level. Nothing is recorded or sent."
                   : (gateOn && meter.db < thresholdDb ? "Below the gate: this would not be sent (\(Int(meter.db)) dB)." : "Sending: \(Int(meter.db)) dB"),
                   Cl.Roles.caption, tone: denied ? .warm : .tertiary)
        }
        .padding(.vertical, 6)
        .onAppear { meter.gain = Float(inputPct / 100) }
        .onChange(of: inputPct) { meter.gain = Float($0 / 100) }
        .onDisappear { meter.stop() }
    }

    @ViewBuilder private func testButtons(fill: Bool) -> some View {
        ClButton(meter.running ? "Stop test" : "Test microphone", variant: .ghost, size: .sm, fullWidth: fill, icon: meter.running ? .micOff : .mic) {
            if meter.running { meter.stop() } else {
                let result: (Bool) -> Void = { ok in Task { @MainActor in if ok { denied = false; meter.start() } else { denied = true } } }
                if #available(iOS 17.0, *) { AVAudioApplication.requestRecordPermission(completionHandler: result) }
                else { AVAudioSession.sharedInstance().requestRecordPermission(result) }
            }
        }
        .fixedSize(horizontal: !fill, vertical: false)
        ClButton("Test speakers", variant: .ghost, size: .sm, fullWidth: fill, icon: .volume) { CallSounds.play(.join) }
            .fixedSize(horizontal: !fill, vertical: false)
    }
}

@MainActor
final class MicMeter: ObservableObject {
    @Published var db: Double = -90
    @Published var running = false
    var gain: Float = 1
    /// Desktop "Listen to mic": the mic played back through the output while the test runs (headphones advised).
    @Published var listen = false { didSet { engine.mainMixerNode.outputVolume = listen ? min(2, gain) : 0 } }
    private let engine = AVAudioEngine()

    func start() {
        guard !running else { return }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode: .measurement, options: [.defaultToSpeaker])
        try? session.setActive(true)
        let input = engine.inputNode
        // No usable input (the simulator has no microphone; a denied permission or a route change gives 0 Hz): installTap on that format
        // raises an NSException and kills the app. Stay stopped instead.
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            return
        }
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { [weak self] buf, _ in
            guard let self, let ch = buf.floatChannelData?[0] else { return }
            let n = Int(buf.frameLength); var sum: Float = 0
            for i in 0..<n { sum += ch[i] * ch[i] }
            let rms = (sum / Float(max(n, 1))).squareRoot() * min(2, self.gain)
            let level = rms <= 0 ? -90 : Double(max(-90, min(0, 20 * log10(rms))))
            Task { @MainActor in self.db = level }
        }
        engine.connect(input, to: engine.mainMixerNode, format: format)
        engine.mainMixerNode.outputVolume = listen ? min(2, gain) : 0
        try? engine.start()
        running = true
    }

    func stop() {
        guard running else { return }
        engine.inputNode.removeTap(onBus: 0); engine.stop(); running = false; db = -90; listen = false
        // Battery: `start()` activated the shared session (playAndRecord / measurement); with the `audio` background mode a session left active
        // keeps the mic route and the app's audio privileges alive long after the test page is closed. Hand it back.
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}

/// Camera preview with the picture adjustments applied (preview only; calls send the camera as it is).
struct CameraPreview: View {
    let brightness: Double, contrast: Double, saturation: Double, back: Bool
    @State private var running = false
    @State private var denied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if running {
                PreviewLayer(back: back)
                    .aspectRatio(3.0 / 4.0, contentMode: .fit)
                    .brightness((brightness - 100) / 200)
                    .contrast(contrast / 100)
                    .saturation(saturation / 100)
                    .clipShape(RoundedRectangle(cornerRadius: 16))
                    .accessibilityLabel("Camera preview")
            }
            ClButton(running ? "Stop preview" : "Start preview", variant: .ghost, size: .sm, icon: running ? .videoOff : .video) {
                if running { running = false } else {
                    AVCaptureDevice.requestAccess(for: .video) { ok in Task { @MainActor in if ok { denied = false; running = true } else { denied = true } } }
                }
            }
            if denied { ClText("Camera access is off. Allow it in Settings to preview.", Cl.Roles.caption, tone: .warm) }
            else if running { ClText("Preview only. Brightness, contrast and saturation are shown here; calls send your camera as it is.", Cl.Roles.caption, tone: .tertiary) }
        }
        .padding(.vertical, 6)
        .onDisappear { running = false }
    }
}

private struct PreviewLayer: UIViewRepresentable {
    let back: Bool
    final class V: UIView {
        let session = AVCaptureSession()
        override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
        var layerP: AVCaptureVideoPreviewLayer { layer as! AVCaptureVideoPreviewLayer }
    }
    func makeUIView(context: Context) -> V {
        let v = V()
        if let dev = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: back ? .back : .front),
           let input = try? AVCaptureDeviceInput(device: dev), v.session.canAddInput(input) { v.session.addInput(input) }
        v.layerP.session = v.session
        v.layerP.videoGravity = .resizeAspectFill
        DispatchQueue.global().async { v.session.startRunning() }
        return v
    }
    func updateUIView(_ uiView: V, context: Context) {}
    static func dismantleUIView(_ uiView: V, coordinator: ()) { uiView.session.stopRunning() }
}
