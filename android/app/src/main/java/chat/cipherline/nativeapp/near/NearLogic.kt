package chat.cipherline.nativeapp.near

import java.util.UUID

/*
 * Pure decisions for proximity sign-in (no Android types, so they are unit-tested on the JVM): the Bluetooth permission / adapter table,
 * UUID conversion, state -> screen mapping, the ETA rule, typed-code normalisation and the wording of the per-proof causes.
 * Spec: docs/plans/proximity-signin-ux.md (D, §2, §3).
 */

enum class Adapter { Unknown, Usable, Off, Denied, Unsupported }

/**
 * What the core is told by `ble_adapter()`.
 * Android < 12 (API 31) has no "Nearby devices" permission: scanning there needs LOCATION, which this feature will not ask for, so those phones
 * report [Adapter.Unsupported] and skip the Bluetooth proof (the local-network proof still works). Order matters: a missing permission is
 * reported before "off" (the app could not turn it on anyway), and "no advertiser" only once the adapter is on (it is null while off).
 */
fun decideAdapter(sdk: Int, adapterPresent: Boolean, hasAdvertise: Boolean, hasScan: Boolean, promptPending: Boolean, enabled: Boolean, hasAdvertiser: Boolean): Adapter = when {
    sdk < 31 -> Adapter.Unsupported
    !adapterPresent -> Adapter.Unsupported
    !(hasAdvertise && hasScan) -> if (promptPending) Adapter.Unknown else Adapter.Denied
    !enabled -> Adapter.Off
    !hasAdvertiser -> Adapter.Unsupported
    else -> Adapter.Usable
}

/** Show the "Let Cipherline find your other device" pre-prompt before a session starts? Only on Android 12+, with a permission missing, and not already answered. */
fun needsBluetoothPrePrompt(sdk: Int, adapterPresent: Boolean, hasAdvertise: Boolean, hasScan: Boolean, alreadyAsked: Boolean): Boolean =
    sdk >= 31 && adapterPresent && !(hasAdvertise && hasScan) && !alreadyAsked

/**
 * Which gate approves a device (see ApproveGate). The Cipherline app PIN is a fallback for a phone that has NOTHING to authenticate with, never an
 * alternative to a biometric / device credential that exists: it is allowed only when the platform says "no hardware" or "nothing enrolled / no secure
 * lock screen". A transient failure (hardware unavailable, lockout, security update required, unknown) on a phone that HAS a credential is `None`
 * (the approval fails closed), it must not open the weaker door.
 * [canAuth] is `BiometricManager.canAuthenticate(STRONG | DEVICE_CREDENTIAL)` on API 30+ (0 ok, 12 no hardware, 11 none enrolled, 1 hw unavailable,
 * 15 security update required, -2 unsupported, -1 unknown); on API 28-29 it is 0 when a strong biometric is enrolled, else 11.
 */
enum class GateKind { Biometric, AppPin, None }
fun decideGate(canAuth: Int, appPinOn: Boolean): GateKind = when {
    canAuth == 0 -> GateKind.Biometric
    (canAuth == 11 || canAuth == 12) && appPinOn -> GateKind.AppPin
    else -> GateKind.None
}

/** The in-app PIN gate's own throttle: [maxFails] wrong PINs in a row lock it for [lockMs]; a right one resets the count; attempts while locked do not count. */
class PinAttempts(private val maxFails: Int = 5, private val lockMs: Long = 60_000) {
    private var fails = 0
    private var blockedUntil = 0L
    fun blocked(now: Long) = now < blockedUntil
    fun record(ok: Boolean, now: Long) { if (ok) fails = 0 else if (++fails >= maxFails) { fails = 0; blockedUntil = now + lockMs } }
}

/** Android 17 (API 37) gates local-network access behind ACCESS_LOCAL_NETWORK, but only for apps that TARGET it. Today's targetSdk is 36: never. */
fun needsLocalNetworkPrompt(sdk: Int, targetSdk: Int, granted: Boolean): Boolean = sdk >= 37 && targetSdk >= 37 && !granted

// ── UUIDs ───────────────────────────────────────────────────────────────────────────────────────────────
// The core hands over canonical 8-4-4-4-12 lower-case text whose byte order is big-endian (cl_near::ble::uuid_string). BluetoothLeAdvertiser takes
// a ParcelUuid of the same text; on the AIR a 128-bit UUID is sent little-endian, which the platform reverses back for us.

private const val BASE_SUFFIX = "-0000-1000-8000-00805f9b34fb"

