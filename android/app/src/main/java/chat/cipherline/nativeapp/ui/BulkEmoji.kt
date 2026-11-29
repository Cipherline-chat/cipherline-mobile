package chat.cipherline.nativeapp.ui

import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Bulk emoji upload (server emojis and My Emojis). Each picture goes through the SAME single-upload rules as before
 * (`prepare` = the existing validation / processing, `commit` = the existing upload); this adds the batch: names defaulted from
 * the file names and kept unique (core `bulk_emoji_name`), a plan against the remaining slots (`bulk_emoji_plan`, done by the
 * caller before opening), one picture at a time with its own status, a throttled item waiting its turn (`bulk_emoji_retry_delay_ms`),
 * a full server stopping the batch, and any other failure staying on its own row.
 */
private sealed interface RowState {
    data object Checking : RowState
    data object Ready : RowState
    data object Uploading : RowState
    data class Waiting(val seconds: Int) : RowState
    data object Done : RowState
    data class Failed(val why: String, val retryable: Boolean) : RowState
    data class Skipped(val why: String) : RowState
}

private class BulkRow(val uri: Uri, val file: String, initialName: String) {
    var name by mutableStateOf(initialName)
    var state by mutableStateOf<RowState>(RowState.Checking)
    var bytes by mutableStateOf<ByteArray?>(null)
}

internal fun fileNameOf(context: android.content.Context, uri: Uri): String =
    runCatching { context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null } }.getOrNull()
        ?: uri.lastPathSegment?.substringAfterLast('/') ?: "emoji"

