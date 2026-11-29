package chat.cipherline.nativeapp.calls

/*
 * calls-3 (owner, real phone on APK 561f9bc: "audio still comes out of the earpiece though the button says speakerphone").
 *
 * Root cause: on Android 12+ LiveKit's router (AudioSwitch's CommDeviceAudioSwitch) puts the call on the loudspeaker with
 * AudioManager.setCommunicationDevice(speaker). Right after selecting it, CallRoom.connect ran Session.applyPreferredInput(), which
 * with no microphone preference saved (the default) called AudioManager.clearCommunicationDevice() — undoing the speaker pick, so
 * a MODE_IN_COMMUNICATION call fell back to the platform default: the EARPIECE. The button kept saying "Speaker" because it showed
 * the device we ASKED for, never the route the system really used. The emulator has no earpiece (only "Speaker"), so clearing the
 * device changed nothing audible there — which is how emulator-only verification passed.
 *
 * Fix: no clearCommunicationDevice() without a saved microphone pick; the indicator reads the communication device back from the
 * system; every mismatch between what was asked for and what the system uses is re-asserted (bounded) after connect, after audio
 * focus comes back and when the system changes the device, and both routes go into the call report (`audio_route`).
 */

/** What an AudioManager communication device is, in route terms. Pure (types are AudioDeviceInfo.TYPE_* ints), unit-tested. */
fun routeKindOfDeviceType(type: Int?): RouteKind? = when (type) {
    null -> null
    2 /* TYPE_BUILTIN_SPEAKER */, 24 /* TYPE_BUILTIN_SPEAKER_SAFE */ -> RouteKind.Speaker
    1 /* TYPE_BUILTIN_EARPIECE */ -> RouteKind.Earpiece
    3 /* TYPE_WIRED_HEADSET */, 4 /* TYPE_WIRED_HEADPHONES */, 11 /* TYPE_USB_DEVICE */, 22 /* TYPE_USB_HEADSET */ -> RouteKind.Wired
    7 /* TYPE_BLUETOOTH_SCO */, 8 /* TYPE_BLUETOOTH_A2DP */, 26 /* TYPE_BLE_HEADSET */, 27 /* TYPE_BLE_SPEAKER */, 30 /* TYPE_BLE_BROADCAST */ -> RouteKind.Bluetooth
    else -> null
}

/** The word the call report and logs use for a route (a fixed enum, never a device name). */
fun routeWord(k: RouteKind?): String = when (k) {
    RouteKind.Speaker -> "speaker"
    RouteKind.Earpiece -> "earpiece"
    RouteKind.Wired -> "wired"
    RouteKind.Bluetooth -> "bluetooth"
    null -> "unknown"
}

/**
 * Should the requested route be asserted again? Only for a mismatch the system can fix: something was asked for, the system
 * reports a different route — or none at all ([actual] null: no communication device set, the cleared state that played from the
 * earpiece) — and the asked-for device is still available. Bounded by [attemptsLeft] (a phone that keeps refusing must not loop).
 * Pure, unit-tested.
 */
fun shouldReassertRoute(requested: RouteKind?, actual: RouteKind?, requestedAvailable: Boolean, attemptsLeft: Int): Boolean =
    requested != null && requested != actual && requestedAvailable && attemptsLeft > 0