fun parseCoreUuid(s: String): UUID? = runCatching {
    if (s.length != 36 || listOf(8, 13, 18, 23).any { s[it] != '-' }) null else UUID.fromString(s)
}.getOrNull()

fun uuidToBytes(u: UUID): ByteArray = ByteArray(16) { i -> (if (i < 8) u.mostSignificantBits ushr (8 * (7 - i)) else u.leastSignificantBits ushr (8 * (15 - i))).toByte() }
fun uuidFromBytes(b: ByteArray): UUID { require(b.size == 16); var h = 0L; var l = 0L; for (i in 0 until 8) { h = (h shl 8) or (b[i].toLong() and 0xff); l = (l shl 8) or (b[i + 8].toLong() and 0xff) }; return UUID(h, l) }
/** The 16 bytes as they travel in an advertising packet (little-endian). */
fun uuidToAirBytes(u: UUID): ByteArray = uuidToBytes(u).reversedArray()
fun uuidFromAirBytes(b: ByteArray): UUID = uuidFromBytes(b.reversedArray())
/** Canonical text the core wants back (`near_ble_seen`): lower-case 8-4-4-4-12. */
fun coreUuidText(u: UUID): String = u.toString().lowercase()
/** 16-bit and 32-bit UUIDs arrive expanded onto the Bluetooth base UUID: they are not 128-bit service UUIDs and cannot be ours. */
fun isBaseExpanded(u: UUID): Boolean = u.toString().lowercase().endsWith(BASE_SUFFIX)

// ── state -> screen ─────────────────────────────────────────────────────────────────────────────────────
enum class NearScreen { None, Preparing, ShowCode, Scanning, Checking, AwaitApproval, Approving, Approved, Transferring, Paused, Done, Refused, Expired, Cancelled, Failed }

fun screenFor(phase: String): NearScreen = when (phase) {
    "creating_session" -> NearScreen.Preparing
    "showing_code" -> NearScreen.ShowCode
    "scanning" -> NearScreen.Scanning
    "peer_connected", "negotiating", "proving_ble", "proving_lan", "proof_verified" -> NearScreen.Checking
    "awaiting_approval" -> NearScreen.AwaitApproval
    "approving" -> NearScreen.Approving
    "approved" -> NearScreen.Approved
    "transferring" -> NearScreen.Transferring
    "transfer_paused" -> NearScreen.Paused
    "done" -> NearScreen.Done
    "refused" -> NearScreen.Refused
    "expired" -> NearScreen.Expired
    "cancelled" -> NearScreen.Cancelled
    "failed" -> NearScreen.Failed
    else -> NearScreen.None
}

/** A live session: something the person may need to see or cancel. */
fun isLive(phase: String) = screenFor(phase) in setOf(NearScreen.Preparing, NearScreen.ShowCode, NearScreen.Scanning, NearScreen.Checking, NearScreen.AwaitApproval, NearScreen.Approving, NearScreen.Approved, NearScreen.Transferring, NearScreen.Paused)

// ── transfer ETA (spec §2): only after >= 10 s of steady throughput AND >= 5 % received; minutes, never seconds ───
fun etaMinutes(elapsedMs: Long, done: Long, total: Long): Int? {
    if (total <= 0 || done <= 0 || elapsedMs < 10_000 || done * 20 < total) return null
    val remainingMs = (total - done).toDouble() * elapsedMs / done
    return maxOf(1, Math.ceil(remainingMs / 60_000.0).toInt())
}

fun fmtBytes(b: Long): String = when {
    b >= 1L shl 30 -> String.format(java.util.Locale.US, "%.1f GB", b / 1073741824.0)
    b >= 1L shl 20 -> String.format(java.util.Locale.US, "%.0f MB", b / 1048576.0)
    b >= 1L shl 10 -> String.format(java.util.Locale.US, "%.0f KB", b / 1024.0)
    else -> "$b B"
}

// ── typed codes ─────────────────────────────────────────────────────────────────────────────────────────
/** Crockford-style input: upper-case, O -> 0, I / L -> 1, anything not a letter or digit dropped, at most 8 characters. */
fun normalizeTyped(raw: String): String = raw.uppercase().filter { it.isLetterOrDigit() }.map { when (it) { 'O' -> '0'; 'I', 'L' -> '1'; else -> it } }.joinToString("").take(8)
/** `K7QM-42F8` -> `K7QM·42F8`. */
fun typedDisplay(code: String): String = code.filter { it.isLetterOrDigit() }.let { if (it.length == 8) it.substring(0, 4) + "·" + it.substring(4) else code }
/** `K 7 Q M, 4 2 F 8` for TalkBack. */
fun typedSpelled(code: String): String = code.filter { it.isLetterOrDigit() }.let { if (it.length == 8) it.substring(0, 4).toList().joinToString(" ") + ", " + it.substring(4).toList().joinToString(" ") else it.toList().joinToString(" ") }

