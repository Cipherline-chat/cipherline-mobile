package chat.cipherline.nativeapp.ui

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheetIf
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * ACC-098 / SOC-103 — desktop's "What's new in X" dialog (`WhatsNewHost`, `utils/whatsNew.ts`).
 * Notes are baked into the APK (`assets/whats-new.json`, one entry per version, written at release
 * time like desktop's CHANGELOG `### What's new`), so it works offline. Shown on the first launch
 * after an update, never twice, never on a fresh install; Settings -> Advanced -> About re-opens it.
 */
object WhatsNew {
    class Notes(val version: String, val date: String?, val items: List<String>)

    sealed interface Decision { data object None : Decision; data object Record : Decision; class Show(val notes: Notes) : Decision }

    private val VERSION = Regex("""^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$""")

    /** semver-ish order (-1, 0, 1) or null when either side is not a version. Pre-releases rank below their release. */
    fun compare(a: String, b: String): Int? {
        val x = VERSION.matchEntire(a) ?: return null
        val y = VERSION.matchEntire(b) ?: return null
        for (i in 1..3) { val d = x.groupValues[i].toInt() - y.groupValues[i].toInt(); if (d != 0) return if (d < 0) -1 else 1 }
        val pa = x.groupValues[4]; val pb = y.groupValues[4]
        if (pa.isEmpty() && pb.isEmpty()) return 0
        if (pa.isEmpty()) return 1
        if (pb.isEmpty()) return -1
        val ia = pa.split('.'); val ib = pb.split('.')
        for (i in 0 until maxOf(ia.size, ib.size)) {
            if (i >= ia.size) return -1
            if (i >= ib.size) return 1
            val na = ia[i].all { it.isDigit() }; val nb = ib[i].all { it.isDigit() }
            if (na && nb) { val d = ia[i].toLong().compareTo(ib[i].toLong()); if (d != 0) return if (d < 0) -1 else 1 }
            else if (na != nb) return if (na) -1 else 1
            else if (ia[i] != ib[i]) return if (ia[i] < ib[i]) -1 else 1
        }
        return 0
    }

    /** Desktop `decideWhatsNew`: first install records silently, same/older version records silently, a newer one with notes shows. */
    fun decide(current: String, lastSeen: String?, releases: Map<String, Notes>): Decision {
        if (!VERSION.matches(current)) return Decision.None
        if (lastSeen == null || !VERSION.matches(lastSeen)) return Decision.Record
        if (lastSeen == current) return Decision.None
        // The launch renumbering (1.0.x test builds -> 0.1.x) ranks as a downgrade but is an update: cross it as newer.
        val renumbered = lastSeen.startsWith("1.") && Regex("""^0\.[1-9]""").containsMatchIn(current)
        val order = compare(current, lastSeen)
        if (!renumbered && (order == null || order <= 0)) return Decision.Record
        val notes = releases[current]
        return if (notes != null && notes.items.isNotEmpty()) Decision.Show(notes) else Decision.Record
    }

    fun parse(json: String): Map<String, Notes> {
        val r = JSONObject(json).optJSONObject("releases") ?: return emptyMap()
        return r.keys().asSequence().associateWith { v ->
            val o = r.getJSONObject(v)
            Notes(v, o.optString("date").takeIf { it.isNotBlank() }, o.optJSONArray("items")?.let { a -> (0 until a.length()).map { a.getString(it) } }.orEmpty())
        }
    }

    fun load(context: Context): Map<String, Notes> =
        runCatching { parse(context.assets.open("whats-new.json").bufferedReader().use { it.readText() }) }.getOrDefault(emptyMap())

    /** Settings -> About "What's new": open on demand. */
    var onDemand by mutableStateOf(false)

    /** "**bold** rest" -> (bold, rest). */
    internal fun split(item: String): Pair<String?, String> {
        val m = Regex("""^\*\*(.+?)\*\*\s*(.*)$""").find(item) ?: return null to item
        return m.groupValues[1] to m.groupValues[2]
    }
}

private fun seenKey(uid: String) = "whats_new_seen_$uid"

/** Hosted once at the app root (GateOverlays). */
@Composable
internal fun WhatsNewHost() {
    val context = LocalContext.current
    val uid = remember { runCatching { Core.me }.getOrNull() }
    val current = remember { chat.cipherline.nativeapp.BuildConfig.VERSION_NAME }
    val releases = remember { WhatsNew.load(context) }
    var auto by remember { mutableStateOf<WhatsNew.Notes?>(null) }
    LaunchedEffect(uid) {
        if (uid == null) return@LaunchedEffect
        val seen = withContext(Dispatchers.IO) { Core.engine.setting(seenKey(uid)) }
        when (val d = WhatsNew.decide(current, seen, releases)) {
            WhatsNew.Decision.None -> {}
            // Recorded when the dialog opens (not when it closes): a crash or quit can never show it twice.
            WhatsNew.Decision.Record -> withContext(Dispatchers.IO) { runCatching { Core.engine.setSetting(seenKey(uid), current) } }
            is WhatsNew.Decision.Show -> { withContext(Dispatchers.IO) { runCatching { Core.engine.setSetting(seenKey(uid), current) } }; auto = d.notes }
        }
    }
    val shown = auto ?: if (WhatsNew.onDemand) releases[current] ?: WhatsNew.Notes(current, null, emptyList()) else null
    ClSheetIf(shown != null, onDismiss = { auto = null; WhatsNew.onDemand = false }) { closer ->
        val n = shown ?: return@ClSheetIf
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(ClIcons.Star, 22.dp, Cl.Colors.glow)
                Column {
                    ClText("What’s new in ${n.version}", Cl.Roles.modalTitle)
                    n.date?.let { ClText("Released $it", Cl.Roles.caption, ClTone.Tertiary) }
                }
            }
            Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (n.items.isEmpty()) ClText("The notes for this version are in the full history.", Cl.Roles.body, ClTone.Secondary)
                for (item in n.items) {
                    val (head, rest) = WhatsNew.split(item)
                    Column {
                        if (head != null) ClText(head, Cl.Roles.rowTitle)
                        if (rest.isNotBlank()) ClText(rest, Cl.Roles.body, ClTone.Secondary)
                    }
                }
            }
            chat.cipherline.nativeapp.design.ClButtonRow {
                ClButton("Full history", { runCatching { context.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse("https://cipherline.chat/changelog")).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)) } }, variant = ClButtonVariant.Ghost, icon = ClIcons.External)
                ClButton("Got it", { closer.close() })
            }
        }
    }
}
