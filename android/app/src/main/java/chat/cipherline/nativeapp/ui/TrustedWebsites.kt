package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone

/**
 * Desktop Settings → Privacy (external-link-warning, TrustedWebsitesSettings.tsx): how links leave Cipherline.
 *   "Opening links": "Warn before opening links" (default on) and, under it, "Still warn about suspicious links" (default on;
 *   only matters when the first is off). Both off = never warn.
 *   "Trusted websites": the sites whose links open without the check. A search (Unicode or punycode), a count, a bounded list
 *   that scrolls, Remove per site and "Remove all" behind an in-place confirm. Per account, in the encrypted database.
 */
@Composable
internal fun LinkWarningCards() {
    var prefs by remember { mutableStateOf(runCatching { Core.engine.linkWarningPrefs() }.getOrDefault(listOf(true, true))) }
    val warn = prefs.getOrElse(0) { true }; val sus = prefs.getOrElse(1) { true }
    fun save(w: Boolean, s: Boolean) { runCatching { Core.engine.setLinkWarningPrefs(w, s) }; prefs = listOf(w, s) }
    SdCard("Opening links") {
        SdRow("Warn before opening links", info = "Ask “You’re leaving Cipherline?” before a link to a site you haven’t trusted opens in your browser.",
            icon = ClIcons.External, tone = if (warn) SdTone.Lume else SdTone.Dim, first = true, control = { ClToggle(warn, { save(it, sus) }) })
        SdRow("Still warn about suspicious links", info = "Link text naming a different site, look-alike addresses and a user name before the @ are how phishing links hide where they really go.",
            note = if (warn) "Only applies when “Warn before opening links” is off." else "Recommended", noteTone = if (warn) SdTone.Dim else SdTone.Lume,
            icon = ClIcons.ShieldAlert, tone = if (!warn && sus) SdTone.Lume else SdTone.Dim, enabled = !warn, control = { ClToggle(sus, { save(warn, it) }, enabled = !warn) })
    }
    TrustedWebsitesCard()
}

private fun plural(n: Int) = "$n trusted website${if (n == 1) "" else "s"}"

@Composable
private fun TrustedWebsitesCard() {
    var version by remember { mutableIntStateOf(0) }
    var query by remember { mutableStateOf("") }
    var confirmAll by remember { mutableStateOf(false) }
    val total = remember(version) { runCatching { Core.engine.trustedLinkDomainCount().toInt() }.getOrDefault(0) }
    val shown = remember(version, query) { runCatching { Core.engine.trustedLinkDomains(query) }.getOrDefault(emptyList()) }
    SdCard("Trusted websites", info = "Links to these sites open without the “You’re leaving Cipherline” check. Each one includes its subdomains. cipherline.chat is always trusted. A link whose text names a different site still asks first.") {
        Column(Modifier.fillMaxWidth().padding(vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (total == 0) {
                ClText("No trusted websites yet. Tick “Always trust links to …” when you open a link to add one.", Cl.Roles.caption, ClTone.Secondary)
                return@Column
            }
            ClSearchField(query, { query = it }, "Search trusted websites", Modifier.fillMaxWidth(), clearable = true)
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText(if (query.isNotBlank()) "${shown.size} of ${plural(total)}" else plural(total), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                if (!confirmAll) ClButton("Remove all", { confirmAll = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, contentDescription = "Remove all trusted websites")
            }
            if (confirmAll) Column(Modifier.fillMaxWidth().background(Cl.Colors.sink, RoundedCornerShape(10.dp)).padding(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Remove all ${plural(total)}? Links to them will ask before opening again.", Cl.Roles.body, ClTone.Body)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Cancel", { confirmAll = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    ClButton("Remove all", { runCatching { Core.engine.untrustAllLinkDomains() }; confirmAll = false; query = ""; version++ }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                }
            }
            // A long list scrolls inside a bounded height (the settings page keeps its own scroll).
            Column(Modifier.fillMaxWidth().heightIn(max = 360.dp).verticalScroll(rememberScrollState())) {
                if (shown.isEmpty()) ClText("No trusted websites match “${query.trim()}”.", Cl.Roles.caption, ClTone.Secondary)
                shown.forEachIndexed { i, d ->
                    SdRow(d.shown, icon = ClIcons.Link, first = i == 0,
                        value = (if (d.exactOnly) "This exact address" else "And its subdomains") + (d.raw?.let { " · $it" } ?: ""), stacked = false,
                        control = { ClButton("Remove", { runCatching { Core.engine.untrustLinkDomain(d.domain) }; version++ }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Close, contentDescription = "Remove ${d.shown} from trusted websites") })
                }
            }
        }
    }
}