// ── wording of the "Tried:" line ────────────────────────────────────────────────────────────────────────
fun bleCauseText(cause: String?): String = when (cause) {
    "off" -> "Bluetooth was off"
    "denied" -> "not allowed to use Bluetooth"
    "no_adapter" -> "no Bluetooth on this device"
    "skipped" -> "not tried"
    else -> "didn’t find it nearby"
}
fun lanCauseText(cause: String?): String = when (cause) {
    "denied" -> "local network access is off"
    "firewall" -> "blocked by a firewall"
    "skipped" -> "not tried"
    else -> "not on the same network"
}
/** Both proofs were blocked by permissions, not by distance (`C-n-perm`). */
fun bothBlockedByPermission(ble: String?, lan: String?) = (ble == "denied" || ble == "no_adapter") && lan == "denied"

/** What a scanned / pasted text is, before anything is sent to the core. */
enum class NearCodeKind { NotOurs, Cipherline }
fun classifyNearText(t: String): NearCodeKind { val s = t.trim(); return if (s.startsWith("CLN1:") || s.startsWith("cipherline://near")) NearCodeKind.Cipherline else NearCodeKind.NotOurs }

// ── which banner (spec E) ───────────────────────────────────────────────────────────────────────────────
enum class BannerKind { Incoming, Transferring, Reconnecting, Paused, Preparing, Done, SendStopped, Only, Partial, ReceiveFailed }

/** What a running transfer is doing right now (the core's `paused` field, the phase, and whether any bytes moved yet). */
enum class TransferView { Preparing, Moving, Reconnecting, PausedByMe, PausedByPeer }

/**
 * `paused` is the core's `NearStateFfi.paused`: "me" | "peer" = somebody paused ON PURPOSE (Resume is offered when "me"); null with
 * `phase == transfer_paused` (or `reconnecting`) = the connection dropped and the core is reconnecting by itself. Zero bytes on a `transferring`
 * state = the sender is still sealing (the core reads every attachment once), the spec's "preparing" rather than "0 of N".
 */
fun transferView(phase: String, paused: String?, reconnecting: Boolean, bytesDone: Long): TransferView = when {
    paused == "me" -> TransferView.PausedByMe
    paused == "peer" -> TransferView.PausedByPeer
    phase == "transfer_paused" || reconnecting -> TransferView.Reconnecting
    phase == "transferring" && bytesDone <= 0L -> TransferView.Preparing
    else -> TransferView.Moving
}

/**
 * The receiver has every byte but the core has not finished adding it to the chats (verify, merge, index: minutes on a big history). The
 * phase stays `transferring` and the counters sit at total/total, so the banner must say what is happening instead of freezing on "112 of
 * 112 MB, about 1 min left" (found live, lan-transfer e2e B8). Only the receiving side applies; the sender is done sending.
 */
fun isApplying(role: String, phase: String, paused: String?, reconnecting: Boolean, bytesDone: Long, bytesTotal: Long): Boolean =
    role != "approver" && role != "own_sender" && phase == "transferring" && paused == null && !reconnecting && bytesTotal > 0L && bytesDone >= bytesTotal

/**
 * How a transfer this phone ASKED for ended before any byte moved (the picker's end screens). Expiry and "did not answer" are their own
 * outcome: only a missing local network (or a lost connection) reads "isn't on the same Wi-Fi" (found live, lan-transfer e2e B5).
 */
/** The own-device request is still waiting for the other device (leaving the picker withdraws it). */
fun ownAskPending(phase: String): Boolean = screenFor(phase) in setOf(NearScreen.Preparing, NearScreen.Checking, NearScreen.AwaitApproval, NearScreen.Approving)

/** The other device approved and the network leg is up: the transfer runs (or ran) under the banner, so the picker closes and never cancels it. */
fun ownTransferBegun(phase: String): Boolean = screenFor(phase) in setOf(NearScreen.Transferring, NearScreen.Paused, NearScreen.Done)

