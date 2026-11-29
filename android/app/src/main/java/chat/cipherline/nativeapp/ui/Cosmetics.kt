package chat.cipherline.nativeapp.ui

import org.json.JSONObject
import java.time.LocalDate

// Avatar decorations + profile effects: the catalog (ids, names, art copy) and per-item option schemas.
// MIRRORS desktop `utils/profileCosmetics.ts` (which mirrors the server's `profile-cosmetics.catalog.ts`).
// The unlock RULES are NOT here: they live in the core (`cl-sync/cosmetic_unlock.rs`, FFI
// `cosmeticItemStates`), one function for Android and iOS. The SERVER enforces every rule on
// PATCH /auth/profile; the picker only reflects it (a locked item says how it is earned, never "upgrade").

/** One picker item's identity and art copy. Its UNLOCK RULE lives in the core (`cosmetic_unlock.rs`) — one source of truth for both phones. */
data class CosmeticItem(val id: String, val label: String, val blurb: String = "")

/** What one picker tile may do, from the core's state for its item. An item the core does not know is LOCKED (fail closed). */
data class CosmeticAccess(val selectable: Boolean, val lock: String, val reason: String, val loading: Boolean)

/** [equipped]: what is on the profile right now stays a no-op tile (desktop keeps it "on" even when it has since locked). */
fun cosmeticAccess(s: uniffi.cl_ffi.CosmeticItemStateFfi?, equipped: Boolean): CosmeticAccess = when {
    s == null -> CosmeticAccess(equipped, if (equipped) "" else "Locked", "Not available", false)
    s.selectable || equipped -> CosmeticAccess(true, "", s.reason, false)
    else -> CosmeticAccess(false, s.shortHint, s.reason, s.loading)
}

/** The device's own calendar date, `YYYY-MM-DD`, for the seasonal windows (the server accepts the widest envelope). */
fun todayIso(): String = LocalDate.now().toString()

val DECORATIONS = listOf(
    CosmeticItem("lume-ring", "Lume ring", "A clean ring of light with a glint that travels around it."),
    CosmeticItem("deep-dash", "Deep dash", "A dashed ring that turns slowly. Try Morse."),
    CosmeticItem("keys-peek", "Keys peeking", "Keys, peeking over the top of your avatar."),
    CosmeticItem("dive-bezel", "Dive bezel", "A diver's watch bezel with a lume pip at twelve."),
    CosmeticItem("seagrass", "Seagrass", "Long ribbons of eelgrass leaning in the current."),
    CosmeticItem("kelp", "Kelp", "A kelp bed rising up your left side, swaying slowly."),
    CosmeticItem("sea-fan", "Sea fan", "A gorgonian fan growing up behind you."),
    CosmeticItem("neon-ring", "Neon", "Two tubes of neon, bent around you, humming."),
    CosmeticItem("crystal-ring", "Crystal ring", "A faceted band of crystal with light running through the cuts."),
    CosmeticItem("aurora-ring", "Aurora ring", "Colours flowing around the ring."),
    CosmeticItem("star-chart", "Star chart", "Your own constellations, charted around you."),
    CosmeticItem("abyss-halo", "Abyss halo", "A halo breathing slowly in the dark."),
    CosmeticItem("manta", "Manta", "A manta banking over your avatar, lit from above."),
    CosmeticItem("eclipse", "Eclipse", "You are the moon: the corona streams out around you."),
    CosmeticItem("circlet", "Circlet", "A circlet of light floating over you, its gems turning."),
    CosmeticItem("pearl-string", "Pearl string", "A string of pearls, one for every safety number you checked."),
    CosmeticItem("orrery", "Orrery", "Moons on a tilted orbit, passing behind you and in front."),
    CosmeticItem("jack-o-lantern", "Jack-o'-lantern", "A carved pumpkin with a candle that flickers."),
    CosmeticItem("bat-halo", "Bat halo", "Bats circling you under a rising moon."),
    CosmeticItem("frost-crown", "Frost crown", "Ice crystals growing along the top of your avatar."),
)

