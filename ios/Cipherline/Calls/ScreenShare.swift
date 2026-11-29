import LiveKit
import ReplayKit
import SwiftUI

/// SENDING the phone's screen into a call (gap-calls V7), iOS side — WRITTEN BLIND (no Xcode here).
///
/// iOS cannot capture the whole screen from inside an app; it needs a ReplayKit Broadcast Upload
/// Extension (`CipherlineBroadcast`, ios/BroadcastExtension) that the system starts from the red
/// "Screen Broadcast" picker. LiveKit's `LKSampleHandler` forwards the frames over the app group to
/// this process, which publishes them through the room's E2EE frame cryptor — so the picture is
/// encrypted exactly like the camera, and `CallRoom.setScreenShare` refuses without the call key.
/// Share audio (docs/specs/ios-share-audio-fork.md): sent as its OWN end-to-end-encrypted stream through a second, helper connection
/// (`ShareAudioConn`, identity `<userId>~share-audio`), only when the server offers the grant route; otherwise not sent at all (never mixed
/// into the microphone). The vendored LiveKit (ios/Vendor/LiveKit) hands the broadcast extension's `.audioApp` samples to `ShareAudioTap`
/// instead of the microphone mixer; `ScreenShareCaptureOptions.appAudio` is unused. Viewers hear it only after Watch (ShareAudioHelper).
enum ShareQualityIOS: String, CaseIterable, Identifiable {
    case smooth = "Smooth", sharp = "Sharp"
    var id: String { rawValue }
    /// ios-call-2 #10: the numbers live in `SharePreset` (shared with the broadcast extension, which applies size + pacing).
    var preset: SharePreset { self == .smooth ? .smooth : .sharp }
    var sub: String { preset.sheetLine }
    /// Hand the choice to the extension (it reads it when the broadcast starts) — app group, no call data.
    func handOver() { UserDefaults(suiteName: SharePreset.appGroup)?.set(preset.rawValue, forKey: SharePreset.defaultsKey) }
    static var current: ShareQualityIOS {
        UserDefaults(suiteName: SharePreset.appGroup)?.string(forKey: SharePreset.defaultsKey) == SharePreset.sharp.rawValue ? .sharp : .smooth
    }
}

/// A handle on the live picker view, so a tap on OUR button can press the system's button (ios-calls-3 #4, see `BroadcastPickerButton`).
@MainActor
final class BroadcastPickerRef {
    fileprivate weak var view: RPSystemBroadcastPickerView?
    /// Presses the picker's own button, the way LiveKit's `BroadcastManager.requestActivation` does (public API only). False = no button found.
    @discardableResult
    func trigger() -> Bool {
        guard let b = view?.subviews.compactMap({ $0 as? UIButton }).first else { NSLog("[share] picker: no button found"); return false }
        NSLog("[share] picker: pressing the system button (frame=\(NSCoder.string(for: b.frame)) hidden=\(b.isHidden) alpha=\(b.alpha))")
        b.sendActions(for: .touchUpInside)
        return true
    }
}

