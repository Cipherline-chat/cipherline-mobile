import Foundation

/// Owner rule, 2026-11-25: "DND mode should never have any call sound for desktop and phone."
///
/// While the user's own status is Do Not Disturb (or the manual DND switch is on) the phone makes NO call sound: no in-app ring or
/// ringback, no join / leave / end / moved / prompt / screenshare / viewer / annotation cues, no mute / camera / deafen toggles, no
/// entrance sounds, and the CallKit ring plays a SILENT ringtone. The call still shows (CallKit screen, in-app banner).
/// Foundation only so the logic tests can compile it. Android twin: `CallDnd` in calls/CallDnd.kt; desktop: `isCallSoundSilencedByDnd`.
///
/// The automatic in-call / screenshare / away rules are not part of this: they hold while a call is live and would silence its own cues.
enum CallDnd {
    /// The pure rule.
    static func isDnd(status: String?, manual: Bool) -> Bool { status == "dnd" || manual }

    /// Bundled 1 s of silence (Sounds/cl_silence.wav). CallKit's `ringtoneSound = nil` means the SYSTEM ringtone, so silence needs a file.
    static let silentRingtone = "cl_silence.wav"
    static let normalRingtone = "cl_call_sound.wav"

    /// The `CXProviderConfiguration.ringtoneSound` to use. [flag] is `DndFlag.value` (readable without the database).
    static func ringtone(flag: Bool?, normalAvailable: Bool, silentAvailable: Bool) -> String? {
        if flag == true, silentAvailable { return silentRingtone }
        return normalAvailable ? normalRingtone : nil
    }
}

/// "Is the user on Do Not Disturb", readable without the database: a CallKit report must happen in the same run loop as the VoIP
/// push, and the encrypted store may not be open (same reason as `SignedInFlag`). Written whenever the app knows (own status changes,
/// app backgrounds); nil = never written, which counts as not DND (ring).
enum DndFlag {
    private static let key = "cl.dnd.active"
    static var value: Bool? { UserDefaults.standard.object(forKey: key) as? Bool }
    static func set(_ v: Bool) { UserDefaults.standard.set(v, forKey: key) }
}
