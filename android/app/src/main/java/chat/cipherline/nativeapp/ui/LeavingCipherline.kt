package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonRow
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.cl_ffi.LeaveLinkFfi

/**
 * Desktop "You're leaving Cipherline" (external-link-warning, LeavingCipherlineDialog.tsx): the one sheet every untrusted
 * CONTENT link goes through (message text, masked links, embeds, profiles, presence). The model comes from the core
 * (`leave_link_check`, the desktop logic ported and checked against vectors from its own TypeScript): the full destination with
 * the registrable domain in bold, an international address shown raw when it could imitate another site, a masked link's
 * mismatch in words, and "Always trust links to <site>" (per account; Settings → Privacy → Trusted websites).
 *
 * Visit opens ONLY the request this sheet shows (its validated `href`), and only on the person's own press of it.
 */
object LeavingCipherline {
    /** The pending request (newest tap wins). */
    val pending = MutableStateFlow<LeaveLinkFfi?>(null)
}

/** Hand the validated `href` to the system: a browser for https, the email app for mailto. */
internal fun sendToShell(context: android.content.Context, href: String) {
    val u = runCatching { android.net.Uri.parse(href) }.getOrNull() ?: return
    val i = if (u.scheme == "mailto") android.content.Intent(android.content.Intent.ACTION_SENDTO, u)
        else android.content.Intent(android.content.Intent.ACTION_VIEW, u).addCategory(android.content.Intent.CATEGORY_BROWSABLE)
    runCatching { context.startActivity(i) }.onFailure {
        android.widget.Toast.makeText(context, if (u.scheme == "mailto") "No email app to open this with." else "No browser to open this with.", android.widget.Toast.LENGTH_SHORT).show()
    }
}

@Composable
fun LeavingCipherlineHost() {
    val req by LeavingCipherline.pending.collectAsState()
    val m = req ?: return
    val context = LocalContext.current
    var trust by remember(m) { mutableStateOf(false) }
    val warn = m.mismatchSays != null || m.spoof != null
    val mail = m.kind == "mailto"
    val offerTrust = m.trustDomain != null && m.trustDomainShown != null
    val bold = SpanStyle(fontWeight = FontWeight.Bold, color = Cl.Colors.text)
    @Composable fun Callout(text: androidx.compose.ui.text.AnnotatedString) = Row(
        Modifier.fillMaxWidth().background(Cl.Semantic.careful.copy(alpha = 0.10f), RoundedCornerShape(10.dp)).padding(horizontal = 10.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ClIcon(ClIcons.Warning, 14.dp, Cl.Semantic.careful, modifier = Modifier.padding(top = 2.dp))
        Text(text, style = Cl.Roles.caption, color = Cl.Colors.text)
    }
    @Composable fun Note(text: String) = ClText(text, Cl.Roles.caption, ClTone.Secondary)
    val urlBox = Modifier.fillMaxWidth().background(Cl.Colors.sink, RoundedCornerShape(9.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(9.dp)).padding(horizontal = 10.dp, vertical = 8.dp)
    val mono = Cl.Roles.mono.copy(fontSize = 12.5.sp, lineHeight = 18.sp)
    fun spoofText(v: String) = if (v == "invalid") "This address is written in a form that can’t be read normally, so it is shown exactly as your browser will use it."
        else "This address uses international letters that can imitate another site’s name, so it is shown in its raw form, the way your browser will use it."
    ClSheet(onDismiss = { LeavingCipherline.pending.value = null }) { closer ->
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(if (warn) ClIcons.Warning else ClIcons.External, 18.dp, if (warn) Cl.Semantic.careful else Cl.Colors.muted)
                ClText(if (mail) "Open your email app?" else "You’re leaving Cipherline", Cl.Roles.modalTitle)
            }
            val says = m.mismatchSays; val goes = m.mismatchGoesTo
            if (says != null && goes != null) Callout(buildAnnotatedString {
                append("The link text says "); withStyle(bold) { append(says) }; append(" but it goes to "); withStyle(bold) { append(goes) }; append(".")
            })
            if (!mail) {
                ClText("This link opens in your browser. Check it goes where you expect:", Cl.Roles.body, ClTone.Secondary)
                // The destination: dim scheme, the user name (a warning colour), the host with the site in bold, dim rest.
                Text(buildAnnotatedString {
                    withStyle(SpanStyle(color = Cl.Colors.muted)) { append(m.scheme) }
                    if (m.userinfo.isNotEmpty()) withStyle(SpanStyle(color = Cl.Semantic.careful)) { append(m.userinfo + "@") }
                    append(m.subdomain); withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(m.site) }; append(m.port)
                    withStyle(SpanStyle(color = Cl.Colors.muted)) { append(m.rest) }
                }, style = mono, color = Cl.Colors.text, modifier = urlBox.semantics { contentDescription = "Destination: ${m.href}" })
                m.idnRaw?.let { raw -> Text(buildAnnotatedString { append("International address. Raw form: "); withStyle(SpanStyle(fontFamily = mono.fontFamily)) { append(raw) } }, style = Cl.Roles.caption, color = Cl.Colors.muted) }
                m.spoof?.let { Callout(buildAnnotatedString { append(spoofText(it)) }) }
                if (m.userinfo.isNotEmpty()) Callout(buildAnnotatedString { append("The part before the @ is a user name, not the site. This link goes to "); withStyle(bold) { append(m.site) }; append(".") })
            } else {
                Text(buildAnnotatedString {
                    if (m.recipients.isEmpty()) append("Open your email app with a new message? It doesn’t say who it’s to.")
                    else { append("Open your email app to write to "); m.recipients.forEachIndexed { i, r -> if (i > 0) append(", "); withStyle(bold) { append(r) } }; append("?") }
                }, style = Cl.Roles.body, color = Cl.Colors.muted)
                Text(m.href, style = mono, color = Cl.Colors.muted, modifier = urlBox.semantics { contentDescription = "Link: ${m.href}" })
                if (m.prefills) Note("It also fills in a subject or message. Read it before you send.")
                m.spoof?.let { Callout(buildAnnotatedString { append(spoofText(it)) }) }
            }
            if (offerTrust) Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ClCheckbox(trust, { trust = it })
                    Text(buildAnnotatedString { append(if (mail) "Always trust email links to " else "Always trust links to "); withStyle(bold) { append(m.trustDomainShown!!) } },
                        style = Cl.Roles.body, color = Cl.Colors.text, modifier = Modifier.weight(1f))
                }
                Note((if (m.trustExactOnly) "Only this exact address. " else if (mail) "Includes its subdomains. " else "Includes its subdomains, like www.${m.trustDomainShown}. ") + "Remove it any time in Settings → Privacy.")
            }
            ClButtonRow {
                ClButton("Cancel", { closer.close() }, variant = ClButtonVariant.Ghost)
                ClButton(if (mail) "Open email app" else if (warn) "Visit anyway" else "Visit site", {
                    // Only the request this sheet shows; the trust box is stored first (when it was offered and ticked).
                    val href = m.href; val d = m.trustDomain
                    closer.close {
                        if (LeavingCipherline.pending.value == m) LeavingCipherline.pending.value = null
                        if (offerTrust && trust && d != null) runCatching { Core.engine.trustLinkDomain(d) }
                        sendToShell(context, href)
                    }
                }, variant = if (warn) ClButtonVariant.Danger else ClButtonVariant.Primary)
            }
        }
    }
}
