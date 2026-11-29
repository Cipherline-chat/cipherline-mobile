import Foundation

/// Verbatim from docs/plans/proximity-signin-ux.md §8 (generated from the prototype's strings.js). `{x}` = variable, `**x**` = bold.
/// iOS-only keys: `hint.bt.off.ios`, `bio.ios.reason`, `e.ios.keep`, `e.bg.s`. Twin of android/.../near/NearStrings.kt.
enum NS {
    static func f(_ t: String, _ kv: (String, String)...) -> String {
        var o = t
        for (k, v) in kv { o = o.replacingOccurrences(of: "{\(k)}", with: v) }
        return o
    }
    static let cancel = "Cancel", tryAgain = "Try again", done = "Done", notNow = "Not now", close = "Close", cont = "Continue"
    static let recoveryLead = "No other device?", recoveryLink = "Use recovery", createLead = "New to Cipherline?", createBtn = "Create an account"
    static let newCode = "New code every 30 s"
    static let codeA11y = "Sign-in code. It changes every 30 seconds. Scan it with Cipherline on a device that’s already signed in."
    static let inviteA11y = "Add-a-device code. It changes every 30 seconds. Scan it with Cipherline on the new device."
    static let openSettings = "Open settings", thisPhone = "this phone"
    // A
    static let aTitle = "Sign in"
    static let aSub = "Scan the code on a device that’s already signed in. On it, open **Settings › Security & devices › Add a device**."
    static let allowCamBody = "Cipherline uses the camera only to read the code. Nothing is recorded or kept."
    static let allowCamBtn = "Allow camera", camA11y = "Camera. Point it at the code on your other device."
    static let otherPhone = "Is your other device a phone?", showInstead = "Show a code instead"
    static let notOurs = "That isn’t a Cipherline sign-in code."
    static let newDeviceCode = "That code is from another device that’s signing in. Scan the one in **Add a device** on a device that’s already signed in."
    static let camOffTitle = "Camera access is off", camOffBody = "Turn the camera on in Settings to scan, or show or type a code instead."
    static let showTitle = "Scan this with your other phone", showSub = "On it: **Settings › Security & devices › Add a device**."
    static let showNear = "Keep both phones close: Bluetooth or the same Wi‑Fi.", showBack = "Scan a code instead"
    static let preparing = "Preparing your code…"
    static let offlineTitle = "You’re offline", offlineBody = "A sign-in code needs the internet. Connect, and a code appears here."
    static let errorTitle = "Couldn’t get a code", errorBody = "Something went wrong on our side. Try again in a moment."
    static let nCheckTitle = "Checking that {approver} is next to {thisDevice}…", nCheckSub = "Keep both devices close, with Cipherline open on both. This takes up to 20 seconds."
    static let nWaitTitle = "Approve on {approver}", nWaitBody = "{approver} is showing what’s signing in. Approve it there to continue."
    static let signing = "Signing you in…"
    static let declinedTitle = "Declined on your other device", declinedBody = "Nothing was signed in. If that was a mistake, show a new code and try again.", declinedBtn = "Show a new code"
    static let lostTitle = "Lost touch with your other device", lostBody = "It closed or went offline before it approved. Nothing was signed in."
    // check rows
    static let ckBle = "Bluetooth", ckLan = "Same Wi‑Fi"
    static let bleTrying = "Looking for {device} nearby…", bleOk = "Found nearby", bleNone = "Didn’t find it nearby", bleOff = "Bluetooth is off on {thisDevice}"
    static let bleDenied = "Cipherline isn’t allowed to use Bluetooth", bleNoAdapter = "This device has no usable Bluetooth"
    static let lanWaiting = "Tried next if Bluetooth doesn’t find it", lanTrying = "Looking for {device} on this network…", lanOk = "Found on the same network", lanNone = "Not on the same network"
    static let lanDenied = "Local network access is off for Cipherline"
    static let stTrying = "Checking", stOk = "Found", stNo = "Not found", stWait = "Next", stSkip = "Skipped"
    static let hintCloser = "**Bring {device} closer.** Within arm’s reach works best."
    static let hintBtOffIos = "**Bluetooth is off.** Turn it on in Control Center, or keep going with Wi‑Fi."
    static let hintLanSame = "**Not on the same Wi‑Fi?** Join both devices to one network now — Cipherline keeps looking."
    // B
    static let bTitle = "Add a device"
    static let segScan = "Scan", segShow = "Show my code"
    static let bScanSub = "Point the camera at the code on the new device.", bScanPhone = "New device is a phone? Use **Show my code** and let it scan.", bType = "Type a code instead"
    static let bShowTitle = "Scan this with the new device", bShowSub = "Open Cipherline on it. Its first screen is a camera."
    static let bTypeLabel = "Code shown on the new device", bTypeHelp = "8 letters and numbers, under its sign-in code."
    static let inTitle = "{device} wants to sign in", inSub = "It used the code from this device. Review it while it’s next to you.", inBtn = "Review"
    static let bCheckTitle = "Checking that it’s next to you…", bCheckSub = "Keep {device} close. This takes up to 20 seconds."
    static let apTitle = "Sign in {device}?", apClaimed = "Name and type as the new device reports them."
    static let apProofBle = "Found nearby over Bluetooth", apProofLan = "Found on the same network as {thisDevice}"
    static let apWarn = "Approving signs it in as you, right now, with access to your messages and calls. Only approve a device you’re holding."
    static let apSizing = "Working out what to send…", apLanProbe = "Checking for a Wi‑Fi path to send your history…"
    static let apSize = "**Your history: {size}.** {messages} messages and {attachments} attachments, plus your emojis, sounds and settings. It goes straight over your Wi‑Fi, never through our servers."
    /// No spec key: the attachments switch is off.
    static let apSizeText = "**Your history: {size}.** {messages} messages, plus your emojis, sounds and settings. It goes straight over your Wi‑Fi, never through our servers."
    static let apAttach = "Include attachments ({attSize})", apBoth = "Approve and transfer history", apOnly = "Approve only", apApprove = "Approve", apDeny = "Not mine — deny"
    static let apNoLan = "History can’t move now: {device} isn’t on the same Wi‑Fi as {thisDevice}. Transfer it later from **Settings › Storage**."
    // F3 (security round): a same-network-only proof never offers the history at approval time (wording = desktop `b.ap.lanonly`, `b.mismatch.*`).
    static let apLanOnly = "It was found on the same network, not nearby over Bluetooth, so your history can’t move now. Once it’s signed in, send your history from **Settings › Storage**: the two devices confirm each other first."
    static let doneLanOnly = "It was found on the same network, so its history didn’t move now. Once it’s signed in, send your history from **Settings › Storage**: the two devices confirm each other first."
    static let mismatchTitle = "This sign-in doesn’t match the device showing it", mismatchBody = "The device that answered isn’t the one the server announced, so nothing was approved. Don’t approve it. If you didn’t expect this, change your password."
    static let tookOverTitle = "Another device took over", tookOverBody = "Another of your devices scanned this code first, so this one was set aside. Scan the code again, or finish on the other device."
    static let apBioFail = "That didn’t work, so nothing was approved. Try again."
    static let apNoGate = "To approve a device this phone needs a passcode (with Face ID or Touch ID if you use them) or a Cipherline app PIN. Set one up, then try again."
    static let doneTitle = "{device} is signed in", doneXfer = "Sending your history now. Keep using Cipherline — the progress is at the top.", doneOnly = "Its history starts now. Move older history later from **Settings › Storage**."
    static let deniedTitle = "Denied", deniedBody = "Nothing was signed in, and that code can’t be used again. If you didn’t start this sign-in, someone may have been trying to get into your account."
    static let expiredTitle = "That code expired", expiredBody = "Ask the new device for a new code, then try again."
    static let bLostTitle = "Lost touch with the new device", bLostBody = "It closed or went offline. Nothing was signed in."
    static let burnedTitle = "Too many tries", burnedBody = "For your safety that code was cancelled. Ask the new device for a new one."
    static let bioReason = "Approve “{device}” on your account"
    // C
    static let cTitle = "These devices couldn’t find each other"
    static let cBodyN = "To sign in, Cipherline checks that your devices are next to each other. It couldn’t this time, so nothing was signed in."
    static let cBodyA = "Before a new device can sign in, Cipherline checks that it’s next to you. It couldn’t find {device}, so nothing was signed in."
    static let cFix1T = "Join the same Wi‑Fi", cFix1S = "Put both devices on one network. Guest and public Wi‑Fi often keep devices apart — a home network or your phone’s hotspot works."
    static let cFix2T = "Turn Bluetooth on and come close", cFix2S = "On both devices, then keep them within arm’s reach."
    static let cTried = "Tried: Bluetooth — {ble}. Same Wi‑Fi — {lan}.", cRetry = "Try again", cRecovery = "No other device with you? Use recovery"
    /// iOS only, no spec key: iOS cannot tell a denied Local Network permission from distance (no API without Bonjour).
    static let cLanIos = "If you said no to local network access, turn it on in Settings › Cipherline."
    // D
    static let deniedBt = "Bluetooth isn’t allowed, so Cipherline is using Wi‑Fi instead."
    static let deniedBothTitle = "Cipherline can’t look for your other device", deniedBothBody = "Bluetooth and local network access are both off for Cipherline. Turn either one on in Settings, then try again."
    // E
    static let bnT = "Bringing your history over from {device}", bnS = "{done} of {total} · about {eta} min left", bnSNoEta = "{done} of {total}", bnLater = "Your chats appear when it finishes."
    static let details = "Details", detTitle = "History transfer", detFrom = "From", detRecv = "Received", detItems = "Items", detLeft = "Time left", detLeftUnknown = "Working it out…"
    static let iosKeep = "Keep Cipherline open and both devices on the same Wi‑Fi until this finishes."
    static let intT = "Waiting for {device}", intS = "Lost the connection. It picks up where it left off when both devices are back on the same Wi‑Fi."
    static let bgS = "Paused while Cipherline was closed. Picking up where it left off…"
    /// No spec key (core round 2: sealing starts at Approve, so `transferring` can sit at 0 bytes for a few seconds on a big history).
    static let sealing = "Getting your history ready…"
    static let pause = "Pause", resume = "Resume", pausedT = "Paused", pausedS = "{done} of {total}. Resume any time; it picks up where it stopped."
    /// No spec key: the other device paused it.
    static let pausedPeerT = "Paused by {device}", pausedPeerS = "It continues when {device} resumes."
    static let applying = "Adding it to your chats…"
    static let eDoneT = "Your history is here", eDoneS = "{messages} from {device}.", eDoneSChats = "{messages} in {chats} from {device}. They’re in your chat list now."
    static let partialT = "Transfer stopped", partialS = "{done} had arrived. Keep what arrived, or transfer everything later from Settings › Storage."
    static let stopT = "Stop the transfer?", stopS = "{done} has arrived. Keep what arrived, or transfer everything later from Settings › Storage."
    static let stopKeep = "Keep what arrived", stopDiscard = "Discard it", stopGoOn = "Keep going"
    static let sndT = "Sending your history to {device}", sndDone = "History sent to {device}"
    static let onlyT = "Your history is on your other devices", onlyS = "Transfer it when this device and one of them are on the same Wi‑Fi, or restore a backup.", onlyTransfer = "Transfer", onlyRestore = "Restore a backup"
    static let progressA11y = "History transfer, {pct} percent"
    // F
    static let fCard = "Move your history", fTransferT = "Transfer from another device", fTransferV = "Copies your messages and attachments straight from it, over your Wi‑Fi.", fTransferBtn = "Transfer"
    static let fPickTitle = "Transfer from which device?", fPickSub = "Pick the device that has your history. You’ll confirm on it."
    static let fPickOnline = "{platform} · online now", fPickOffline = "{platform} · last active {date}", fPickOfflineNote = "Open Cipherline on it first", fPickPhoneNote = "Open Cipherline on that phone"
    static let fPickNone = "No other signed-in device. To bring history from a backup, choose a restore option instead."
    static let fWaitTitle = "Confirm on {device}", fWaitBody = "Open Cipherline on {device} and confirm there. Keep both devices on the same Wi‑Fi. If it asks for an authenticator code, come back to Cipherline as soon as you’ve read it: iPhone pauses apps in the background."
    static let fSndTitle = "Send your history to {device}?", fSndBody = "{device} ({platform}) asked for your history. It goes straight over your Wi‑Fi, never through our servers.", fSndBodyPlain = "{device} asked for your history. It goes straight over your Wi‑Fi, never through our servers.", fSndBtn = "Send history"
    static let fNonetTitle = "{device} isn’t on the same Wi‑Fi", fNonetBody = "History moves only over a local network. Put both devices on one network — a home network or your phone’s hotspot works — then try again."
    static let fDeclinedTitle = "{device} said not now", fDeclined = "{device} said not now. Nothing was sent."
    // 2026-11-25 ("the PC said no"): declines that are not the person's (desktop nearStrings f.busy.*).
    static let fBusyTitle = "{device} is busy right now", fBusy = "It’s in the middle of another transfer or request, so it couldn’t take this one. Nothing was sent. Finish or close it on {device}, then try again."
    static let fEarlierTitle = "{device} is still showing your earlier request", fEarlier = "Nothing was sent. That version of Cipherline turns down new requests while an earlier one is open. On {device}, choose Not now on the request that’s still showing (or wait about 5 minutes), then try again."
    // Ends of a request (desktop nearStrings f.noanswer.* / f.failed.* / f.wait.slow, 2026-11-24).
    static let fWaitSlow = "Nothing yet? Check that Cipherline is open on {device} and that both are on the same Wi‑Fi. An older version of Cipherline can’t send history this way: update it on {device}, then try again."
    static let fNoanswerTitle = "{device} didn’t answer", fNoanswerBody = "Nothing was sent. Open Cipherline on {device}, keep both devices on the same Wi‑Fi, and make sure {device} has the latest version of Cipherline (older versions can’t send history this way). Then try again."
    static let fFailedTitle = "The transfer couldn’t start", fFailedBody = "Nothing was sent. Keep both devices on the same Wi‑Fi with Cipherline open, then try again."
    static let fStoppedTitle = "{device} stopped", fStoppedBody = "{device} ended the request before anything was sent. You can try again."
    static let fOtherDevice = "Pick another device"
    // The picker's own states.
    static let fPickNet = "**Same Wi‑Fi needed.** Both devices must be on the same Wi‑Fi or home network. Your history goes straight from one to the other, never through our servers."
    static let fPickError = "Couldn’t load your devices. Check your connection, then try again."
    static let fPickRestore = "Restore a backup instead"
    static let fPickToday = "today", fPickYesterday = "yesterday"
    static let fWaitSending = "Waiting for {device}…"
    // The sign-in history step (desktop s.*, 2026-11-24; "this phone" where desktop says "this device").
    static let sT = "Bring your history over?"
    static let sS = "This phone doesn’t have any messages yet. Your history is on your other devices: bring it over straight from one of them, or start fresh."
    static let sNet = "Both devices need to be on the same Wi‑Fi (or the same home network). It goes straight from one to the other, never through our servers."
    static let sGo = "Transfer history", sFresh = "Start fresh", sRestore = "Restore a backup"
    // The holder's sheet.
    static let fSndWhat = "What gets sent", fSndMsgs = "Messages", fSndAtt = "Attachments", fSndExtras = "Emojis, sounds and settings", fSndIncluded = "Included"
    static let fSndHow = "Straight to {device} over your Wi‑Fi. Never through our servers."
    static let fSndGate = "You’ll confirm with Face ID, Touch ID or your passcode."
    static let fSndSizing = "Working out what to send…"
    // Ends after the transfer began (banners).
    static let spaceT = "Not enough space on this phone", spaceS = "Your history needs about {size}. Free up some space, then transfer it again from Settings › Storage.", spaceSNoSize = "Free up some space, then transfer your history again from Settings › Storage."
    static let lostT = "Transfer stopped", lostS = "The connection to {device} was lost before anything was added. Transfer it again from Settings › Storage."
    static let transferAgain = "Transfer again"
    /// xfer-bg: the request ended because the app was closed (not because you switched apps: that is fine now).
    static let interruptedS = "Cipherline was closed on this phone before your history from {device} arrived. Transfer it again; you can switch apps while it runs."
}