/// The system broadcast picker. ReplayKit's own sheet is the only way to start a broadcast on iOS: pick "Cipherline Screen Share" there.
///
/// ios-calls-3 #4 (owner, TestFlight 3198eea6: "the start sharing button doesn't work anymore"): the picker used to be the ONLY thing
/// that took the tap — an invisible 48 pt UIKit view (alpha 0.02) laid over a `ClButton` that had hit testing switched off. A tap
/// anywhere on the visible button outside that small square did nothing, the button's own accessibility action did nothing (its children
/// were ignored and the group was a "button" with no action: VoiceOver / Switch Control could never start a share), and nothing logged.
/// Now the VISIBLE button's action presses the picker's button through `BroadcastPickerRef.trigger()` (what LiveKit's own
/// `requestActivation` does); this view sits UNDER the button as the live picker the ref points at (it never needs a touch itself).
struct BroadcastPickerButton: UIViewRepresentable {
    var ref: BroadcastPickerRef? = nil
    var onTap: () -> Void = {}
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> RPSystemBroadcastPickerView {
        let v = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 48, height: 48))
        v.preferredExtension = "chat.cipherline.app.broadcast"
        v.showsMicrophoneButton = false
        v.tintColor = .clear
        context.coordinator.onTap = onTap
        ref?.view = v
        DispatchQueue.main.async { context.coordinator.hook(v) }
        return v
    }
    func updateUIView(_ v: RPSystemBroadcastPickerView, context: Context) {
        context.coordinator.onTap = onTap
        ref?.view = v
        // The picker's internal button keeps its 48 pt size: stretch it over the whole control.
        for b in v.subviews.compactMap({ $0 as? UIButton }) { b.frame = v.bounds; b.autoresizingMask = [.flexibleWidth, .flexibleHeight] }
    }
    /// Take the whole proposed area (an UIView without an intrinsic size would otherwise be laid out at 48 x 48, centred).
    @available(iOS 16.0, *)
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: RPSystemBroadcastPickerView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 48, height: proposal.height ?? 48)
    }
    final class Coordinator: NSObject {
        var onTap: () -> Void = {}
        func hook(_ v: RPSystemBroadcastPickerView) {
            for b in v.subviews.compactMap({ $0 as? UIButton }) {
                b.frame = v.bounds; b.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                b.addTarget(self, action: #selector(tapped), for: .touchUpInside)
            }
        }
        @objc func tapped() { onTap() }
    }
}

/// Console button (calls-ui hook: one line next to the camera button). Free tier: locked → Pro sheet.
struct ScreenShareButton: View {
    @ObservedObject var room: CallRoom
    let canShare: Bool
    var size: CGFloat = 52
    /// Moderator-disabled / no channel permission copy (CALL-027): a tap says it instead of opening the picker.
    var blocked: String? = nil
    var onBlocked: (String) -> Void = { _ in }
    @State private var sheet = false
    var body: some View {
        // A console button like its neighbours (Android ScreenShareButton), not a tinted system glyph.
        ConsoleButton(icon: room.screenOn ? .screenShareOff : .screenShare,
                      label: !canShare ? callVideoLockedCopy(screen: true) : (blocked != nil && !room.screenOn) ? blocked! : room.screenOn ? "Stop sharing your screen" : "Share your screen",
                      tone: room.screenOn ? .live : .neutral, size: size) {
            if !canShare { Billing.shared.promptUpgrade("screenshare") }
            else if let b = blocked, !room.screenOn { onBlocked(b) }
            else if room.screenOn { Task { await CallManager.shared.stopScreenShare() } }
            else if !room.hasKey { CallManager.shared.notice = "Waiting for the call to be secured…" }
            else { sheet = true }
        }
        .sheet(isPresented: $sheet) { ClPopupHost { ShareSheet(room: room).clFitSheet(extra: 30) }.clIslandPresentation() }
    }
}

