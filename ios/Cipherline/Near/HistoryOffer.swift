import SwiftUI

/// After signing in on a device with no history: "Bring your history over?" (desktop `SignInHistoryPrompt`, strings `s.*`). Transfer starts the own-device LAN transfer
/// (contract section 7: the picker, the other device's "Send your history to <phone>?", then the banner with pause / resume / keep what
/// arrived), the only way history moves between devices now. The retired server-relayed sync has no entry point and no fallback.
/// Twin of android/.../near/HistoryOffer.kt.
struct HistoryOfferSheet: View {
    let onDone: () -> Void
    @State private var restore = false
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if restore {
                    // New phone, the old one gone: restore the encrypted backup file instead.
                    BackupRestoreSheet { fresh(); onDone() }
                } else {
                    // This phone <- your other device: the same picture the picker and the holder's sheet use.
                    DevicePair(left: NearIcons.smartphone, right: NearIcons.laptop).frame(maxWidth: .infinity).padding(.vertical, 6)
                    ClText(NS.sT, Cl.Roles.modalTitle, align: .center).frame(maxWidth: .infinity).accessibilityAddTraits(.isHeader)
                    ClText(NS.sS, Cl.Roles.body, tone: .secondary, align: .center).frame(maxWidth: .infinity)
                    HintRow(text: NS.sNet, icon: NearIcons.wifi)
                    // Stacked, full width, primary first.
                    ClButton(NS.sGo, fullWidth: true, icon: .download) {
                        // A path is chosen: the first-run "Restore from a backup?" offer must not pop up over the picker (found live); the picker
                        // and Settings › Storage still offer the restore.
                        engine.dismissBackupOffer()
                        onDone()
                        // The picker is a pushed page under this sheet: open it once the sheet is away.
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { Near.shared.pickOpen = true }
                    }
                    .accessibilityIdentifier("history-offer-transfer")
                    ClButton(NS.sRestore, variant: .ghost, fullWidth: true) { restore = true }
                    ClButton(NS.sFresh, variant: .ghost, fullWidth: true) { fresh(); onDone() }
                }
            }
            .padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }

    private func fresh() { engine.dismissHistoryPrompt(); engine.dismissBackupOffer() }
}