@Composable
internal fun BulkEmojiDialog(
    uris: List<Uri>,
    existingNames: List<String>,
    sanitize: (String) -> String,
    prepare: suspend (Uri) -> Result<ByteArray>,
    commit: suspend (name: String, bytes: ByteArray) -> Unit,
    errorText: (Throwable) -> String,
    onClose: (added: Int) -> Unit,
    /** What the pictures become ("emoji" or "sticker"): the title and the button say it. */
    noun: String = "emoji",
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val rows = remember(uris) {
        val taken = existingNames.toMutableList()
        uris.map { u ->
            val f = fileNameOf(context, u)
            val n = uniffi.cl_ffi.bulkEmojiName(f, taken); taken += n
            BulkRow(u, f, n)
        }
    }
    var running by remember { mutableStateOf(false) }
    var job by remember { mutableStateOf<Job?>(null) }
    var added by remember { mutableStateOf(0) }
    var started by remember { mutableStateOf(false) }

    // Check every picture up front (type, size, processing): a bad one says so before anything is uploaded.
    LaunchedEffect(rows) {
        for (r in rows) {
            prepare(r.uri).onSuccess { r.bytes = it; r.state = RowState.Ready }.onFailure { r.state = RowState.Failed(errorText(it), retryable = false) }
        }
    }

    fun nameProblem(r: BulkRow): String? {
        if (r.state !is RowState.Ready && r.state !is RowState.Failed) return null
        if (r.state is RowState.Failed && !(r.state as RowState.Failed).retryable) return null
        if (r.name.length !in 2..32) return "2 to 32 characters: lowercase letters, numbers and underscores."
        if (r.name in existingNames) return "Already used here."
        if (rows.any { it !== r && it.name == r.name && (it.state is RowState.Ready || it.state is RowState.Done || it.state is RowState.Uploading) }) return "Two pictures have this name."
        return null
    }
    val toSend = rows.filter { it.state is RowState.Ready || (it.state as? RowState.Failed)?.retryable == true }
    val anyNameProblem = toSend.any { nameProblem(it) != null }
    val checking = rows.any { it.state is RowState.Checking }
    val failedRetryable = rows.count { (it.state as? RowState.Failed)?.retryable == true }
    val finished = started && !running

    fun start() {
        started = true; running = true
        job = scope.launch {
            var stopWhy: String? = null
            for (r in rows.filter { it.state is RowState.Ready || (it.state as? RowState.Failed)?.retryable == true }) {
                val why = stopWhy
                if (why != null) { r.state = RowState.Skipped(why); continue }
                val bytes = r.bytes ?: continue
                r.state = RowState.Uploading
                var attempt = 0
                while (true) {
                    val res = runCatching { withContext(Dispatchers.IO) { commit(r.name, bytes) } }
                    if (res.isSuccess) { r.state = RowState.Done; added++; break }
                    if (res.exceptionOrNull() is kotlinx.coroutines.CancellationException) { r.state = RowState.Ready; throw res.exceptionOrNull()!! }
                    val msg = errorText(res.exceptionOrNull()!!)
                    when (uniffi.cl_ffi.bulkEmojiFailureKind(msg)) {
                        "rate_limited" -> {
                            val ms = uniffi.cl_ffi.bulkEmojiRetryDelayMs(attempt++.toUInt())
                            if (ms == null) { r.state = RowState.Failed("The server is busy right now. Try this one again in a minute.", retryable = true); break }
                            var left = ((ms.toLong() + 999) / 1000).toInt()
                            while (left > 0) { r.state = RowState.Waiting(left); delay(1000); left-- }
                            r.state = RowState.Uploading
                        }
                        "server_full" -> { r.state = RowState.Failed(msg, retryable = false); stopWhy = msg; break }
                        else -> { r.state = RowState.Failed(msg, retryable = false); break }
                    }
                }
            }
            running = false
        }
    }

    Dialog(onDismissRequest = { if (!running) onClose(added) }) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(if (finished) "${noun.replaceFirstChar { it.uppercase() }}s added" else if (rows.size == 1) "Add ${if (noun == "emoji") "an" else "a"} $noun" else "Add ${rows.size} ${noun}s", Cl.Roles.modalTitle)
            val summary = when {
                finished -> "Added $added of ${rows.size}." + if (rows.any { it.state is RowState.Failed || it.state is RowState.Skipped }) " Check the ones marked below." else ""
                running -> "Adding $added of ${rows.size}…"
                checking -> "Checking your pictures…"
                else -> "Rename any of them first. Each picture is checked on its own, so one that doesn’t work won’t stop the rest."
            }
            ClText(summary, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            Column(Modifier.heightIn(max = 380.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (r in rows) BulkRowView(r, editable = !running && !finished && (r.state is RowState.Ready), problem = nameProblem(r), sanitize = sanitize)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                when {
                    running -> ClButton("Stop", { job?.cancel(); running = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    finished -> {
                        if (failedRetryable > 0) ClButton("Retry $failedRetryable", { start() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !anyNameProblem)
                        ClButton("Done", { onClose(added) }, size = ClButtonSize.Sm)
                    }
                    else -> {
                        ClButton("Cancel", { onClose(0) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        ClButton("Add ${toSend.size} $noun${if (toSend.size == 1) "" else "s"}", { start() }, size = ClButtonSize.Sm, enabled = toSend.isNotEmpty() && !checking && !anyNameProblem)
                    }
                }
            }
        }
    }
}

@Composable
private fun BulkRowView(r: BulkRow, editable: Boolean, problem: String?, sanitize: (String) -> String) {
    val bmp = remember(r.bytes) { r.bytes?.let { b -> runCatching { chat.cipherline.nativeapp.core.ImageGuard.decode(b, 2048)?.asImageBitmap() }.getOrNull() } }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.size(40.dp).background(Cl.Colors.surface, RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) {
            if (bmp != null) androidx.compose.foundation.Image(bmp, null, Modifier.size(40.dp), contentScale = androidx.compose.ui.layout.ContentScale.Crop)
            else ClIcon(ClIcons.Smile, 20.dp, Cl.Colors.faint)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (editable) ClInput(r.name, { r.name = sanitize(it) }, error = problem)
            else ClText(":${r.name}:", Cl.Roles.rowTitle, maxLines = 1)
            val (text, tone) = when (val s = r.state) {
                RowState.Checking -> "Checking…" to ClTone.Tertiary
                RowState.Ready -> (if (editable) null else "Ready") to ClTone.Tertiary
                RowState.Uploading -> "Uploading…" to ClTone.Secondary
                is RowState.Waiting -> "The server asked us to slow down. Trying again in ${s.seconds}s…" to ClTone.Secondary
                RowState.Done -> "Added" to ClTone.Accent
                is RowState.Failed -> s.why to ClTone.Careful
                is RowState.Skipped -> "Not added. ${s.why}" to ClTone.Careful
            }
            if (text != null) ClText(text, Cl.Roles.caption, tone)
        }
    }
}


/**
 * The emoji picker's "Add" tile (desktop's picker has one for My Emojis; the server one is the owner's addition, shown only to people
 * who may manage that server's emojis): returns the function that opens the picture chooser; the pictures go through the same
 * bulk flow (one picture works too). [onDone] runs when the dialog closes so the picker can reload its sections.
 */
@Composable
internal fun rememberEmojiAddFlow(serverId: String?, onDone: () -> Unit): () -> Unit {
    val context = LocalContext.current
    var bulk by remember { mutableStateOf<List<Uri>?>(null) }
    var names by remember { mutableStateOf<List<String>>(emptyList()) }
    val server = serverId != null
    fun existing(): List<String> = runCatching {
        if (server) Core.engine.serverEmojis(serverId!!).map { it.name } else Core.engine.myEmojis().map { it.name }
    }.getOrDefault(emptyList())
    val picker = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        val have = existing()
        val room = if (server) 1000 - have.size else PersonalEmojis.LIBRARY_MAX - have.size
        val plan = uniffi.cl_ffi.bulkEmojiPlan(uris.size.toUInt(), room.coerceAtLeast(0).toUInt(), server)
        plan.message?.let { android.widget.Toast.makeText(context, it, android.widget.Toast.LENGTH_LONG).show() }
        if (plan.accept > 0u) { names = have; bulk = uris.take(plan.accept.toInt()) }
    }
    bulk?.let { picked ->
        BulkEmojiDialog(
            uris = picked, existingNames = names,
            sanitize = { if (server) uniffi.cl_ffi.srvSanitizeEmojiName(it) else PersonalEmojis.sanitizeName(it) },
            prepare = { u -> withContext(Dispatchers.IO) { runCatching {
                if (server) {
                    val b = context.contentResolver.openInputStream(u)?.use { it.readBytes() }?.let { uniffi.cl_ffi.cleanImageBytes(it) } ?: error("Couldn't read that file.")
                    uniffi.cl_ffi.srvEmojiCheck(b, "emoji", emptyList())?.let { error(it) }
                    b
                } else {
                    PersonalEmojis.fileProblem(context, u)?.let { error(it) }
                    PersonalEmojis.process(context, u, true).getOrThrow().bytes
                }
            } } },
            commit = { n, b -> if (server) Core.engine.srvEmojiUpload(serverId!!, n, b) else { Core.engine.addMyEmoji(n, b); Unit } },
            errorText = { it.say("That emoji could not be saved. Try again.") },
            onClose = { bulk = null; onDone() },
        )
    }
    return { picker.launch(androidx.activity.result.PickVisualMediaRequest(androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia.ImageOnly)) }
}