/**
 * `TimedOut` is also the "other device too old" case: an old device never answers, and no app version is listed to tell in advance.
 * `Busy` = the other device's app declined because it was in another session (core refusal `busy`, answer revision 2); `EarlierRequest` =
 * an older version still shows this phone's earlier request and says no to every new one until that is answered or times out (core
 * refusal `earlier_request`, "the PC said no", 2026-11-25). Neither is the person's "not now".
 */
enum class OwnAskEnd { NoNetwork, TimedOut, Declined, Busy, EarlierRequest, Stopped, Failed }

fun ownAskEnd(screen: NearScreen, refusal: String?, failure: String?): OwnAskEnd = when (screen) {
    NearScreen.Refused -> when (refusal) {
        "no_proximity" -> OwnAskEnd.NoNetwork
        "busy" -> OwnAskEnd.Busy
        "earlier_request" -> OwnAskEnd.EarlierRequest
        else -> OwnAskEnd.Declined
    }
    NearScreen.Expired -> OwnAskEnd.TimedOut
    else -> when (failure) {
        "timeout", "no_answer", "session_gone" -> OwnAskEnd.TimedOut
        "network" -> OwnAskEnd.NoNetwork
        "peer_aborted" -> OwnAskEnd.Stopped
        else -> OwnAskEnd.Failed
    }
}

/** How a receiving transfer ended after it began, when nothing is kept (`Partial` covers "some arrived"): no room, or the link died. */
enum class ReceiveEnd { NoSpace, Lost, Interrupted }
fun receiveEnd(failure: String?): ReceiveEnd = when (failure) { "storage" -> ReceiveEnd.NoSpace; "interrupted" -> ReceiveEnd.Interrupted; else -> ReceiveEnd.Lost }

/**
 * The picker's "last active" words for the server's `last_active_on` (a `YYYY-MM-DD` day) or `last_seen_at` (ISO time): "today", "yesterday", "Nov 20",
 * "Nov 20, 2025" for another year. Unparsable input comes back as "a while ago" rather than raw text.
 */
fun lastActiveText(raw: String?, today: java.time.LocalDate): String {
    val day = raw?.takeIf { it.length >= 10 }?.let { runCatching { java.time.LocalDate.parse(it.substring(0, 10)) }.getOrNull() } ?: return "a while ago"
    return when {
        day == today -> S.fPickToday
        day == today.minusDays(1) -> S.fPickYesterday
        day.year == today.year -> day.format(java.time.format.DateTimeFormatter.ofPattern("MMM d", java.util.Locale.US))
        else -> day.format(java.time.format.DateTimeFormatter.ofPattern("MMM d, yyyy", java.util.Locale.US))
    }
}

/**
 * A device the picker lets the person choose. A phone is always offered: phones open their gateway socket without a `device_id`, so the API's
 * per-device `connected` flag is false for every phone for ever (B3; the desktop picker does the same). A computer that is not connected stays greyed.
 */
fun pickerSelectable(platform: String?, connected: Boolean): Boolean = connected || (platform ?: "").lowercase() in setOf("ios", "android")

/** Phases where a deliberate pause is shown as the transfer's banner (a paused transfer can sit under the account confirmation too). */
private fun transferPhase(phase: String) = phase == "transferring" || phase == "transfer_paused" || phase == "approved"

/** Banner priority is fixed here: incoming review > a running transfer > what the transfer left behind. `null` = nothing to show. */
fun bannerFor(role: String, phase: String, reconnecting: Boolean, pageOpen: Boolean, doneNoHistory: Boolean?, hasPartial: Boolean, doneDismissed: Boolean, onlyDismissed: Boolean, paused: String? = null, bytesDone: Long = 1L, hadTransfer: Boolean = false, failure: String? = null): BannerKind? {
    val sender = role == "approver" || role == "own_sender"
    return when {
        role == "approver" && !pageOpen && screenFor(phase) in setOf(NearScreen.Checking, NearScreen.AwaitApproval) -> BannerKind.Incoming
        paused != null && transferPhase(phase) -> BannerKind.Paused
        phase == "transfer_paused" || (phase == "transferring" && reconnecting) -> BannerKind.Reconnecting
        phase == "transferring" && bytesDone <= 0L -> BannerKind.Preparing
        phase == "transferring" -> BannerKind.Transferring
        phase == "done" && role == "new_device" && doneNoHistory == true -> if (onlyDismissed) null else BannerKind.Only
        phase == "done" && role != "none" && !doneDismissed && !(sender && doneNoHistory == true) -> BannerKind.Done
        // The sending side's transfer broke after the new device was already signed in (it is NOT "nothing was signed in").
        phase == "failed" && sender && hadTransfer && !doneDismissed && !pageOpen -> BannerKind.SendStopped
        hasPartial && (phase == "cancelled" || phase == "failed" || phase == "refused") -> BannerKind.Partial
        // The receiving side's transfer broke after it began and nothing is kept (no room, the link died): the picker is gone by then, so say it here.
        // xfer-bg: a request the app was closed in (core failure `interrupted`, reported at the next start): nothing else is on screen, so say it here.
        phase == "failed" && role == "own_receiver" && (hadTransfer || failure == "interrupted") && !doneDismissed && !pageOpen -> BannerKind.ReceiveFailed
        else -> null
    }
}

