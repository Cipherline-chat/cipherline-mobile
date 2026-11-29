package chat.cipherline.nativeapp.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.util.LruCache
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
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
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.SdCard
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MyEmojiFfi

/**
 * My Emojis (desktop `utils/personalEmoji/`, `PersonalEmoji.tsx`, `PersonalizePane.tsx`'s
 * MyEmojisCard, `AddEmojiDialog.tsx`). The core owns the library, sync and the wire format; this
 * file draws images, the settings card and the add dialog, and shrinks pictures on the phone.
 */
object PersonalEmojis {
    const val LIBRARY_MAX = 100
    private const val MAX_BYTES = 256 * 1024
    private const val INPUT_MAX_BYTES = 25 * 1024 * 1024
    private const val STATIC_TARGET = 16 * 1024

    /** Bumped when the library or the received cache may have changed (re-resolve missing ones). */
    val version = mutableIntStateOf(0)
    private val bytes = LruCache<String, ByteArray>(4 * 1024 * 1024)
    private var wired = false
    fun clear() { bytes.evictAll(); version.intValue++ }

    fun ensureWired() {
        if (wired) return
        wired = true
        CoroutineScope(SupervisorJob() + Dispatchers.Default).launch {
            Core.events.collect { e ->
                if (e is EngineEventFfi.OwnDataChanged || e is EngineEventFfi.MessagesChanged) version.intValue++
            }
        }
    }

    /** Ids are content hashes, so a cached image is never stale. */
    fun image(id: String): ByteArray? {
        bytes.get(id)?.let { return it }
        val b = runCatching { Core.engine.personalEmojiImage(id) }.getOrNull()?.bytes ?: return null
        bytes.put(id, b)
        return b
    }

    fun isToken(s: String) = s.startsWith("<:") && s.endsWith(">")
    /** `<:name:id>` → (name, id). */
    fun parseToken(s: String): Pair<String, String>? {
        if (!isToken(s)) return null
        val body = s.substring(2, s.length - 1)
        val i = body.indexOf(':')
        return if (i <= 0) null else body.substring(0, i) to body.substring(i + 1)
    }

    /** Desktop `sanitizeEmojiNameInput`: lowercase letters, numbers and underscores, ≤ 32. */
    fun sanitizeName(raw: String): String =
        raw.lowercase().map { if (it == ' ' || it == '-') '_' else it }.filter { it in 'a'..'z' || it in '0'..'9' || it == '_' }.joinToString("").take(32)

    fun isValidName(n: String) = n.length in 2..32 && n.all { it in 'a'..'z' || it in '0'..'9' || it == '_' }

    /** Desktop `suggestEmojiName`. */
    fun suggestName(raw: String): String {
        var n = raw.lowercase().replace(Regex("\\.[a-z0-9]{1,5}$"), "").replace(Regex("[^a-z0-9_]+"), "_").trim('_')
        if (n.length > 32) n = n.take(32).trimEnd('_')
        if (n.length < 2) n = (n + "_emoji").take(32)
        return n
    }

    class Processed(val bytes: ByteArray, val animated: Boolean, val framesLost: Boolean)

    private fun animatedSource(b: ByteArray): Boolean {
        if (b.size > 6 && b[0] == 'G'.code.toByte() && b[1] == 'I'.code.toByte() && b[2] == 'F'.code.toByte()) {
            var ext = 0
            for (i in 0 until b.size - 1) if (b[i] == 0x21.toByte() && b[i + 1] == 0xF9.toByte()) { if (++ext > 1) return true }
            return false
        }
        return b.size > 20 && b[0] == 'R'.code.toByte() && b[8] == 'W'.code.toByte() && b[12] == 'V'.code.toByte() && b[13] == 'P'.code.toByte() &&
            b[14] == '8'.code.toByte() && b[15] == 'X'.code.toByte() && (b[20].toInt() and 0x02) != 0
    }

