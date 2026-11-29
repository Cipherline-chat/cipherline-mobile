package chat.cipherline.nativeapp.ui.onboarding

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.popIn
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * Signup attribution (desktop utils/signupAttribution.ts): a friend's referral link
 * (`cipherline.chat/ref/<code>`, `cipherline://ref/<code>`) or a server invite
 * (`/invite/<code>`) is remembered in the core's encrypted settings until it is USED — a
 * referral until signup finishes (or the person removes it), an invite until the person joins
 * or declines the prompt. 14-day TTL. Nothing is matched by IP or fingerprint.
 */
object Attribution {
    /** Bumped whenever a pending code changes, so open screens re-read it. */
    val changed = MutableStateFlow(0)

    fun pendingReferral(): String? = runCatching { Core.engine.pendingAttribution("ref") }.getOrNull()
    fun pendingInvite(): String? = runCatching { Core.engine.pendingAttribution("invite") }.getOrNull()

    fun setReferral(code: String): Boolean = runCatching { Core.engine.setPendingAttribution("ref", code) }.getOrDefault(false).also { if (it) changed.value++ }
    fun setInvite(code: String): Boolean = runCatching { Core.engine.setPendingAttribution("invite", code) }.getOrDefault(false).also { if (it) changed.value++ }
    fun clearReferral() { runCatching { Core.engine.clearPendingAttribution("ref") }; changed.value++ }
    fun clearInvite() { runCatching { Core.engine.clearPendingAttribution("invite") }; changed.value++ }

    /**
     * A VIEW intent's link. Referral → carried (the sign-up form opens with it). Invite while
     * signed in → the invite sheet now; signed out → carried until the account is ready.
     * Returns true when the link was ours.
     */
    fun fromLink(url: String, signedIn: Boolean, showInvite: (String) -> Unit): Boolean {
        val a = uniffi.cl_ffi.parseAttribution(url) ?: return false
        when (a.kind) {
            // Desktop only reads a referral on the sign-up screen: someone already signed in has nothing to apply it to,
            // and a stored code would sit there (kept across account switches) until the next sign-up used it by surprise.
            "ref" -> if (!signedIn) setReferral(a.code)
            "invite" -> if (signedIn) showInvite(a.code) else setInvite(a.code)
        }
        return true
    }

    fun isReferralLink(url: String): Boolean = uniffi.cl_ffi.parseAttribution(url)?.kind == "ref"

    /**
     * May the first-launch "paste the link you came from" offer show? Only once per install, and
     * only when the clipboard says it holds text — read from the clip's DESCRIPTION, which does
     * not touch the content (no "pasted from your clipboard" notice). The content itself is read
     * only when the person taps Paste.
     */
    fun clipboardOfferEligible(context: Context): Boolean {
        val cm = context.getSystemService(ClipboardManager::class.java) ?: return false
        val d = runCatching { cm.primaryClipDescription }.getOrNull() ?: return false
        val texty = d.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) || d.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST) || d.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)
        if (!texty) return false
        return runCatching { Core.engine.takeClipboardCheck() }.getOrDefault(false)
    }

    /** The person tapped Paste: read the clipboard now and parse it. */
    fun pasteFromClipboard(context: Context): uniffi.cl_ffi.AttributionFfi? {
        val cm = context.getSystemService(ClipboardManager::class.java) ?: return null
        val text = runCatching { cm.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() }.getOrNull() ?: return null
        return fromText(text)
    }

    /** The text itself, or the one Cipherline link inside it ("Join me: https://cipherline.chat/ref/…"). */
    fun fromText(text: String): uniffi.cl_ffi.AttributionFfi? {
        uniffi.cl_ffi.parseAttribution(text)?.let { return it }
        val found = text.split(Regex("\\s+")).mapNotNull { uniffi.cl_ffi.parseAttribution(it.trim('(', ')', '<', '>', '"', '\'', ',', '.')) }.distinct()
        return found.singleOrNull()
    }
}

/** Splits `Name#1234`. */
fun splitTag(tag: String): Pair<String, Int?> {
    val i = tag.lastIndexOf('#')
    if (i <= 0) return tag to null
    return tag.substring(0, i) to tag.substring(i + 1).toIntOrNull()
}

fun formatTag(username: String, discriminator: Int?): String = if (discriminator == null) username else "%s#%04d".format(username, discriminator)

/**
 * "Use your friend's invite link?" — the first-launch offer. Unlike desktop (whose main process
 * peeks the clipboard), the phone never reads it until the person taps Paste.
 */
@Composable
fun ClipboardOfferCard(onPaste: () -> Unit, onDismiss: () -> Unit, note: String?) {
    Row(
        Modifier.fillMaxWidth().popIn(0.94f)
            .background(Cl.Colors.lume.copy(alpha = 0.07f), RoundedCornerShape(14.dp))
            .border(1.dp, Cl.Colors.lume.copy(alpha = 0.28f), RoundedCornerShape(14.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(ClIcons.Link, 16.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 2.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText("Came from a friend’s link?", Cl.Roles.bodyStrong)
            ClText("If you copied a Cipherline invite or referral link to get here, paste it and we’ll use it for you. We only look at your clipboard when you tap Paste.", Cl.Roles.caption, ClTone.Secondary)
            if (note != null) ClText(note, Cl.Roles.fieldNote, ClTone.Careful, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top = 6.dp)) {
                ClButton("Paste link", onPaste, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                ClButton("Not now", onDismiss, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            }
        }
    }
}

/**
 * Desktop ReferralAppliedCard: "Invited by Sam#1234" — the initial, not a picture (avatars are
 * encrypted for contacts; this is a stranger), and the plain consent line that the referrer
 * will be told. Remove = the code is not sent.
 */
@Composable
fun ReferralAppliedCard(referrerTag: String, onRemove: (() -> Unit)?, enabled: Boolean = true, bonusDays: Int = 7) {
    val name = splitTag(referrerTag).first
    Row(
        Modifier.fillMaxWidth().popIn(0.94f)
            .background(Cl.Colors.lume.copy(alpha = 0.08f), RoundedCornerShape(14.dp))
            .border(1.dp, Cl.Colors.lume.copy(alpha = 0.32f), RoundedCornerShape(14.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box {
            Box(Modifier.size(38.dp).background(Cl.Colors.lume.copy(alpha = 0.16f), RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
                ClText(name.take(1).uppercase(), Cl.Roles.title, ClTone.Accent)
            }
            Box(
                Modifier.align(Alignment.BottomEnd).offset(5.dp, 5.dp).size(18.dp).background(Cl.Colors.lume, CircleShape).border(2.dp, Cl.Colors.abyss, CircleShape).popIn(0.2f),
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.Check, 11.dp, Cl.Colors.onLume, strokeWidth = 3.4f) }
        }
        Column(Modifier.weight(1f)) {
            ClText("Invited by", Cl.Roles.caption, ClTone.Secondary)
            ClText(referrerTag, Cl.Roles.bodyStrong, ClTone.Accent)
            ClText("Referral applied: +$bonusDays free days for you both. They’ll see that you joined with their link.", Cl.Roles.caption, ClTone.Secondary)
        }
        if (onRemove != null) ClButton("Remove", onRemove, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, enabled = enabled)
    }
}

/** A calm teal info banner (desktop InfoBanner). */
@Composable
fun InfoBanner(text: String) {
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.lume.copy(alpha = 0.07f), RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.22f), RoundedCornerShape(12.dp)).padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ClIcon(ClIcons.Info, 15.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 2.dp))
        ClText(text, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.weight(1f))
    }
}
