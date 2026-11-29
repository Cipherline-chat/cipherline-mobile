package chat.cipherline.nativeapp.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.SdCard
import kotlinx.coroutines.delay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

// Level-up celebration (desktop utils/levelUp.ts + LevelUpHost). The level is the SERVER's
// (`/auth/me` → profile_level); the core decides WHETHER to celebrate (once per level, silent on
// first run / other-device growth, never on a decrease, the big first sequence only at 0→1 / 1→2),
// the app remembers the highest celebrated level per account in the encrypted store.

object LevelUp {
    /** Something on THIS device just earned points (an unlock, an egg): the achievements lane calls [arm]. */
    internal var armedTick by mutableIntStateOf(0)
        private set
    internal var armed = false
    fun arm() { armed = true; armedTick++ }
}

private fun lvlStr(o: JSONObject, k: String): String? = o.optString(k).takeIf { it.isNotBlank() && it != "null" }

@Composable
internal fun LevelUpHost() {
    val context = LocalContext.current
    val uid = remember { runCatching { Core.me }.getOrNull() } ?: return
    var card by remember { mutableStateOf<JSONObject?>(null) }
    var refresh by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) { Core.events.collect { if (it is EngineEventFfi.Connection) refresh++ } }
    LaunchedEffect(uid, refresh, LevelUp.armedTick) {
        val me = runCatching { Core.engine.apiJson("GET", "/auth/me", null) }.getOrNull()?.let { JSONObject(it) } ?: return@LaunchedEffect
        val pl = me.optJSONObject("profile_level") ?: return@LaunchedEffect
        val dbg = withContext(Dispatchers.IO) { GateDebug.read(context) }   // file IO: never on the UI thread
        val level = dbg?.optInt("level_override", -1)?.takeIf { it >= 0 } ?: pl.optInt("level", -1)
        if (level < 0) return@LaunchedEffect
        val armed = LevelUp.armed || dbg?.optBoolean("arm_levelup") == true
        val record = withContext(Dispatchers.IO) { Core.engine.setting("level_up_$uid") }
        val d = JSONObject(uniffi.cl_ffi.levelUpDecide(record, level.toLong(), armed))
        when (d.optString("kind")) {
            "adopt" -> runCatching { Core.engine.setSetting("level_up_$uid", d.getJSONObject("record").toString()) }
            "celebrate" -> if (card == null) {
                LevelUp.armed = false
                runCatching { Core.engine.setSetting("level_up_$uid", d.getJSONObject("record").toString()) }
                val pts = if (pl.has("points")) pl.optLong("points") else null
                val next = if (pl.isNull("next_level_points")) null else pl.optLong("next_level_points")
                card = JSONObject(uniffi.cl_ffi.levelUpCopy(d.optLong("level"), d.optString("variant"), pts, next)).put("level", d.optLong("level")).put("variant", d.optString("variant"))
            }
        }
    }
    card?.let { LevelUpCelebration(it) { card = null } }
}

@Composable
private fun LevelUpCelebration(c: JSONObject, onDone: () -> Unit) {
    BackHandler(true) { onDone() }
    val reduce = chat.cipherline.nativeapp.design.LocalCelebrationReduced.current
    val big = c.optString("variant") == "big"
    val intro = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) { if (!reduce) intro.animateTo(1f, tween(if (big) 900 else 450)) }
    var canContinue by remember { mutableStateOf(reduce) }
    LaunchedEffect(Unit) { if (!reduce) { delay(if (big) 1400 else 600); canContinue = true } }
    Box(Modifier.fillMaxSize().background(Color(0xE60B0F1E)).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}, contentAlignment = Alignment.Center) {
        Column(
            Modifier.statusBarsPadding().navigationBarsPadding().padding(28.dp).semantics { liveRegion = LiveRegionMode.Polite },
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(Modifier.size(150.dp).scale(0.6f + 0.4f * intro.value).alpha(intro.value).background(Brush.radialGradient(listOf(Cl.Colors.lume.copy(alpha = 0.35f), Color.Transparent)), CircleShape), contentAlignment = Alignment.Center) {
                Box(Modifier.size(104.dp).background(Cl.Colors.deep, CircleShape).border(2.dp, Cl.Colors.lume, CircleShape), contentAlignment = Alignment.Center) {
                    ClText(c.optLong("level").toString(), Cl.Roles.display.copy(fontSize = androidx.compose.ui.unit.TextUnit(44f, androidx.compose.ui.unit.TextUnitType.Sp)), ClTone.Accent)
                }
            }
            ClText(c.optString("eyebrow"), Cl.Roles.sectionHeader, ClTone.Accent, uppercase = true, modifier = Modifier.alpha(intro.value))
            ClText(c.optString("title"), Cl.Roles.display, align = TextAlign.Center, modifier = Modifier.alpha(intro.value))
            ClText(c.optString("line"), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center, modifier = Modifier.alpha(intro.value))
            c.optJSONObject("progress")?.let { p ->
                val frac = p.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f)
                Column(Modifier.padding(top = 6.dp).fillMaxWidth(0.8f), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Box(Modifier.fillMaxWidth().height(6.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) { Box(Modifier.fillMaxWidth(frac).height(6.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp))) }
                    ClText(p.optString("label"), Cl.Roles.caption, ClTone.Tertiary)
                }
            }
            ClButton("Continue", onDone, Modifier.padding(top = 18.dp).alpha(if (canContinue) 1f else 0f), size = ClButtonSize.Lg, enabled = canContinue)
        }
    }
}

/** Level progress (desktop LevelProgress): "12 of 16 points to level 4". For profile / settings showcase. */
@Composable
fun LevelProgressCard(level: Int, points: Int?) {
    val p = remember(level, points) { JSONObject(uniffi.cl_ffi.levelProgressView(level.toLong(), points?.toLong())) }
    SdCard("Level ${p.optLong("level")}") {
        val frac = p.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f)
        Box(Modifier.fillMaxWidth().height(6.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) { Box(Modifier.fillMaxWidth(frac).height(6.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp))) }
        ClText(p.optString("line"), Cl.Roles.caption, ClTone.Secondary, Modifier.padding(top = 8.dp))
    }
}

/** The signed-in account's own level (K2): `/auth/me` → profile_level, drawn as [LevelProgressCard]. */
@Composable
internal fun OwnLevelProgress() {
    var lv by remember { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(Unit) { runCatching { JSONObject(Core.engine.apiJson("GET", "/auth/me", null)).optJSONObject("profile_level") }.getOrNull()?.let { lv = it } }
    lv?.let { LevelProgressCard(it.optInt("level"), if (it.has("points") && !it.isNull("points")) it.optInt("points") else null) }
}