/** What the approval sheet offers for the history (security round F3). `LanOnly` = a same-network proof: approve only, never a transfer. */
enum class HistoryUi { LanOnly, Probing, Available, Unavailable }

/**
 * `historyAllowed` is the core's verdict (true only after a Bluetooth proof); an older core without the field reads as `proven == "wifi"`.
 * After a Bluetooth proof the sheet is on screen at once and `Probing` flips to `Available` / `Unavailable` when the background Wi-Fi probe ends;
 * "Approve only" is enabled in every state, "Approve and transfer history" only in `Available`.
 */
fun historyUi(historyAllowed: Boolean?, proven: String?, estimating: Boolean, available: Boolean): HistoryUi = when {
    historyAllowed == false || (historyAllowed == null && proven == "wifi") -> HistoryUi.LanOnly
    estimating -> HistoryUi.Probing
    available -> HistoryUi.Available
    else -> HistoryUi.Unavailable
}

/**
 * The approval sheet's history sentence (spec `b.ap.size`): "N messages and M attachments". With attachments switched off (or none) only messages
 * are named. Singular forms for 1. `null` counts (an older core) fall back to a neutral sentence with no numbers.
 */
fun historyCounts(messages: Long, attachments: Long, includeAttachments: Boolean): String {
    val fmt = java.text.NumberFormat.getIntegerInstance(java.util.Locale.US)
    val m = "${fmt.format(messages)} ${if (messages == 1L) "message" else "messages"}"
    if (!includeAttachments || attachments <= 0L) return m
    return "$m and ${fmt.format(attachments)} ${if (attachments == 1L) "attachment" else "attachments"}"
}

/**
 * What the platform tells the core about local-network access (`near_set_local_network`), or null when it cannot know. Android only gates
 * local-network sockets from API 37 for apps that TARGET 37; before that the answer is "unknown" unless a local connection has already worked.
 */
fun localNetworkReport(sdk: Int, targetSdk: Int, permissionGranted: Boolean, lanWorked: Boolean): String? = when {
    lanWorked -> "granted"
    sdk >= 37 && targetSdk >= 37 -> if (permissionGranted) "granted" else "denied"
    else -> null
}

/** Bytes only: the core's records_* now count transfer PARTS (<= 16 MiB each), which are never presented as messages or items. */
fun transferSubtitle(done: Long, total: Long, etaMin: Int?): String =
    if (etaMin != null) "${fmtBytes(done)} of ${fmtBytes(total)} · about $etaMin min left" else "${fmtBytes(done)} of ${fmtBytes(total)}"

/**
 * A device name from the server's directory is untrusted display text: control characters, every bidi override / isolate / mark and the
 * zero-width characters are removed, the result is trimmed and capped at 64 characters (code points). The same rule as the core's
 * `near::own::clean_label` and the desktop's `safeLabel` (security round L8). The holder sheet and the biometric prompt get the core's
 * already-cleaned label; this covers the picker, which shows the directory's name directly.
 */
fun cleanLabel(s: String?): String {
    if (s == null) return ""
    val b = StringBuilder()
    var i = 0
    while (i < s.length) {
        val cp = s.codePointAt(i)
        i += Character.charCount(cp)
        val bad = Character.isISOControl(cp) || cp == 0x061c || cp in 0x200b..0x200f || cp == 0x2028 || cp == 0x2029 ||
            cp in 0x202a..0x202e || cp == 0x2060 || cp in 0x2066..0x2069 || cp == 0xfeff
        if (!bad) b.appendCodePoint(cp)
    }
    val t = b.toString().trim()
    return t.codePoints().limit(64).toArray().let { String(it, 0, it.size) }
}
