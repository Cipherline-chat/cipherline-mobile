package chat.cipherline.nativeapp.near

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import chat.cipherline.nativeapp.design.PushPage

/** Everything Near puts over the signed-in app: the Add a device page, the transfer picker, the own-device send sheet. */
@Composable
fun NearHost() {
    val add by NearNav.add.collectAsState()
    val pick by NearNav.pick.collectAsState()
    // Sign-in surfaces: only with the whole proximity sign-in build (NEAR_SIGNIN).
    if (Near.enabled) PushPage(add, onBack = { NearNav.add.value = false; NearNav.addInitial = null }) { NearAddDevicePage(NearNav.addInitial) { NearNav.add.value = false; NearNav.addInitial = null } }
    // Transfer surfaces: always (the only way history moves between devices).
    // Back (system back / swipe-back) withdraws a request that is still waiting, like the page's own back arrow; leaving composition does not (xfer-bg).
    PushPage(pick, onBack = { withdrawWaitingAsk(); NearNav.pick.value = false }) { NearPickPage { NearNav.pick.value = false } }
    NearOwnSenderHost()
    if (Near.enabled) {
        PasskeyHost()          // near-android-3: add-a-passkey flow + "Add a way back into your account"
        RecoveryAlertHost()    // near-android-3: someone is recovering / a new device signed in by recovery
    }
}

/** The person left the picker on purpose while its request still waits for the other device: withdraw it. */
fun withdrawWaitingAsk() { val p = Near.state.value; if (p.role == "own_receiver" && ownAskPending(p.phase)) Near.cancel() }

/** Dialogs that must work signed out too (the first screen asks for Bluetooth; the approval gate may ask for the app PIN). */
@Composable
fun NearDialogsHost() {
    if (Near.enabled) NearPermissionHost()   // the Bluetooth pre-prompt: sign-in only
    NearNeedsHost()        // near-android-3: the permission pop-up (local network too)
    NearPinGateHost()      // the holder's approval may ask for the app PIN
}
