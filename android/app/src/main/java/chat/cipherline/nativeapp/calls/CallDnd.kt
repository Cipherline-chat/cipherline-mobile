package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.Core

/**
 * Owner rule, 2026-11-25: "DND mode should never have any call sound for desktop and phone."
 *
 * While the user's own status is Do Not Disturb (or the explicit manual DND switch is on), the phone makes NO call sound:
 * no incoming ring, no ringback, no join / leave / end / moved / prompt / screenshare / viewer / annotation cues, no
 * mute / camera / deafen toggles, no entrance sounds, and the incoming-call and missed-call notifications arrive silent
 * with no vibration. The call still shows (full-screen intent, Answer / Decline, banner): only the audio is withheld.
 *
 * The automatic in-call / screenshare / away rules are NOT part of this: they hold while a call is live and would silence
 * the call's own cues. Desktop twin: `notificationSounds.ts` `isCallSoundSilencedByDnd`.
 *
 * Fails OPEN (not DND) when the status cannot be read, e.g. the core is not open yet: there is nothing else to go on.
 */
internal object CallDnd {
    /** Test seam: the user's own status string (`online` / `away` / `dnd` / `offline`) or null when unreadable. */
    @Volatile internal var statusProvider: () -> String? = { runCatching { Core.engine.ownStatusCached().status }.getOrNull() }
    /** Test seam: `notif.dnd_manual`. */
    @Volatile internal var manualProvider: () -> Boolean = { MainSafeSettings.get("notif.dnd_manual") == "true" }

    /** The pure rule. */
    fun isDnd(status: String?, manual: Boolean): Boolean = status == "dnd" || manual

    /** Read at play time, never cached: a status flip is honoured by the very next cue. */
    fun active(): Boolean = runCatching { isDnd(statusProvider(), manualProvider()) }.getOrDefault(false)

    /** Android channel that carries a call notification: the silent one under DND, else the user's "Calls" channel. */
    const val CHANNEL_SILENT = "calls_silent"
    fun callChannel(dnd: Boolean, normal: String): String = if (dnd) CHANNEL_SILENT else normal
}