    /** Problems a picked file can have (desktop `emojiFileProblem`), or null. */
    fun fileProblem(context: Context, uri: Uri): String? {
        val type = context.contentResolver.getType(uri) ?: ""
        if (!type.startsWith("image/") || type == "image/svg+xml") return "Pick a picture: PNG, JPG, GIF, WebP or similar."
        val size = runCatching { context.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c -> if (c.moveToFirst()) c.getLong(0) else null } }.getOrNull()
        if (size != null && size > INPUT_MAX_BYTES) return "That file is bigger than 25 MB."
        return null
    }

    fun displayName(context: Context, uri: Uri): String =
        runCatching { context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null } }.getOrNull() ?: "emoji"

    /**
     * Shrink a picture to a square emoji, about 128 px, re-encoded as WebP (which drops all
     * metadata), with desktop's search: quality steps at full size, then smaller sides, until it
     * fits 16 KB (never over 256 KB). An animated GIF/WebP that already fits 256 KB is kept as it
     * is (this phone has no animation encoder); a bigger one keeps only its first frame.
     */
    fun process(context: Context, uri: Uri, crop: Boolean): Result<Processed> = runCatching {
        val src = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: error("Something went wrong processing that picture.")
        if (src.size > INPUT_MAX_BYTES) error("That file is bigger than 25 MB.")
        val animated = animatedSource(src)
        if (animated && src.size <= MAX_BYTES) return@runCatching Processed(uniffi.cl_ffi.cleanImageBytes(src), true, false)   // photo-orient: an animated WebP loses its EXIF, stays animated
        val bmp = decode(src) ?: error("Something went wrong processing that picture.")
        var best: ByteArray? = null
        for (side in intArrayOf(128, 112, 96, 80, 64)) {
            val sq = square(bmp, side, crop)
            for (q in intArrayOf(92, 82, 70, 55)) {
                val out = java.io.ByteArrayOutputStream()
                @Suppress("DEPRECATION")
                sq.compress(if (Build.VERSION.SDK_INT >= 30) Bitmap.CompressFormat.WEBP_LOSSY else Bitmap.CompressFormat.WEBP, q, out)
                val b = out.toByteArray()
                if (best == null || b.size < best.size) best = b
                if (b.size <= STATIC_TARGET) return@runCatching Processed(b, false, animated)
            }
        }
        val b = best!!
        if (b.size > MAX_BYTES) error("That picture is too big to shrink into an emoji.")
        Processed(b, false, animated)
    }

    private fun decode(src: ByteArray): Bitmap? {
        if (Build.VERSION.SDK_INT >= 28) {
            runCatching {
                return ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(src))) { d, info, _ ->
                    val s = info.size
                    val scale = maxOf(1, minOf(s.width, s.height) / 512)
                    d.setTargetSize(maxOf(1, s.width / scale), maxOf(1, s.height / scale))
                    d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
            }
        }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(src, 0, src.size, bounds)
        var sample = 1
        while (minOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 256) sample *= 2
        return BitmapFactory.decodeByteArray(src, 0, src.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private fun square(b: Bitmap, side: Int, crop: Boolean): Bitmap {
        val out = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(out)
        val paint = android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG or android.graphics.Paint.ANTI_ALIAS_FLAG)
        val w = b.width.toFloat(); val h = b.height.toFloat()
        val dst = if (crop) {
            val s = side / minOf(w, h)
            android.graphics.RectF((side - w * s) / 2, (side - h * s) / 2, (side + w * s) / 2, (side + h * s) / 2)
        } else {
            val s = side / maxOf(w, h)
            android.graphics.RectF((side - w * s) / 2, (side - h * s) / 2, (side + w * s) / 2, (side + h * s) / 2)
        }
        canvas.drawBitmap(b, null, dst, paint)
        return out
    }
}

/**
 * One personal emoji by id (desktop `PersonalEmojiImage`): its image from the device, a quiet
 * placeholder while it loads, and a labelled "unavailable" glyph when this device never got it.
 * Animated ones play unless the system asks for reduced motion.
 */