val EFFECTS = listOf(
    CosmeticItem("bubbles", "Bubbles", "Bubbles wobbling up through the card."),
    CosmeticItem("glimmer", "Glimmer", "Points of light that catch and fade."),
    CosmeticItem("plankton", "Plankton", "Tiny motes drifting up through the card."),
    CosmeticItem("sonar", "Sonar", "A slow ping out from your avatar."),
    CosmeticItem("current", "Current", "Threads of light carried on a deep current."),
    CosmeticItem("keepsake-rain", "Keepsake rain", "Your avatar, or one of your own emojis, drifting down the card."),
    CosmeticItem("god-rays", "God rays", "Shafts of sunlight reaching down, with motes caught in them."),
    CosmeticItem("confetti", "Confetti", "A celebration that never quite ends."),
    CosmeticItem("bioluminescence", "Bioluminescence", "Lights waking up across the card, in waves."),
    CosmeticItem("abyss-snow", "Abyss snow", "Marine snow sinking into the deep."),
    CosmeticItem("shooting-stars", "Shooting stars", "A starry banner, and now and then a streak across it."),
    CosmeticItem("aurora", "Aurora", "Curtains of the northern lights folding over the card."),
    CosmeticItem("shoal", "Shoal", "A school of fish turning together around you."),
    CosmeticItem("harmonograph", "Harmonograph", "Two pendulums tuned to a musical interval, drawing in light."),
    CosmeticItem("web-of-trust", "Web of trust", "A constellation that links up around you."),
    CosmeticItem("ghost-lights", "Ghost lights", "Will-o'-the-wisps drifting through the dark."),
    CosmeticItem("first-snow", "First snow", "Big, slow snowflakes, every one different."),
)

// ── Per-item options (stored in users.cosmetic_options { d: {...}, e: {...} }) ──────────────

sealed class OptSpec(val key: String, val label: String) {
    class Hue(label: String = "Colour") : OptSpec("h", label)
    class Range(key: String, label: String, val words: List<String>) : OptSpec(key, label)
    class Choice(label: String, val choices: List<String>, val def: Int = 0) : OptSpec("p", label)
    class Colour(label: String, val choices: List<Pair<String, String>>) : OptSpec("c", label)
    class Image(label: String) : OptSpec("m", label)
}
private val INTENSITY = listOf("Soft", "Medium", "Bold")
private val DENSITY = listOf("Sparse", "Some", "Lots")
private val SPEED = listOf("Slow", "Steady", "Quick")
private fun glow(l: String = "Glow") = OptSpec.Range("i", l, INTENSITY)
private fun density(l: String = "Density", w: List<String> = DENSITY) = OptSpec.Range("n", l, w)
private fun speed(l: String = "Speed") = OptSpec.Range("s", l, SPEED)
private val FEW = listOf("Few", "Some", "Lush")
val SEA_FAN = listOf("Violet" to "#9C6BFF", "Crimson" to "#FF4F6D", "Gold" to "#FFC94D", "Ivory" to "#F1E6D2")
val AURORA_RING = listOf("Lume" to "#25E0C8", "Borealis" to "#5CFF9D", "Dusk" to "#B57BFF", "Ember" to "#FF8A4D")
val CIRCLET = listOf("Gold" to "#FFC94D", "Silver" to "#DCE4F7", "Rose gold" to "#F4A38C")
val NEON = listOf("Pink & cyan" to "#FF4FB8", "Lime & violet" to "#B6FF3C", "Amber & red" to "#FFB23C", "Ice & blue" to "#BDF4FF")
val NEON_OUTER = listOf("#3CE8FF", "#B07BFF", "#FF4D3C", "#4D7DFF")
val PEARL = listOf("Akoya" to "#F4F1EA", "Golden" to "#F2C979", "Tahitian" to "#5B6478", "Rose" to "#F6C6CF")
val AURORA_FX = listOf("Borealis" to "#5CFF9D", "Lume" to "#25E0C8", "Dusk" to "#B57BFF", "Ember" to "#FF8A4D")
val GHOST = listOf("Wisp" to "#9DFFCF", "Pumpkin" to "#FF9A3C", "Spectral" to "#9CC8FF")