/// ios-call-2 #4 (owner: "the smooth or sharp prompt doesn't match the Cipherline look"): the app's own popup — title, quiet
/// caption, two choice rows like Camera quality, the primary ClButton and a ghost "Not now". No system grey, no segmented
/// control, no tinted hint box.
struct ShareSheet: View {
    @ObservedObject var room: CallRoom
    @State private var quality = ShareQualityIOS.smooth
    @State private var armed = false
    @State private var picker = BroadcastPickerRef()
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ClText("Share your screen", Cl.Roles.title).accessibilityAddTraits(.isHeader)
            ClText("Everyone in the call sees your whole screen, including notifications that pop up. The picture is end-to-end encrypted like the call.",
                   Cl.Roles.caption, tone: .tertiary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.bottom, 10)
            ForEach(ShareQualityIOS.allCases) { q in
                Button { quality = q; room.pendingShare = q; q.handOver() } label: {
                    HStack(spacing: 12) {
                        ClIconView(icon: q == .smooth ? .video : .eye, size: 18, color: q == quality ? ClDark.Colors.lume : ClDark.Colors.muted)
                            .frame(width: 36, height: 36)
                            .background(q == quality ? ClDark.Colors.lume.opacity(0.14) : Color.white.opacity(0.05), in: Circle())
                        VStack(alignment: .leading, spacing: 1) {
                            ClText(q.rawValue, Cl.Roles.bodyStrong)
                            ClText(q.sub, Cl.Roles.caption, tone: .tertiary, lines: 2)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        if q == quality { ClIconView(icon: .check, size: 18, color: ClDark.Colors.lume) }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 60)
                    .background(q == quality ? ClDark.Colors.lume.opacity(0.10) : .clear, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(q == quality ? ClDark.Colors.lume.opacity(0.45) : ClDark.Colors.border, lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(q.rawValue). \(q.sub)")
                .accessibilityAddTraits(q == quality ? [.isButton, .isSelected] : .isButton)
                .padding(.bottom, 6)
            }
            ClText("Start sharing opens the system screen-recording sheet: choose Start Broadcast there.", Cl.Roles.caption, tone: .tertiary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 4).padding(.bottom, 12)
            // ios-calls-3 #4: the visible button presses ReplayKit's picker itself (a tap anywhere on it, VoiceOver and Switch Control too);
            // the invisible picker underneath is the live view it presses.
            ZStack {
                BroadcastPickerButton(ref: picker, onTap: { room.pendingShare = quality; quality.handOver(); armed = true }).opacity(0.02)
                ClButton(armed ? "Waiting for Start Broadcast…" : "Start sharing", variant: .primary, size: .lg, fullWidth: true, icon: .screenShare) {
                    room.pendingShare = quality; quality.handOver(); armed = true
                    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                    if !picker.trigger() { BroadcastManager.shared.requestActivation() }
                }
            }
            .frame(height: 56)
            ClButton("Not now", variant: .ghost, size: .md, fullWidth: true) { dismiss() }
                .padding(.top, 8)
        }
        .padding(.horizontal, 20).padding(.top, 22).padding(.bottom, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .onAppear { quality = ShareQualityIOS.current; room.pendingShare = quality; quality.handOver() }
        // The broadcast really started (the room published it): the sheet has done its job.
        .onChange(of: room.screenOn) { on in if on { dismiss() } }
    }
}

/// "You're sharing your screen · Stop" (calls-ui hook: above the console).
struct ScreenShareChip: View {
    @ObservedObject var room: CallRoom
    var body: some View {
        if room.screenOn {
            Button { Task { await CallManager.shared.stopScreenShare() } } label: {
                HStack(spacing: 8) {
                    ClIconView(icon: .screenShare, size: 15, color: ClDark.Colors.text)
                    ClText("You're sharing your screen", Cl.Roles.bodySm, color: ClDark.Colors.text, lines: 1)
                    ClText("Stop", Cl.Roles.bodyStrong, color: ClDark.Colors.flash, lines: 1)
                }
                .padding(.horizontal, 14).frame(minHeight: 40)
                .background(ClDark.Colors.flash.opacity(0.16), in: Capsule())
                .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("You're sharing your screen. Stop sharing")
        }
    }
}

// ios-call-2 #2: starting is the picker's job alone (no `setScreenShare(true)` at the tap: on iOS 16–26 that showed a SECOND
// picker through `BroadcastManager.requestActivation`, on iOS 27 LiveKit's ScreenCaptureKit picker). CallRoom publishes when
// the extension says the broadcast started (`CallRoom.observeBroadcast`).
extension CallRoom {
    /// The quality the next broadcast publishes with (the sheet's choice; applied in `broadcastChanged(true)`).
    func prepareScreenShare(quality: ShareQualityIOS) { pendingShare = quality; quality.handOver() }
}