@Composable
fun PersonalEmojiImage(id: String, name: String, size: Dp, modifier: Modifier = Modifier) {
    PersonalEmojis.ensureWired()
    // scroll-perf: the version is bumped by every message event; an image that is already loaded never changes (ids are content hashes), so it stops
    // listening: no recomposition and no IO round trip per arrival for every emoji on screen. A missing one still re-asks on each bump.
    val loadedOnce = remember(id) { booleanArrayOf(false) }
    val v = if (loadedOnce[0]) 0 else PersonalEmojis.version.intValue
    val state by produceState<Pair<Boolean, ByteArray?>>(false to null, id, v) {
        val b = withContext(Dispatchers.IO) { PersonalEmojis.image(id) }
        if (b != null) loadedOnce[0] = true
        value = true to b
    }
    val reduce = LocalReduceMotion.current
    val (loaded, bytes) = state
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        when {
            bytes != null -> AnimatedBytes(bytes, ":$name:", Modifier.fillMaxSize(), play = !reduce, respectAutoplay = true, category = "emoji")
            !loaded -> Box(Modifier.fillMaxSize().background(Cl.Colors.surface, RoundedCornerShape(size / 5)))
            else -> Box(
                Modifier.fillMaxSize().background(Cl.Colors.surface, RoundedCornerShape(size / 5)).border(1.dp, Cl.Colors.border, RoundedCornerShape(size / 5))
                    .semantics { contentDescription = ":$name:, emoji unavailable" },
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.EmojiMine, size * 0.6f, Cl.Colors.faint) }
        }
    }
}

/**
 * A reaction key or picked emoji: a standard glyph as text, a `<:name:id>` token as its image
 * (`p_…` = a personal emoji, otherwise a server emoji of the open channel's server).
 */
@Composable
fun EmojiGlyph(emoji: String, size: Dp, textStyle: androidx.compose.ui.text.TextStyle, saveable: Boolean = false) {
    val tok = PersonalEmojis.parseToken(emoji)
    when {
        tok == null -> ClText(emoji, textStyle)
        tok.second.startsWith("p_") -> PersonalEmojiImage(tok.second, tok.first, size)
        else -> ServerEmojiImage(LocalEmojiServerId.current, tok.second, tok.first, size, saveable = saveable)
    }
}

// ── Settings → Activity & Style → My Emojis ───────────────────────────────────────────────

private val CARD_TILE = 64.dp

