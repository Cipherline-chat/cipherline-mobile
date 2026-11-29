package chat.cipherline.nativeapp.ui.onboarding

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.keepVisibleWhenFocused
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.rn
import chat.cipherline.nativeapp.ui.AVATAR_H
import chat.cipherline.nativeapp.ui.AVATAR_W
import chat.cipherline.nativeapp.ui.BANNER_H
import chat.cipherline.nativeapp.ui.BANNER_W
import chat.cipherline.nativeapp.ui.ImageCropDialog
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ClException

/**
 * Step 3: Profile (desktop steps/ProfileStep.tsx). "Make it yours." A photo + banner (cropped,
 * encrypted and uploaded on Continue — the same path as Settings → Profile), the REQUIRED name
 * (saved once it settles for 750 ms: that replaces signup's temporary `user_<hex>` and gets the
 * #tag), and a bio (160). Keys says hi and reacts.
 */
private const val NAME_SETTLE_MS = 750L
private const val BIO_MAX = 160
private val NAME_RE = Regex("^[A-Za-z0-9_]{3,32}$")
private const val GREETING = "Nice to meet you! 👋"
private const val GREETING_2 = "Let’s set up your profile."
private fun keysNameLine(n: String) = listOf("Love it — $n!", "$n — great name!", "Nice to meet you, $n!")[n.length % 3]
private const val IMAGE_MAX = 10 * 1024 * 1024
private val OK_MIME = setOf("image/jpeg", "image/png", "image/webp", "image/gif")

private fun ClException.say(fallback: String) = message?.takeIf { it.isNotBlank() } ?: fallback