val DECORATION_OPTIONS: Map<String, List<OptSpec>> = mapOf(
    "lume-ring" to listOf(OptSpec.Hue(), OptSpec.Choice("Style", listOf("Single", "Double", "Halo")), glow()),
    "deep-dash" to listOf(OptSpec.Hue(), OptSpec.Choice("Pattern", listOf("Dashes", "Dots", "Morse")), speed("Spin")),
    "keys-peek" to listOf(OptSpec.Hue("Keys"), OptSpec.Choice("Mood", listOf("Happy", "Sleepy", "Wink"))),
    "dive-bezel" to listOf(OptSpec.Hue("Lume"), OptSpec.Choice("Markings", listOf("First quarter", "All around"))),
    "kelp" to listOf(OptSpec.Hue(), density("Fronds", FEW), speed("Sway")),
    "seagrass" to listOf(OptSpec.Hue(), density("Blades", FEW), speed("Sway")),
    "sea-fan" to listOf(OptSpec.Colour("Colour", SEA_FAN), density("Branches", FEW)),
    "neon-ring" to listOf(OptSpec.Colour("Tubes", NEON), OptSpec.Choice("Hum", listOf("Steady", "Flicker"))),
    "crystal-ring" to listOf(OptSpec.Hue("Crystal"), OptSpec.Choice("Cut", listOf("Clear", "Prism")), glow("Sparkle")),
    "aurora-ring" to listOf(OptSpec.Colour("Palette", AURORA_RING), speed("Flow")),
    "star-chart" to listOf(OptSpec.Hue(), density("Stars", DENSITY), OptSpec.Choice("Lines", listOf("Linked", "Stars only"))),
    "abyss-halo" to listOf(OptSpec.Hue(), glow()),
    "manta" to listOf(OptSpec.Choice("Species", listOf("Reef manta", "Black manta")), OptSpec.Hue("Rim light")),
    "eclipse" to listOf(OptSpec.Hue("Corona"), OptSpec.Choice("Moment", listOf("Totality", "Diamond ring")), glow("Brightness")),
    "circlet" to listOf(OptSpec.Colour("Metal", CIRCLET), OptSpec.Hue("Gems")),
    "pearl-string" to listOf(OptSpec.Colour("Pearls", PEARL)),
    "orrery" to listOf(OptSpec.Hue("Orbit"), OptSpec.Choice("Moons", listOf("One", "Two", "Three"), 1), speed()),
    "jack-o-lantern" to listOf(OptSpec.Choice("Carving", listOf("Grin", "Spooky", "Sweet")), glow("Candle")),
    "bat-halo" to listOf(OptSpec.Choice("Bats", listOf("Three", "Five")), OptSpec.Hue("Moon")),
    "frost-crown" to listOf(OptSpec.Hue("Ice"), density("Crystals", DENSITY)),
)
val EFFECT_OPTIONS: Map<String, List<OptSpec>> = mapOf(
    "bubbles" to listOf(OptSpec.Hue(), density()), "glimmer" to listOf(OptSpec.Hue(), density()), "plankton" to listOf(OptSpec.Hue(), density()),
    "sonar" to listOf(OptSpec.Hue(), speed("Ping rate")), "current" to listOf(OptSpec.Hue(), density("Streams"), speed()),
    "god-rays" to listOf(OptSpec.Hue("Light"), glow("Brightness"), speed("Drift")),
    "keepsake-rain" to listOf(OptSpec.Image("Image"), density("Amount"), speed("Fall speed")),
    "confetti" to listOf(density()), "bioluminescence" to listOf(OptSpec.Hue(), density()), "abyss-snow" to listOf(density(), speed()),
    "shooting-stars" to listOf(OptSpec.Hue("Trails"), density("Stars")),
    "aurora" to listOf(OptSpec.Colour("Palette", AURORA_FX), glow("Brightness"), speed("Flow")),
    "shoal" to listOf(OptSpec.Hue("Fish"), density("School", listOf("Small", "Medium", "Large"))),
    "harmonograph" to listOf(OptSpec.Hue("Ink"), OptSpec.Choice("Interval", listOf("Fifth", "Fourth", "Octave")), speed("Drift")),
    "web-of-trust" to listOf(OptSpec.Hue(), density("Nodes")), "ghost-lights" to listOf(OptSpec.Colour("Colour", GHOST), density()),
    "first-snow" to listOf(density(), speed()),
)
fun optionSpecs(decoration: Boolean, id: String?): List<OptSpec> = if (id == null) emptyList() else (if (decoration) DECORATION_OPTIONS else EFFECT_OPTIONS)[id] ?: emptyList()
val HUE_PRESETS = listOf(172, 200, 222, 262, 300, 340, 18, 44, 140)