/** Desktop MyEmojisCard: up to 100, add from a picture, rename, reorder, remove. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun MyEmojisCard() {
    PersonalEmojis.ensureWired()
    val context = LocalContext.current
    val v = PersonalEmojis.version.intValue
    var entries by remember { mutableStateOf<List<MyEmojiFfi>>(emptyList()) }
    LaunchedEffect(v) { entries = withContext(Dispatchers.IO) { runCatching { Core.engine.myEmojis() }.getOrDefault(emptyList()) } }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf<String?>(null) }
    var renameValue by remember { mutableStateOf("") }
    var actionError by remember { mutableStateOf("") }
    var pickError by remember { mutableStateOf("") }
    var pending by remember { mutableStateOf<Uri?>(null) }
    var confirmDelete by remember { mutableStateOf<String?>(null) }
    var expanded by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    fun refresh() { scope.launch { entries = withContext(Dispatchers.IO) { runCatching { Core.engine.myEmojis() }.getOrDefault(emptyList()) } } }
    val full = entries.size >= PersonalEmojis.LIBRARY_MAX
    var bulk by remember { mutableStateOf<List<Uri>?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { uris ->
        pickError = ""
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        if (uris.size > 1) {
            // Bulk: as many as the library has room for (100), the same per-picture rules as a single add.
            val plan = uniffi.cl_ffi.bulkEmojiPlan(uris.size.toUInt(), (PersonalEmojis.LIBRARY_MAX - entries.size).coerceAtLeast(0).toUInt(), false)
            pickError = plan.message ?: ""
            if (plan.accept > 0u) bulk = uris.take(plan.accept.toInt())
            return@rememberLauncherForActivityResult
        }
        val problem = PersonalEmojis.fileProblem(context, uris[0])
        if (problem != null) pickError = problem else pending = uris[0]
    }
    bulk?.let { picked ->
        BulkEmojiDialog(
            uris = picked, existingNames = entries.map { it.name }, sanitize = { PersonalEmojis.sanitizeName(it) },
            prepare = { u -> withContext(Dispatchers.Default) {
                PersonalEmojis.fileProblem(context, u)?.let { Result.failure(IllegalStateException(it)) } ?: PersonalEmojis.process(context, u, true).map { it.bytes }
            } },
            commit = { n, b -> Core.engine.addMyEmoji(n, b) },
            errorText = { it.say("That emoji could not be saved. Try again.") },
            onClose = { bulk = null; refresh() },
        )
    }
    val selected = entries.firstOrNull { it.id == selectedId }

    SdCard("My Emojis", info = "Up to ${PersonalEmojis.LIBRARY_MAX}, usable in every chat and as reactions. They sync to your other devices, encrypted. Pick several pictures at once to add them in one go.", footer = if (entries.isEmpty()) null else "${entries.size} of ${PersonalEmojis.LIBRARY_MAX}") {
        ClButton("Add emoji", { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, enabled = !full,
            size = ClButtonSize.Sm, icon = ClIcons.EmojiMine)
        if (full) ClText("Full. Remove an emoji to add another.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
        if (pickError.isNotEmpty()) ClText(pickError, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 6.dp))
        if (entries.isEmpty()) {
            ClText("No emojis yet. Add a picture and it is ready to use everywhere.", Cl.Roles.bodySm, ClTone.Tertiary, align = androidx.compose.ui.text.style.TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(vertical = 20.dp))
        } else {
            val shown = if (expanded || entries.size <= 8) entries else entries.take(8)
            FlowRow(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                shown.forEachIndexed { i, e ->
                    val sel = e.id == selectedId
                    Column(
                        Modifier.width(CARD_TILE + 8.dp).background(if (sel) Cl.Colors.lume.copy(alpha = 0.1f) else Cl.Colors.deep, RoundedCornerShape(12.dp))
                            .border(1.dp, if (sel) Cl.Colors.lume else Cl.Colors.deep, RoundedCornerShape(12.dp))
                            .semantics { contentDescription = ":${e.name}:${if (e.animated) ", animated" else ""}, position ${i + 1} of ${entries.size}" }
                            .clickable { selectedId = if (sel) null else e.id; renaming = null; actionError = "" }
                            .padding(vertical = 8.dp, horizontal = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        PersonalEmojiImage(e.id, e.name, 40.dp)
                        ClText(":${e.name}:", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                    }
                }
            }
            if (entries.size > 8) ClButton(if (expanded) "Show less" else "Show all", { expanded = !expanded }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, modifier = Modifier.padding(top = 6.dp))
            if (selected != null) {
                Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (renaming == selected.id) {
                        ClInput(renameValue, { renameValue = PersonalEmojis.sanitizeName(it); actionError = "" }, label = "Emoji name",
                            error = if (PersonalEmojis.isValidName(renameValue)) null else "Names are 2 to 32 characters: lowercase letters, numbers and underscores.")
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClButton("Save", {
                                runCatching { Core.engine.renameMyEmoji(selected.id, renameValue) }
                                    .onSuccess { renaming = null; refresh() }.onFailure { actionError = it.say("That emoji could not be saved. Try again.") }
                            }, size = ClButtonSize.Sm, enabled = PersonalEmojis.isValidName(renameValue))
                            ClButton("Cancel", { renaming = null; actionError = "" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        }
                    } else {
                        ClText(":${selected.name}:${if (selected.animated) " (animated)" else ""}", Cl.Roles.body, maxLines = 1)
                        val idx = entries.indexOfFirst { it.id == selected.id }
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClButton("Rename", { renaming = selected.id; renameValue = selected.name; actionError = "" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Edit)
                            ClButton("Earlier", { runCatching { Core.engine.moveMyEmoji(selected.id, (idx - 1).toUInt()) }.onSuccess { refresh() } },
                                variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx > 0)
                            ClButton("Later", { runCatching { Core.engine.moveMyEmoji(selected.id, (idx + 1).toUInt()) }.onSuccess { refresh() } },
                                variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx in 0 until entries.size - 1)
                            ClButton("Remove", { confirmDelete = selected.id }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, icon = ClIcons.Trash)
                        }
                    }
                    if (actionError.isNotEmpty()) ClText(actionError, Cl.Roles.bodySm, ClTone.Careful)
                }
            }
        }
    }

    pending?.let { uri ->
        AddEmojiDialog(uri, entries, onClose = { pending = null }) { added -> pending = null; selectedId = added.id; refresh() }
    }
    confirmDelete?.let { id ->
        Dialog(onDismissRequest = { confirmDelete = null }) {
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("Remove this emoji?", Cl.Roles.modalTitle)
                ClText("It disappears from your picker and your other devices. Messages that already used it keep showing it for the people who got them.", Cl.Roles.body, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", { confirmDelete = null }, variant = ClButtonVariant.Ghost)
                    ClButton("Remove", {
                        runCatching { Core.engine.removeMyEmoji(id) }.onFailure { actionError = it.say("That emoji is gone.") }
                        confirmDelete = null; selectedId = null; refresh()
                    }, variant = ClButtonVariant.Danger)
                }
            }
        }
    }
}

/** Desktop AddEmojiDialog: preview, Crop to square / Fit whole picture, name, Add emoji. */
@Composable
fun AddEmojiDialog(uri: Uri, library: List<MyEmojiFfi>, onClose: () -> Unit, onAdded: (MyEmojiFfi) -> Unit) {
    val context = LocalContext.current
    var crop by remember { mutableStateOf(true) }
    var name by remember { mutableStateOf(PersonalEmojis.suggestName(PersonalEmojis.displayName(context, uri))) }
    var result by remember { mutableStateOf<Result<PersonalEmojis.Processed>?>(null) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    LaunchedEffect(uri, crop) {
        result = null
        result = withContext(Dispatchers.Default) { PersonalEmojis.process(context, uri, crop) }
    }
    val ready = result?.getOrNull()
    val nameProblem = when {
        !PersonalEmojis.isValidName(name) -> "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
        library.any { it.name == name } -> "You already have an emoji with that name."
        else -> null
    }
    Dialog(onDismissRequest = { if (!saving) onClose() }) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Add an emoji", Cl.Roles.modalTitle)
            ClText("Shrunk to 128 px on this phone. Metadata is removed.", Cl.Roles.bodySm, ClTone.Secondary)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Box(Modifier.size(96.dp).background(Cl.Colors.surface, RoundedCornerShape(14.dp)), contentAlignment = Alignment.Center) {
                    if (ready != null) AnimatedBytes(ready.bytes, "Emoji preview", Modifier.size(88.dp))
                    else if (result == null) ClText("Working on it...", Cl.Roles.caption, ClTone.Tertiary)
                }
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    ClText("In chat", Cl.Roles.caption, ClTone.Tertiary)
                    if (ready != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        AnimatedBytes(ready.bytes, "", Modifier.size(22.dp)); ClText("in a message", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    if (ready != null) ClText(if (ready.animated) "Animated" else "Still image", Cl.Roles.caption, ClTone.Tertiary)
                }
            }
            result?.exceptionOrNull()?.let { ClText(it.message ?: "Something went wrong processing that picture.", Cl.Roles.bodySm, ClTone.Careful) }
            if (ready?.framesLost == true) ClText("This picture is animated, but this phone could not keep its frames, so only the first one was kept.", Cl.Roles.caption, ClTone.Tertiary)
            if (ready?.animated != true) {
                ClText("Shape", Cl.Roles.caption, ClTone.Tertiary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for ((value, label) in listOf(true to "Crop to square", false to "Fit whole picture")) {
                        val on = crop == value
                        Box(Modifier.background(if (on) Cl.Colors.surface else Cl.Colors.deep, RoundedCornerShape(10.dp))
                            .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.4f) else Cl.Colors.border, RoundedCornerShape(10.dp))
                            .clickable { crop = value }.padding(horizontal = 12.dp, vertical = 8.dp)) {
                            ClText(label, Cl.Roles.bodySm, if (on) ClTone.Accent else ClTone.Secondary)
                        }
                    }
                }
            }
            ClInput(name, { name = PersonalEmojis.sanitizeName(it); error = "" }, label = "Name", error = nameProblem ?: error.ifEmpty { null })
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", onClose, variant = ClButtonVariant.Ghost, enabled = !saving)
                ClButton("Add emoji", {
                    val r = ready ?: return@ClButton
                    saving = true
                    runCatching { Core.engine.addMyEmoji(name, r.bytes) }
                        .onSuccess { onAdded(it) }
                        .onFailure { error = it.say("That emoji could not be saved. Try again.") }
                    saving = false
                }, enabled = ready != null && nameProblem == null && !saving, loading = saving)
            }
        }
    }
}