@Composable
fun ProfileStep(deps: OnboardingDeps, state: OnboardingState, onNext: () -> Unit, onBack: (() -> Unit)?) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val reduce = LocalReduceMotion.current
    val focus = LocalFocusManager.current
    val me = deps.me
    val realName = me != null && me.usernamePending != true && !uniffi.cl_ffi.isTempUsername(me.username)
    var name by remember { mutableStateOf(state.username ?: if (realName) me!!.username else "") }
    var saved by remember { mutableStateOf<Pair<String, Int?>?>(state.username?.let { it to state.discriminator } ?: if (realName) me!!.username to me.discriminator?.toInt() else null) }
    var inFlight by remember { mutableStateOf(false) }
    var nameError by remember { mutableStateOf<Pair<String, String>?>(null) } // value -> message
    var retryable by remember { mutableStateOf(false) }
    var bio by remember { mutableStateOf(state.bio.ifEmpty { me?.bio ?: "" }) }
    var avatar by remember { mutableStateOf(state.avatarBytes) }
    var banner by remember { mutableStateOf(state.bannerBytes) }
    val hadAvatar = me?.avatarUrl != null
    val hadBanner = me?.bannerUrl != null
    var savedBannerImage by remember { mutableStateOf<ImageBitmap?>(null) }
    var crop by remember { mutableStateOf<Pair<Boolean, Uri>?>(null) }
    var fileError by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var saveError by remember { mutableStateOf<String?>(null) }
    var line by remember { mutableStateOf(GREETING) }
    var touched by remember { mutableStateOf(false) }
    val bounce = remember { Animatable(1f) }
    fun say(l: String) { touched = true; line = l; if (!reduce) scope.launch { bounce.snapTo(0.86f); bounce.animateTo(1f, spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessMedium)) } }

    LaunchedEffect(Unit) { delay(1700); if (!touched) line = GREETING_2 }
    LaunchedEffect(me?.bannerUrl) {
        savedBannerImage = me?.bannerUrl?.let { id -> withContext(Dispatchers.Default) { Core.engine.profileImage(id)?.let { b -> chat.cipherline.nativeapp.core.ImageGuard.decode(b, 2048)?.asImageBitmap() } } }
    }

    val v = name.trim()
    val nameValid = NAME_RE.matches(v)
    val confirmed = nameValid && saved?.first == v
    // Save the name once it has sat still (desktop NAME_SETTLE_MS); one try per value.
    LaunchedEffect(v, nameValid, busy, nameError) {
        if (!nameValid || busy || saved?.first == v || nameError?.first == v) return@LaunchedEffect
        delay(NAME_SETTLE_MS)
        inFlight = true
        try {
            Core.engine.updateProfile(v, null)
            val p = Core.engine.myProfile()
            val d = p.tag?.substringAfterLast('#')?.toIntOrNull()
            saved = p.username to d
            nameError = null
            if (p.username == name.trim()) say(keysNameLine(p.username))
        } catch (e: ClException) {
            val m = e.say("Couldn’t save your name. Check your connection and try again.")
            retryable = m.contains("connection", true) || m.contains("reach", true)
            nameError = v to m
        } catch (e: Exception) {
            retryable = true; nameError = v to "Couldn’t save your name. Check your connection and try again."
        } finally { inFlight = false }
    }

    fun picked(isBanner: Boolean, uri: Uri) {
        scope.launch {
            val mime = context.contentResolver.getType(uri) ?: ""
            val size = withContext(Dispatchers.IO) { runCatching { context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { it.length } }.getOrNull() ?: -1L }
            when {
                mime !in OK_MIME -> fileError = "Unsupported file type “${mime.ifEmpty { "unknown" }}”. Use JPG, PNG, WEBP, or GIF."
                size > IMAGE_MAX -> fileError = "File is ${"%.1f".format(size / 1048576.0)} MB. Maximum is 10 MB."
                else -> { fileError = null; crop = isBanner to uri }
            }
        }
    }
    val pickAvatar = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked(false, u) } }
    val pickBanner = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked(true, u) } }
    val image = PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)

    val canContinue = confirmed && !inFlight && !busy
    val nameMsg: String = when {
        v.isNotEmpty() && !nameValid -> "3–32 characters: letters, digits, and underscore only."
        nameError?.first == v -> nameError!!.second
        confirmed -> "Friends find you by your tag, $v#${"%04d".format(saved?.second ?: 0)}."
        nameValid -> "Friends find you by your tag, $v#····."
        else -> "Friends find you by name + #tag."
    }
    val nameBad = (v.isNotEmpty() && !nameValid) || nameError?.first == v

    StepPage(
        eyebrow = "Profile",
        title = "Make it yours.",
        lede = "This is your card, what people see when they tap your name. Add a photo and a banner, or keep it simple.",
        onBack = onBack,
        onNext = {
            if (!canContinue) return@StepPage
            busy = true; saveError = null
            scope.launch {
                try {
                    avatar?.let { Core.engine.setProfileImage(false, it) }
                    banner?.let { Core.engine.setProfileImage(true, it) }
                    Core.engine.updateProfile(null, bio.trim())
                    chat.cipherline.nativeapp.core.Avatars.invalidate()
                    state.username = saved?.first; state.discriminator = saved?.second; state.bio = bio.trim()
                    state.avatarBytes = avatar; state.bannerBytes = banner
                    // Uploaded: a Back + Continue must not upload them again.
                    avatar = null; banner = null
                    onNext()
                } catch (e: ClException) {
                    saveError = e.say("Couldn’t save your profile. Check your connection and try again.")
                } catch (e: Exception) {
                    saveError = "Couldn’t save your profile. Check your connection and try again."
                } finally { busy = false }
            }
        },
        nextEnabled = canContinue,
        loading = busy,
        error = saveError,
    ) {
        // Keys + speech bubble.
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
            Box(Modifier.size(52.dp).graphicsLayer { scaleX = bounce.value; scaleY = bounce.value }, contentAlignment = Alignment.Center) {
                androidx.compose.foundation.Image(androidx.compose.ui.res.painterResource(chat.cipherline.nativeapp.R.drawable.ic_launcher_foreground), null, Modifier.size(96.dp))
            }
            Box(Modifier.background(Cl.Colors.surface, RoundedCornerShape(14.dp, 14.dp, 14.dp, 4.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp, 14.dp, 14.dp, 4.dp)).padding(horizontal = 12.dp, vertical = 8.dp)) {
                ClText(line, Cl.Roles.bodyStrong)
            }
        }
        // The card preview: banner + avatar + name#tag + bio — tap the pictures to change them.
        val shownBanner = remember(banner) { banner?.let { chat.cipherline.nativeapp.core.ImageGuard.decode(it, 2048)?.asImageBitmap() } }
        val shownAvatar = remember(avatar) { avatar?.let { chat.cipherline.nativeapp.core.ImageGuard.decode(it, 2048)?.asImageBitmap() } }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, RoundedCornerShape(18.dp))) {
            Box(Modifier.fillMaxWidth().padding(bottom = 34.dp)) {
                Box(
                    Modifier.fillMaxWidth().aspectRatio(BANNER_W.toFloat() / BANNER_H)
                        .background(Brush.linearGradient(listOf(Color(0xFF0E1A33), Cl.Colors.raise)))
                        .clickable(enabled = !busy) { focus.clearFocus(); pickBanner.launch(image) }
                        .semantics { contentDescription = if (shownBanner != null || hadBanner) "Change banner" else "Add a banner" },
                ) {
                    (shownBanner ?: savedBannerImage)?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                    if (shownBanner == null && savedBannerImage == null) Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ClIcon(ClIcons.Image, 16.dp, Cl.Colors.faint); ClText("Add a banner", Cl.Roles.labelSm, ClTone.Tertiary)
                    }
                    Box(Modifier.align(Alignment.TopEnd).padding(8.dp).size(32.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Camera, 15.dp, Color.White) }
                }
                // profile-polish #8: the shared picker frame (badge on the ring, outside the circle's clip).
                chat.cipherline.nativeapp.ui.AvatarPickerFrame(76.dp, if (shownAvatar != null || hadAvatar) "Change photo" else "Add a photo", { focus.clearFocus(); pickAvatar.launch(image) },
                    Modifier.align(Alignment.BottomStart).offset(x = 14.dp, y = 32.dp), ring = 4.dp, enabled = !busy, badge = ClIcons.Plus, badgeSize = 24.dp) {
                    if (shownAvatar != null) Image(shownAvatar, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                    else if (hadAvatar) ClAvatar(Core.me ?: "", v.ifEmpty { "?" }, 68.dp)
                    else Box(Modifier.fillMaxSize().background(Cl.Colors.surface), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Camera, 20.dp, Cl.Colors.faint) }
                }
            }
            Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 14.dp, top = 4.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(verticalAlignment = Alignment.Bottom) {
                    ClText(if (nameValid) v else "Your name", Cl.Roles.title, if (nameValid) ClTone.Body else ClTone.Tertiary, maxLines = 1)
                    if (nameValid) ClText(if (confirmed) "#%04d".format(saved?.second ?: 0) else "#····", Cl.Roles.mono, ClTone.Tertiary, modifier = Modifier.padding(start = 2.dp, bottom = 3.dp))
                }
                if (bio.isNotBlank()) ClText(bio, Cl.Roles.bodySm, ClTone.Secondary)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton(if (shownAvatar != null || hadAvatar) "Change photo" else "Add a photo", { focus.clearFocus(); pickAvatar.launch(image) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, icon = ClIcons.Camera, enabled = !busy)
            ClButton(if (shownBanner != null || hadBanner) "Change banner" else "Add a banner", { focus.clearFocus(); pickBanner.launch(image) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, icon = ClIcons.Image, enabled = !busy)
        }
        if (fileError != null) ClText(fileError!!, Cl.Roles.fieldNote, ClTone.Careful)

        val nameFocus = remember { FocusRequester() }
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Your name · your username, sets your #tag", Cl.Roles.fieldLabel, if (nameBad) ClTone.Careful else ClTone.Secondary)
            ObField(
                name, { name = it.take(32); touched = true }, "Pick a name",
                modifier = Modifier.focusRequester(nameFocus), bad = nameBad, enabled = !busy,
                keyboard = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Next),
                actions = KeyboardActions(onNext = { focus.moveFocus(androidx.compose.ui.focus.FocusDirection.Down) }),
                trailing = { if (inFlight) ClText("Saving…", Cl.Roles.fieldNote, ClTone.Tertiary) else if (confirmed) ClIcon(ClIcons.Check, 15.dp, Cl.Colors.ok) },
            )
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
                ClText(nameMsg, Cl.Roles.fieldNote, if (nameBad) ClTone.Careful else if (confirmed) ClTone.Ok else ClTone.Tertiary, modifier = Modifier.weight(1f, fill = false))
                if (nameError?.first == v && retryable) ClButton("Try again", { nameError = null }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row { ClText("Bio · optional", Cl.Roles.fieldLabel, ClTone.Secondary, modifier = Modifier.weight(1f)); ClText("${bio.length} / $BIO_MAX", Cl.Roles.fieldNote, ClTone.Tertiary) }
            ObField(
                bio, { bio = it.take(BIO_MAX) }, "A line about you — show up however you like.", enabled = !busy, singleLine = false,
                keyboard = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
                actions = KeyboardActions(onDone = { focus.clearFocus() }),
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClIcon(ClIcons.Star, 14.dp, Cl.Colors.glow, modifier = Modifier.padding(top = 3.dp))
            ClText("There’s a lot more later in Settings: themes, avatar decorations, links, a showcase, your own emojis and who sees what.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }

    crop?.let { (isBanner, uri) ->
        ImageCropDialog(uri, circle = !isBanner, outW = if (isBanner) BANNER_W else AVATAR_W, outH = if (isBanner) BANNER_H else AVATAR_H,
            title = if (isBanner) "Position your banner" else "Position your avatar",
            onDone = { bytes -> crop = null; if (isBanner) { banner = bytes; say("Ooh, nice banner! 🌄") } else { avatar = bytes; say("Ooh, nice photo! 📸") } },
            onCancel = { crop = null })
    }
}

/** A text field in the kit's look that exposes IME options (ClInput does not). */
@Composable
fun ObField(
    value: String,
    onChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    bad: Boolean = false,
    enabled: Boolean = true,
    singleLine: Boolean = true,
    keyboard: KeyboardOptions = KeyboardOptions.Default,
    actions: KeyboardActions = KeyboardActions.Default,
    trailing: (@Composable () -> Unit)? = null,
) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(Cl.Controls.Input.radius.dp)
    Row(
        modifier.fillMaxWidth().then(Modifier.keepVisibleWhenFocused(focused)).background(Cl.Colors.surface, shape)
            .border(1.dp, if (bad) Cl.Colors.flash else if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
            .heightIn(min = 48.dp).padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f)) {
            if (value.isEmpty()) ClText(placeholder, Cl.Roles.fieldInput, ClTone.Tertiary, maxLines = if (singleLine) 1 else 3)
            BasicTextField(
                value, onChange, enabled = enabled, singleLine = singleLine, maxLines = if (singleLine) 1 else 4,
                textStyle = Cl.Roles.fieldInput.rn().copy(color = Cl.Colors.text),
                cursorBrush = SolidColor(Cl.Colors.lume),
                keyboardOptions = keyboard, keyboardActions = actions,
                modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused },
            )
        }
        trailing?.invoke()
    }
}