/** Option values as the server returns them: key -> Int (or "avatar"/"p_…" for `m`). */
typealias Opts = Map<String, Any>

fun readOpts(stored: JSONObject?, decoration: Boolean, id: String?): Opts {
    if (stored == null) return emptyMap()
    val o = mutableMapOf<String, Any>()
    for (s in optionSpecs(decoration, id)) {
        if (!stored.has(s.key)) continue
        when (s) {
            is OptSpec.Hue -> stored.optInt(s.key, -1).takeIf { it in 0..359 }?.let { o[s.key] = it }
            is OptSpec.Range -> stored.optInt(s.key, 0).takeIf { it in 1..3 }?.let { o[s.key] = it }
            is OptSpec.Choice -> stored.optInt(s.key, -1).takeIf { it in s.choices.indices }?.let { o[s.key] = it }
            is OptSpec.Colour -> stored.optInt(s.key, -1).takeIf { it in s.choices.indices }?.let { o[s.key] = it }
            is OptSpec.Image -> stored.optString(s.key).takeIf { Regex("^(avatar|p_[0-9a-f]{32})$").matches(it) }?.let { o[s.key] = it }
        }
    }
    return o
}

/** Everything the art needs to draw one avatar's decoration + effect. */
data class CosmeticLook(
    val decoration: String? = null, val decoOpts: Opts = emptyMap(), val effect: String? = null, val effectOpts: Opts = emptyMap(),
    val tint: Long? = null,
) {
    companion object {
        /** From a profile payload (own `/auth/me` or `/auth/users/:id`): fields the server always sends. */
        fun of(j: JSONObject?): CosmeticLook {
            if (j == null) return CosmeticLook()
            val deco = j.optString("avatar_decoration").takeIf { it.isNotBlank() && it != "null" }
            val fx = j.optString("profile_effect").takeIf { it.isNotBlank() && it != "null" }
            val co = j.optJSONObject("cosmetic_options")
            val th = j.optJSONObject("profile_theme")
            val tint = matchTint(th?.optString("primary"), th?.optString("accent"))
            return CosmeticLook(deco, readOpts(co?.optJSONObject("d"), true, deco), fx, readOpts(co?.optJSONObject("e"), false, fx), tint)
        }
    }
}

/**
 * Desktop `matchTint` (utils/profileTheme.ts): the "match theme" colour decorations and effects take when no hue
 * option is set — the brighter of the theme's two colours, lifted towards white until its luminance is >= 0.2.
 */
fun matchTint(primary: String?, accent: String?): Long? {
    val re = Regex("^#[0-9a-fA-F]{6}$")
    if (primary == null || accent == null || !re.matches(primary) || !re.matches(accent)) return null
    fun rgb(h: String) = h.substring(1).toLong(16).let { doubleArrayOf(((it shr 16) and 255).toDouble(), ((it shr 8) and 255).toDouble(), (it and 255).toDouble()) }
    fun lum(c: DoubleArray) = c.map { val v = it / 255; if (v <= .03928) v / 12.92 else Math.pow((v + .055) / 1.055, 2.4) }.let { .2126 * it[0] + .7152 * it[1] + .0722 * it[2] }
    fun hex(c: DoubleArray) = c.map { Math.round(it.coerceIn(0.0, 255.0)).toDouble() }.toDoubleArray()
    var c = if (lum(rgb(accent)) >= lum(rgb(primary))) rgb(accent) else rgb(primary)
    var t = .1
    while (lum(c) < .2 && t <= 1) { val k = t; c = hex(DoubleArray(3) { c[it] + (255 - c[it]) * k }); t += .1 }
    return (0xFF000000L or (c[0].toLong() shl 16) or (c[1].toLong() shl 8) or c[2].toLong())
}
