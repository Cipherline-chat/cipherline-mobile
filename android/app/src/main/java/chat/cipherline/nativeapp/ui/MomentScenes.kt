package chat.cipherline.nativeapp.ui

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.withTransform
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

// The 20 full-screen moments, drawn from desktop's beat sheets (`components/moments/views/*.tsx`: the phase windows in each
// doc comment, the shapes from their SVG, the paths from `styles/moment-*.css`). Design units = desktop CSS px; origin = stage centre.

private fun MStage.top() = -H * .47f
private fun MStage.bot() = H * .53f

internal fun DrawScope.momentScene(id: String, m: MStage) {
    withTransform({ translate(0f, m.exitDrop()) }) {
        fade(m.alive()) {
            when (id) {
                "self-friend" -> selfFriend(m)
                "note-to-self" -> noteToSelf(m)
                "echo-everyone" -> echoEveryone(m)
                "self-ping" -> selfPing(m)
                "wish" -> wish(m)
                "volume-ceiling" -> volumeCeiling(m)
                "friends-100" -> school(m)
                "servers-10" -> reef(m)
                "coffee" -> coffee(m)
                "new-year" -> newYear(m)
                "anniversary" -> anniversary(m)
                "self-fan" -> selfFan(m)
                "double-general" -> doubleGeneral(m)
                "revolving-door" -> revolvingDoor(m)
                "first-ban" -> firstBan(m)
                "first-server" -> firstServer(m)
                "call-100" -> call100(m)
                "pi-day" -> piDay(m)
                "leap-day" -> leapDay(m)
                "nye-call" -> nyeCall(m)
                "first-friend" -> firstFriend(m)
            }
        }
    }
}

// ── self-friend ──────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.selfFriend(m: MStage) {
    val t = m.t
    notice(m, -m.W * .3f, m.H * .2f)
    val fly = eInOut(seg(t, 500f, 1750f))
    val fx = lerp(-m.W * .55f, 0f, eInOut(seg(t, 500f, 1750f)))
    val fy = lerp(m.H * .3f, 10f, eOut(seg(t, 500f, 1750f))) - 150f * sin(PI.toFloat() * fly) * (1 - fly * .2f)
    val flutter = sinD(t / 5f) * 9f * (1 - fly)
    val land = seg(t, 1750f, 2050f)
    val squash = if (land in 0.001f..0.999f) 1f + .12f * sinD(land * 180f) else 1f
    fade(clamp01(seg(t, 500f, 700f))) {
        at(fx, fy, flutter, 1f / squash.coerceAtLeast(.9f) * 1f, squash) {
            val flapOpen = eInOut(seg(t, 2300f, 2800f))
            rr(-130f, -84f, 260f, 168f, 10f, mhex("#D8CDB4"))
            // back flap, visible when open
            if (flapOpen > .5f) mfillD("M-130 -84 L0 -170 L130 -84 Z", mhex("#CFC2A6"))
            // Keys peeking over the rim
            if (t > 3950f) { val kp = eOut(seg(t, 3950f, 4350f)); clipRect(-130f, -260f, 130f, -84f + 4f) { keys(m, 78f, -84f + 48f - 62f * kp, 88f, "happy", sway = false) } }
            // the letter rises out
            val lift = eInOut(seg(t, 2800f, 3850f))
            val unfold = eInOut(seg(t, 3000f, 3850f))
            if (lift > 0f) at(0f, -lift * 128f) {
                rr(-104f, -58f, 208f, 118f, 6f, mhex("#FAF6EA"))
                txt(m, "To:", -40f, 40f, 15f, mhex("#6B5B3E"), 500, 2)
                txt(m, "you", -34f, 40f, 17f, mhex("#2A2418"), 700, 1)
                // the top panel folds open: Friend request / From: you
                val ph = 58f * unfold
                if (ph > 4f) { rr(-104f, -58f, 208f, ph, 6f, mhex("#FFFFFF")); fade(unfold) { txt(m, "FRIEND REQUEST", 0f, -58f + ph * .3f, 12f, mhex("#8A7A58"), 700); txt(m, "From:", -40f, -58f + ph * .68f, 15f, mhex("#6B5B3E"), 500, 2); txt(m, "you", -34f, -58f + ph * .68f, 17f, mhex("#2A2418"), 700, 1) } }
            }
            mfillD("M-130 -20 L0 32 L130 -20 L130 74 Q130 84 120 84 L-120 84 Q-130 84 -130 74 Z", mhex("#EDE5D2"))
            ln(-130f, 84f, -12f, 26f, mhex("#D8CDB4"), 2f); ln(130f, 84f, 12f, 26f, mhex("#D8CDB4"), 2f)
            if (flapOpen < .5f) mfillD("M-130 -84 L0 16 L130 -84 Z", mhex("#E4DAC3"))
            // the seal pops at 2.05-2.8
            val sealA = seg(t, 2050f, 2800f)
            if (sealA < .4f) {
                val ss = if (sealA > 0f) 1f + sealA * 2f else 1f
                fade(1f - sealA / .4f) { at(0f, 14f, 0f, ss) { circ(0f, 0f, 17f, MC_FLASH); ring(0f, 0f, 12f, mhex("#C94A3F"), 2f) } }
            }
            if (sealA in 0.001f..0.9f) for (i in 0 until 6) { val a = i * 60f + 15f; val d = 60f * eOut(sealA); fade(1f - sealA) { circ(cosD(a) * d, 14f + sinD(a) * d, 4f, MC_FLASH) } }
        }
    }
    // the stamp lands: "You played yourself."
    val sk = seg(t, 4400f, 4900f)
    if (sk > 0f) fade(clamp01(sk * 3f)) {
        val sc = lerp(1.9f, 1f, eOut(sk))
        at(0f, m.H * .2f + 40f, -7f, sc) {
            val w = min(m.W - 60f, 360f)
            rrs(-w / 2, -30f, w, 60f, 12f, MC_FLASH, 4f)
            txt(m, "You played yourself.", 0f, 0f, 28f, MC_FLASH, 700, 0, w - 24f)
        }
    }
}

// ── note-to-self ─────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.noteToSelf(m: MStage) {
    val t = m.t
    // the Lume swell rolls in (0-0.5)
    val sw = seg(t, 0f, 700f)
    fade(sw * (1f - seg(t, 3000f, 3600f))) {
        for (row in 0..1) {
            val y = 150f + row * 20f
            val ph = t / 900f + row
            mstrokeD("M${-m.W * .6f} ${y} " + (0 until 9).joinToString(" ") { i -> "Q${-m.W * .6f + i * 150f + 75f} ${y + (if ((i % 2) == 0) -1 else 1) * 22f * sin(ph)} ${-m.W * .6f + (i + 1) * 150f} $y" }, MC_LUME.copy(alpha = if (row == 0) .55f else .25f), if (row == 0) 4f else 3f)
        }
    }
    // the bottle bobs up, corks off, sinks away
    val up = eOut(seg(t, 500f, 1700f))
    val sink = eInOut(seg(t, 2500f, 3300f))
    val by = lerp(m.H * .3f, 120f, up) + 70f * sink + sinD(t / 3f) * 6f * up * (1 - sink)
    if (sink < 1f) fade(1f - sink) {
        at(0f, by, sinD(t / 4f) * 4f * (1 - sink)) {
            mfillD("M-12 -80 L12 -80 L12 -42 Q39 -28 39 6 L39 70 Q39 82 27 82 L-27 82 Q-39 82 -39 70 L-39 6 Q-39 -28 -12 -42 Z", MC_LUME.copy(alpha = .16f))
            mstrokeD("M-12 -80 L12 -80 L12 -42 Q39 -28 39 6 L39 70 Q39 82 27 82 L-27 82 Q-39 82 -39 70 L-39 6 Q-39 -28 -12 -42 Z", MC_LUME.copy(alpha = .75f), 3f)
            if (t < 2300f) rr(-21f, 2f, 42f, 64f, 6f, mhex("#F6F1E4"))
            val pop = seg(t, 2000f, 2500f)
            if (pop < 1f) at(0f, -80f - 70f * eOut(pop), 25f * pop) { fade(1f - pop * .6f) { rr(-13f, -12f, 26f, 24f, 5f, mhex("#B8865A")) } } else Unit
            if (t < 2000f) at(0f, -90f) { rr(-13f, -12f, 26f, 24f, 5f, mhex("#B8865A")) }
        }
    }
    // the note slides out and unrolls between its two rods
    val slide = eOut(seg(t, 2300f, 3200f))
    val unroll = eInOut(seg(t, 2800f, 3600f))
    if (slide > 0f) {
        val ny = lerp(40f, -10f, slide)
        val nw = lerp(26f, min(m.W - 50f, 340f), unroll)
        at(0f, ny) {
            rr(-nw / 2, -80f, nw, 190f, 6f, mhex("#F6F1E4"))
            rr(-nw / 2 - 7f, -86f, 14f, 202f, 7f, mhex("#B8865A")); rr(nw / 2 - 7f, -86f, 14f, 202f, 7f, mhex("#B8865A"))
            fade(unroll) {
                txt(m, "Dear me,", 0f, -36f, 24f, mhex("#6B4A2E"), 600, 0, nw - 40f)
                txt(m, "Message delivered.", 0f, 8f, 22f, mhex("#2A2418"), 500, 0, nw - 40f)
            }
            val pk = eOut(seg(t, 4300f, 4800f))
            if (pk > 0f) fade(pk) { txt(m, "Read receipt: also you.", 0f, 62f + 8f * (1 - pk), 22f, MC_FLASH, 700, 0, nw - 36f) }
        }
    }
}

// ── echo-everyone ────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.echoEveryone(m: MStage) {
    val t = m.t
    val ground = seg(t, 0f, 700f)
    fade(ground) { rr(-m.W, 50f, m.W * 2, 400f, 0f, mhex("#3A3052").copy(alpha = .16f)); ln(-m.W, 50f, m.W, 50f, mhex("#B89A66").copy(alpha = .5f), 2f) }
    val words = listOf("@everyone" to 500f, "…everyone" to 1500f, "…one" to 2500f)
    for ((i, w) in words.withIndex()) {
        val k = eOut(seg(t, w.second, w.second + 600f)); if (k <= 0f) continue
        val out = if (i < 2) 1f - .55f * seg(t, words[i + 1].second, words[i + 1].second + 600f) else 1f
        fade(k * out * (1f - i * .25f)) { txt(m, w.first, 0f, -150f + i * 62f + 8f * (1 - k), 54f - i * 8f, MC_TEXT, 600, 0, m.W - 40f) }
    }
    // tumbleweed bounces across 0.9-4.6
    val tw = seg(t, 900f, 4600f)
    if (tw in 0.001f..0.999f) {
        val x = lerp(-m.W / 2f - 60f, m.W / 2f + 60f, tw)
        val y = 20f - abs(sin(tw * 5f * PI.toFloat())) * 70f
        at(x, y, tw * 900f) {
            val c = mhex("#B89A66")
            for (r in listOf(40f)) ring(0f, 0f, r, c, 3.2f)
            mstrokeD("M-36 -10 Q0 -42 36 -8 Q10 40 -32 12 Q-10 -20 26 -20 Q38 16 0 36 Q-28 20 -20 -16", c, 3f)
            mstrokeD("M-26 -24 Q16 -4 20 32 M30 -24 Q-6 0 -22 30", mhex("#9C7F4F"), 3f)
        }
        for (i in 0 until 3) { val dd = frac(tw * 3f + i * .33f); fade(1f - dd) { circ(x - 30f - dd * 50f - i * 14f, 52f - dd * 18f, 5f - dd * 3f, mhex("#B89A66")) } }
    }
    for ((i, at0) in listOf(2100f, 3500f).withIndex()) {
        val k = seg(t, at0, at0 + 900f); if (k in 0.001f..0.999f) fade(sin(k * PI.toFloat())) { txt(m, "chirp.", if (i == 0) -m.W * .28f else m.W * .26f, 20f - 34f * k, 16f, MC_MUTED, 500) }
    }
    punch(m, "It’s just you in here.", 0f, 120f, 3600f, 30f, MC_LUME, m.W - 36f)
}

// ── self-ping ────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.selfPing(m: MStage) {
    val t = m.t
    val homeY = m.H * .3f
    val appear = eBack(seg(t, 0f, 500f))
    val trip = seg(t, 500f, 2900f)
    fun pos(k: Float): Triple<Float, Float, Float> {
        // keyframes (0, 40, 50, 60, 100 %) of mo-sp-fly, scaled to the phone
        val up = homeY + 20f
        val kx = floatArrayOf(0f, -40f, 40f, 120f, 0f); val ky = floatArrayOf(8f, -up * .9f, -up * 1.0f, -up * .9f, 0f); val kr = floatArrayOf(0f, -20f, 160f, 340f, 720f); val kk = floatArrayOf(0f, .4f, .5f, .6f, 1f)
        var i = 0; while (i < 3 && k > kk[i + 1]) i++
        val f = eInOut((k - kk[i]) / (kk[i + 1] - kk[i]))
        return Triple(lerp(kx[i], kx[i + 1], f), lerp(ky[i], ky[i + 1], f), lerp(kr[i], kr[i + 1], f))
    }
    for (tr in 0..1) {
        val lag = .04f + tr * .04f
        if (trip > lag && trip < 1f) { val (x, y, r) = pos(trip - lag); fade((1f - trip) * .6f) { at(x, homeY + y, r) { circ(0f, 0f, 36f, MC_LUME.copy(alpha = if (tr == 0) .35f else .18f)) } } }
    }
    val (dx, dy, dr) = if (trip > 0f) pos(trip) else Triple(0f, 8f, 0f)
    val land = seg(t, 2900f, 3250f)
    val sq = if (land in 0.001f..0.999f) 1f + .3f * sinD(land * 180f) else 1f
    val sc = if (t < 500f) appear else 1f
    at(dx, homeY + dy, dr, sc * sq, sc / (if (sq > 1f) 1.2f else 1f)) {
        circ(0f, 0f, 38f, MC_LUME)
        at(0f, 0f, -dr) { txt(m, "@", 0f, 2f, 42f, MC_ABYSS, 700) }
    }
    for (r in 0..1) { val k = seg(t, 2900f + r * 180f, 4000f + r * 180f); if (k in 0.001f..0.999f) fade(1f - k) { ring(0f, homeY, 40f * (1f + k * 1.6f), MC_LUME, 3f) } }
    pill(m, spans("Ping!" to true, " …it was you." to false), homeY - 90f, 2950f)
}

// ── wish ─────────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.wish(m: MStage) {
    val t = m.t
    val x0 = -m.W * .48f; val y0 = m.top() + m.H * .13f; val x1 = m.W * .44f; val y1 = m.top() + m.H * .35f
    val glints = listOf(-28f to -30f, -14f to -26f, 0f to -22f, 14f to -18f, 28f to -14f)
    for ((i, g) in glints.withIndex()) {
        val k = seg(t, 850f + i * 300f, 850f + i * 300f + 1800f); if (k <= 0f || k >= 1f) continue
        val a = if (k < .15f) k / .15f else 1f - (k - .15f) / .85f * .9f
        fade(a) { circ(m.vw * g.first, m.vh * g.second + 26f * k, 6f * (if (k < .15f) 1.4f * k / .15f else 1.4f - k), mhex("#FFE9AA")) }
    }
    val f = seg(t, 0f, 2500f)
    if (f > 0f && f < 1f) {
        val mv = if (f < .2f) 0f else eInOut((f - .2f) / .8f)
        val x = lerp(x0, x1, mv); val y = lerp(y0, y1, mv)
        val a = if (f < .2f) f / .2f else if (f > .9f) (1f - f) / .1f else 1f
        val tail = if (t < 500f) 0f else lerp(.05f, 1f, eOut(seg(t, 500f, 1100f))) * (1f - .4f * seg(t, 1100f, 2500f))
        fade(a) {
            at(x, y, 10f) {
                // the tail streams behind (to the upper left along the path)
                val tl = 460f * tail
                drawRect(androidx.compose.ui.graphics.Brush.horizontalGradient(listOf(Color(0x00FFC94D), Color(0x8CFFE9AA), Color(0xFFFFF6D6)), startX = -tl, endX = 0f), topLeft = Offset(-tl, -5f), size = androidx.compose.ui.geometry.Size(tl, 10f))
                at(0f, 0f, 300f * f, if (f < .2f) .3f + f / .2f * .7f else 1f) {
                    mfillD("M0 -34 L4.8 -9.6 L24 0 L4.8 9.6 L0 34 L-4.8 9.6 L-24 0 L-4.8 -9.6 Z".let { "M0 -34 L6.8 -6.8 L34 0 L6.8 6.8 L0 34 L-6.8 6.8 L-34 0 L-6.8 -6.8 Z" }, mhex("#FFF6D6")); circ(0f, 0f, 10f, MC_GLOW)
                }
            }
        }
    }
    pill(m, spans("11:11" to true, " — make a wish." to false), -m.H * .04f, 2100f, 26f)
}

// ── volume-ceiling ───────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.volumeCeiling(m: MStage) {
    val t = m.t
    val peek = eOut(seg(t, 0f, 500f)); val pop = eBack(seg(t, 500f, 950f)); val duck = eInOut(seg(t, 5300f, 5900f))
    val baseY = m.H * .3f
    val up = (lerp(120f, 70f, peek) * (1 - pop) + 0f * pop) // head peeking from below at first
    val y = baseY + 90f * (1f - max(peek * .5f, pop)) * (1f - 0f) - 0f + 140f * duck
    val trem = if (t > 800f && t < 5300f) sinD(t * 1.5f) * 2.2f else 0f
    for (i in 0..2) for (side in listOf(-1f, 1f)) {
        val k = frac((t - 800f) / 1100f + i * .33f); if (t < 800f || t > 3000f) continue
        fade((1f - k) * .9f) { at(side * (95f + k * 70f), y - 20f) { mstrokeD(if (side < 0) "M10 -34 Q-10 0 10 34" else "M-10 -34 Q10 0 -10 34", MC_GLOW, 5f) } }
    }
    at(trem, y) {
        withTransform({ scale(1.36f, 1.36f, Offset.Zero) ; translate(-55f, -46f) }) {
            ln(46f, 54f, 46f, 74f, MC_LUME, 13f); ln(64f, 54f, 64f, 74f, MC_LUME, 13f)
            mstrokeD("M30 54 Q10 50 14 30 Q16 20 24 22", MC_LUME, 13f); mstrokeD("M80 54 Q100 50 96 30 Q94 20 86 22", MC_LUME, 13f)
            mfillD("M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z", MC_LUME)
            mstrokeD("M37 33 L45 37 L37 41", MC_ABYSS, 3.5f); mstrokeD("M73 33 L65 37 L73 41", MC_ABYSS, 3.5f); mstrokeD("M48 46 Q55 42 62 46", MC_ABYSS, 3.5f)
        }
    }
    pill(m, spans("200%" to true, " is the ceiling." to false), y - 150f, 1300f)
    @Suppress("UNUSED_VARIABLE") val unused = up
}

// ── friends-100 / school ────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.school(m: MStage) {
    val t = m.t
    notice(m, 0f, 0f)
    val colors = listOf(MC_LUME, mhex("#3BEAD6"), mhex("#12B79F"), MC_GLOW, MC_BLUE)
    val spin = (t - 500f) / 1000f * 14f
    val scatter = eIn(seg(t, 7800f, 8500f))
    val sc = min(1f, m.W / 520f) * 1.05f
    for (i in 0 until 100) {
        val ring = i % 3
        val a0 = i * 3.6f + ring * 1.2f
        val r = (190f + ring * 38f) * sc
        val d = 500f + ((i * 37) % 23) * 22f
        val arrive = eOut(seg(t, d, d + 1900f))
        if (arrive <= 0f) continue
        val a = a0 + spin * (1f - .8f * seg(t, 2900f, 6800f)) + (1f - arrive) * 170f
        val rad = lerp(m.W.coerceAtLeast(m.H) * .8f, r, arrive) + scatter * m.H
        val fs = (.8f + ((i * 13) % 5) * .1f) * 1.3f
        val px = cosD(a) * rad; val py = sinD(a) * rad * .92f
        at(px, py, a + 90f, fs) {
            fade(arrive) {
                val c = colors[(i * 7) % colors.size]
                mfillD("M0 -9 Q7 -2 4 8 L0 5 L-4 8 Q-7 -2 0 -9 Z", c)
                circ(0f, -4f, 1.1f, MC_ABYSS)
            }
        }
    }
    punch(m, "100", 0f, -22f, 2400f, 88f, MC_LUME)
    punch(m, "friends. That’s officially a school.", 0f, 52f, 2700f, 26f, MC_TEXT, m.W - 30f)
}

// ── servers-10 / reef ───────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.reef(m: MStage) {
    val t = m.t
    val shapes = listOf("M30 120 L30 70 Q30 50 16 40 L16 18 M30 70 Q30 52 44 44 L44 10 M16 40 L6 30 M44 44 L56 34", "M30 120 L30 30 M30 80 L12 60 L12 36 M30 64 L48 46 L48 22 M30 46 L40 30", "M30 120 Q28 90 20 76 Q10 60 14 40 M24 84 Q40 70 42 50 Q44 34 36 20 M42 56 Q54 48 52 34")
    val cols = listOf(MC_LUME, MC_FLASH, MC_GLOW, MC_BLUE, MC_PINK)
    val sink = eInOut(seg(t, 7300f, 8000f))
    val floorY = m.bot() + 20f + sink * 300f
    for (i in 0 until 10) {
        val g = eOut(seg(t, 500f + i * 170f, 500f + i * 170f + 900f)); if (g <= 0f) continue
        val h = .75f + ((i * 7) % 5) * .12f
        val x = (-44f + i * 9.6f) * m.vw
        at(x, floorY, 0f, 1.5f * min(1f, m.W / 480f) * h, 1.5f * min(1f, m.W / 480f) * h * g) {
            withTransform({ translate(-30f, -120f) }) { mstrokeD(shapes[i % 3], cols[i % 5], 9f) }
        }
    }
    for (i in 0 until 14) {
        val x = (-42f + i * 6.3f) * m.vw; val d = 500f + ((i * 263) % 3400)
        val k = frac((t - d) / 2600f); if (t < d) continue
        fade(sin(k * PI.toFloat()) * .7f) { ring(x, floorY - k * m.H * .6f, (8 + (i % 4) * 4) / 2f, mhex("#BDEBFF"), 2f) }
    }
    punch(m, "Ten servers.", 0f, -50f, 2400f, 44f, MC_TEXT)
    punch(m, "You’ve built a reef.", 0f, 8f, 2750f, 30f, MC_LUME)
}

// ── coffee ───────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.coffee(m: MStage) {
    val t = m.t
    notice(m, m.W * .3f, -m.H * .1f)
    val inK = eOut(seg(t, 500f, 1900f)); val outK = eInOut(seg(t, m.exitAt, m.exitAt + m.exitDur))
    val x = lerp(m.W * .75f, 0f, inK) + outK * m.W * .6f
    val bob = if (t in 1900f..6300f) -6f - 6f * sinD(((t - 1900f) / 1100f) * 180f + 270f) else 0f
    at(x, -50f + bob, lerp(-8f, 0f, inK) + outK * 6f) {
        keys(m, 0f, 0f, 150f, "happy")
        val off = eBack(seg(t, 1800f, 2300f))
        at(-80f - 14f * off, 52f, lerp(14f, -6f, off)) {
            for (i in 0..2) {
                val k = frac(((t - 600f - i * 500f) / 1600f)); if (t < 600f + i * 500f || t > 6300f) continue
                fade(sin(k * PI.toFloat()) * .7f) { mstrokeD("M${8 + i * 12f} ${10 - 26f * k} Q${i * 12f} ${-8 - 26f * k} ${8 + i * 12f} ${-20 - 26f * k}", mhex("#F4F7FF"), 3f) }
            }
            withTransform({ translate(-40f, -35f); scale(1.25f, 1.25f, Offset.Zero) }) {
                mstrokeD("M46 16 Q62 16 60 30 Q58 42 44 40", MC_TEXT, 6f, false)
                mfillD("M4 8 L48 8 L44 50 Q43 54 38 54 L14 54 Q9 54 8 50 Z", MC_TEXT)
                mstrokeD("M8 14 L44 14", mhex("#6B4A2E"), 5f, false)
                mfillD("M17 30 Q26 22 35 30 Q26 42 17 30", MC_LUME)
            }
        }
    }
    pill(m, spans("Twelve hours straight. " to false, "Coffee’s on Keys." to true), -m.H * .22f, 2200f, 22f)
}

// ── new-year (underwater fireworks) ─────────────────────────────────────────────────────────────────────────────

private fun DrawScope.newYear(m: MStage) {
    val t = m.t
    val bursts = listOf(Triple(-26f, -18f, MC_LUME) to 100f, Triple(22f, -26f, MC_GLOW) to 850f, Triple(-6f, -34f, MC_PINK) to 1600f, Triple(30f, 4f, MC_BLUE) to 2300f)
    for ((b, d) in bursts) {
        val bx = b.first * m.vw; val by = b.second * m.vh; val c = b.third
        val rise = seg(t, d, d + 1000f)
        if (rise in 0.001f..0.999f) { val e = eIn(rise); fade(1f - rise * .3f) { ring(bx + sinD(rise * 1080f) * 6f, lerp(m.bot(), by, e), 8f, c, 3f) } }
        val k = seg(t, d + 1000f, d + 3400f)
        if (k > 0f && k < 1f) {
            val e = eOut(min(1f, k * 2.2f))
            for (j in 0 until 14) {
                val a = j * (360f / 14f)
                val r = 110f * e
                fade((1f - k) * (1f - k)) { circ(bx + cosD(a) * r, by + sinD(a) * r + 70f * k * k, 5f * (1f - k * .5f), c); circ(bx + cosD(a) * r * .6f, by + sinD(a) * r * .6f + 40f * k * k, 3f, c) }
            }
            if (k < .12f) fade(1f - k / .12f) { circ(bx, by, 40f * (k / .12f), Color.White.copy(alpha = .6f)) }
        }
    }
    punch(m, "Happy New Year!", 0f, 20f, 1600f, 46f, MC_GLOW, m.W - 30f)
    punch(m, "Fireworks, but underwater.", 0f, 76f, 2000f, 26f, MC_TEXT, m.W - 30f)
}

// ── anniversary ─────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.anniversary(m: MStage) {
    val t = m.t
    val lead = seg(t, 0f, 600f)
    if (lead in 0.001f..0.999f && t < 500f) fade(sin(lead * PI.toFloat())) { ring(0f, lerp(m.H * .4f, 60f, lead) + sinD(t) * 4f, 10f, mhex("#BDEBFF"), 2.5f) }
    val up = eOut(seg(t, 500f, 1500f)); val sink = eInOut(seg(t, 7800f, 8500f))
    val dy = (1f - up) * (m.H * .45f) + sink * (m.H * .5f)
    if (up > 0f) at(-60f, 30f + dy) {
        withTransform({ translate(-80f, -75f) }) {
            // the flame is a bubble that wobbles and sheds bubbles (1.5-6.5)
            val fk = seg(t, 1500f, 6500f)
            if (fk > 0f && fk < 1f) { val wob = sinD(t / 3f) * 3f; ring(80f + wob, 8f - 2f * sinD(t / 2f), 7f, mhex("#BDEBFF"), 2.5f); circ(80f + wob, 8f, 3f, MC_GLOW) }
            else if (fk >= 1f) { ring(80f, 8f, 7f, mhex("#BDEBFF"), 2.5f) }
            for (i in 0 until 5) { val k = frac((t - 1600f - i * 600f) / 2600f); if (t < 1600f || t > 6500f) continue; fade(1f - k) { ring(80f + sinD(k * 540f + i * 70f) * 12f, 4f - k * 120f, 3f + i % 2, mhex("#BDEBFF"), 1.6f) } }
            rr(76f, 16f, 8f, 34f, 3f, MC_TEXT); rr(14f, 50f, 132f, 44f, 10f, MC_PINK)
            mfillD("M14 64 Q30 78 46 64 Q62 78 78 64 Q94 78 110 64 Q126 78 146 64 L146 60 L14 60 Z", MC_TEXT)
            rr(4f, 90f, 152f, 52f, 12f, MC_LUME); circ(34f, 116f, 5f, MC_GLOW); circ(80f, 120f, 5f, MC_GLOW); circ(126f, 116f, 5f, MC_GLOW); rr(0f, 138f, 160f, 10f, 5f, MC_MUTED)
        }
    }
    val kk = eBack(seg(t, 1200f, 1800f))
    if (kk > 0f) keys(m, 80f, 50f + dy + (1f - kk) * 90f, 112f, "happy", party = true, waveArm = if (t in 1800f..5000f) 1f else 0f)
    punch(m, "Happy Cipherversary.", 0f, -120f, 1700f, 38f, MC_TEXT, m.W - 24f)
    punch(m, "Thanks for sticking around.", 0f, -70f, 2150f, 24f, MC_GLOW, m.W - 24f)
}

// ── self-fan ─────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.selfFan(m: MStage) {
    val t = m.t
    for (i in 0 until 12) {
        val x = (-260f + i * 47f) * min(1f, m.W / 520f); val d = (i * 311) % 3600 + 0f
        val k = frac((t - d) / 3200f); if (t < d) continue
        fade(sin(k * PI.toFloat()) * .85f) {
            val y = m.bot() - k * m.H * .75f; val xx = x + sinD(k * 540f + i * 40f) * 14f
            when (i % 3) {
                0 -> at(xx, y) { mfillD("M0 10 C-10 2 -12 -3 -9 -7 C-6 -11 -2 -9 0 -6 C2 -9 6 -11 9 -7 C12 -3 10 2 0 10 Z", MC_FLASH) }
                1 -> at(xx, y) { mfillD("M0 -12 L3 -4 L11 -4 L5 1 L7 9 L0 4 L-7 9 L-5 1 L-11 -4 L-3 -4 Z", MC_GLOW) }
                else -> ring(xx, y, 9f, MC_LUME, 3f)
            }
        }
    }
    val up = eOut(seg(t, 500f, 1300f)); val down = eInOut(seg(t, 6500f, 7100f))
    val ky = 50f + (1f - up) * m.H * .4f + down * m.H * .4f
    keys(m, 0f, ky, 140f, "happy")
    val swing = eBack(seg(t, 1200f, 1700f))
    if (swing > 0f) {
        val wave = if (t > 1700f && t < 4700f) sinD((t - 1700f) / 1500f * 360f * 1.5f) * 18f else 0f
        at(46f, ky - 20f, -30f + 30f * swing + wave, swing) {
            withTransform({ translate(-11.5f, -140f) }) {
                rr(8f, 10f, 7f, 138f, 3.5f, mhex("#C9A06A"))
                mfillD("M15 16 L166 52 L15 88 Z", MC_FLASH); mfillD("M15 16 L33 20.3 L33 83.7 L15 88 Z", MC_GLOW); mstrokeD("M15 16 L166 52 L15 88", mhex("#C94A3F"), 2f)
                txt(m, "#1 FAN", 90f, 52f, 19f, MC_TEXT, 700); circ(11.5f, 9f, 7f, MC_GLOW)
            }
        }
    }
    pill(m, spans("Your biggest fan. " to false, "(It’s you.)" to true), -m.H * .22f, 2000f, 22f)
}

// ── double-general ──────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.sign(m: MStage) {
    rr(-7f, -50f, 14f, 100f, 4f, mhex("#5B6788")); rr(-85f, -75f, 170f, 60f, 14f, mhex("#1C2542")); rrs(-85f, -75f, 170f, 60f, 14f, mhex("#2A3558"), 3f)
    txt(m, "# general", 0f, -45f, 28f, MC_TEXT, 600)
}
private fun DrawScope.doubleGeneral(m: MStage) {
    val t = m.t
    notice(m, 0f, 0f)
    val inK = eOut(seg(t, 500f, 1500f)); val spring = eBack(seg(t, 1500f, 1800f))
    val out = eInOut(seg(t, m.exitAt, m.exitAt + m.exitDur))
    val gap = lerp(m.W * .75f, 70f, inK) + 24f * spring + out * 80f
    val look = if (t in 1900f..3900f) sinD((t - 1900f) / 2000f * 360f * 2f) * 6f else 0f
    val shrug = if (t > 3200f && t < 3900f) -10f * sinD((t - 3200f) / 700f * 180f) else 0f
    at(-gap, 40f + shrug, look) { sign(m) }
    at(gap, 40f + shrug, -look) { sign(m) }
    val bonk = seg(t, 1500f, 2000f); if (bonk in 0.001f..0.999f) fade(1f - bonk) { txt(m, "!", 0f, -80f - bonk * 30f, 64f, MC_FLASH, 700) }
    pill(m, spans("#general" to true, ", meet " to false, "#general" to true, "." to false), -m.H * .2f, 2100f, 24f)
}

// ── revolving-door ──────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.revolvingDoor(m: MStage) {
    val t = m.t
    val show = seg(t, 0f, 500f)
    fade(show) {
        at(0f, 0f) {
            rr(-114f, -110f, 228f, 256f, 10f, mhex("#1C2542").copy(alpha = .85f)); rrs(-114f, -110f, 228f, 256f, 10f, MC_BORDER, 4f)
            mfillD("M-120 -104 Q0 -150 120 -104 L120 -96 L-120 -96 Z", mhex("#243056"))
            rr(-8f, -96f, 16f, 242f, 0f, mhex("#5B6788"))
            val spin = if (t < 1300f) 0f else eInOut(seg(t, 1300f, 3100f)) * 360f
            for (i in 0..3) { val a = spin + i * 90f; val w = cosD(a); ln(0f, -90f, 0f, 130f, mhex("#9AD9E8").copy(alpha = .5f), 5f); at(0f, 20f, 0f, w.coerceIn(-1f, 1f).let { abs(it) }.coerceAtLeast(.05f), 1f) { rr(-52f, -110f, 52f, 220f, 6f, mhex("#BDEBFF").copy(alpha = .14f)) } }
        }
    }
    // Keys scoots in at the left, comes straight back out the same side, dizzy
    val inK = eInOut(seg(t, 500f, 1500f)); val outK = eOut(seg(t, 2800f, 3300f))
    val kx = lerp(-m.W * .55f, -20f, inK) * (1f - outK) + lerp(-20f, -m.W * .32f, outK) * outK
    val wob = if (t in 3300f..4400f) sinD((t - 3300f) / 1100f * 720f) * 8f else 0f
    fade(if (t in 1500f..2800f) .25f else 1f) { keys(m, kx, 50f, 110f, "awake", sway = false, rot = wob) }
    if (t in 3300f..4400f) for (i in 0..2) { val a = t / 3f + i * 120f; fade(.9f) { star4(kx + cosD(a) * 40f, 5f + sinD(a) * 10f, 8f, MC_GLOW) } }
    pill(m, spans("Welcome back. " to false, "That was quick." to true), -m.H * .2f, 3100f, 24f)
}

// ── first-ban ───────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.firstBan(m: MStage) {
    val t = m.t
    val show = seg(t, 0f, 500f)
    // the (generic) member silhouette floats away bubbled after the gavel falls (1.5-3.6)
    val fl = eInOut(seg(t, 1500f, 3600f))
    fade(show * (1f - .85f * seg(t, 3000f, 3700f))) {
        at(-100f + fl * 20f, 20f - fl * 150f) {
            circ(0f, 0f, 38f, mhex("#1C2542")); circ(0f, -9f, 13f, mhex("#5B6788"))
            mfillD("M-23 26 Q0 -2 23 26 Q12 36 0 36 Q-12 36 -23 26 Z", mhex("#5B6788"))
            if (t > 1450f) fade(eOut(seg(t, 1500f, 1900f))) { ring(0f, 0f, 46f, mhex("#BDEBFF"), 3f); circ(-14f, -20f, 6f, Color.White.copy(alpha = .35f)) }
        }
    }
    fade(show) { at(60f, 70f) { rr(-80f, -14f, 160f, 34f, 10f, mhex("#6B4A2E")); rr(-70f, -20f, 140f, 14f, 7f, mhex("#9A6E46")) } }
    // the gavel winds back (0.5-1.25), BANG (1.25-1.45)
    val wind = eInOut(seg(t, 500f, 1250f)); val bang = eIn(seg(t, 1250f, 1450f))
    val rot = lerp(lerp(-14f, -62f, wind), 6f, bang)
    fade(show) { at(70f, 50f, rot) { withTransform({ translate(-212f, -35f) }) { rr(80f, 27f, 180f, 16f, 8f, mhex("#9A6E46")); rr(0f, 0f, 80f, 70f, 12f, mhex("#B8865A")); rr(0f, 12f, 80f, 9f, 0f, MC_GLOW); rr(0f, 49f, 80f, 9f, 0f, MC_GLOW) } } }
    val sh = seg(t, 1450f, 2400f)
    if (sh in 0.001f..0.999f) for (r in 0..1) { val k = clamp01(sh * 1.3f - r * .2f); fade(1f - k) { ring(60f, 56f, 20f + k * 150f, MC_GLOW, 4f) } }
    if (sh in 0.001f..0.999f) for (i in 0 until 8) { val a = i * 45f + 10f; val d = 20f + 90f * eOut(sh); fade(1f - sh) { ring(60f + cosD(a) * d, 56f + sinD(a) * d - 10f, 6f, mhex("#BDEBFF"), 2f) } }
    pill(m, spans("Justice has been served." to false), -m.H * .18f, 2600f, 24f)
}

// ── first-server ────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.firstServer(m: MStage) {
    val t = m.t
    notice(m, 0f, 40f)
    punch(m, "Your first server.", 0f, -170f, 2500f, 30f, MC_TEXT, m.W - 24f)
    val rise = eOut(seg(t, 500f, 1400f))
    if (rise > 0f) at(0f, 70f + (1f - rise) * 90f, 0f, rise) {
        mfillD("M-120 -14 Q-118 30 0 40 Q118 30 120 -14 Q0 20 -120 -14 Z", mhex("#7B5A3A"))
        ov(-120f, -26f, 240f, 52f, mhex("#F2D49B"))
        ov(-104f, -18f, 208f, 36f, mhex("#E7C58A").copy(alpha = .55f))
    }
    val drop = seg(t, 1200f, 1900f)
    if (drop > 0f) { val y = lerp(-240f, 6f, eIn(min(1f, drop * 1.3f))); val sq = if (drop > .75f) 1f - .16f * sinD((drop - .75f) / .25f * 180f) else 1f; at(-30f, y - 30f, 0f, 1f / sq, sq) { keys(m, 0f, 0f, 92f, "happy", sway = drop >= 1f) } }
    // flag: pole grows, cloth unfurls and waves (1.9-2.8)
    val pole = eOut(seg(t, 1900f, 2400f)); val cloth = eOut(seg(t, 2300f, 2800f))
    if (pole > 0f) at(40f, 40f) {
        rr(-2.5f, -110f * pole, 5f, 110f * pole, 2f, mhex("#C9A06A"))
        if (cloth > 0f) at(2f, -108f, 0f, cloth, 1f) { val wv = sinD(t / 3f) * 5f; run { mfillD("M0 0 L70 ${wv} L58 22 L70 ${44f + wv} L0 44 Z", MC_LUME); circ(22f, 22f, 9f, MC_ABYSS); rr(20f, 16f, 4f, 14f, 2f, MC_LUME) } }
    }
    // signpost with one tally mark
    val sg = eOut(seg(t, 2500f, 3000f))
    if (sg > 0f) fade(sg) { at(-110f, 20f) { rr(-3f, -10f, 6f, 50f, 3f, mhex("#6B4A2E")); rr(-33f, -50f, 66f, 44f, 8f, mhex("#B8865A")); rr(-29f, -46f, 58f, 36f, 5f, mhex("#E7C593")); ln(0f, -40f, 0f, -16f, mhex("#6B4A2E"), 4f) } }
    pill(m, spans("Population: 1." to false), 150f, 2900f, 26f)
}

// ── call-100 ────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.call100(m: MStage) {
    val t = m.t
    val y0 = -m.H * .22f
    punch(m, "Your 100th call.", 0f, y0 - 90f, 2600f, 26f, MC_MUTED)
    val pop = eBack(seg(t, 0f, 500f))
    at(0f, y0, 0f, pop) {
        rr(-100f, -58f, 200f, 116f, 18f, MC_DEEP); rrs(-100f, -58f, 200f, 116f, 18f, MC_BORDER, 2f)
        // three columns: 0/1 -> 1, 9/0 -> 0, 7/8/9/0 -> 0
        val c1 = seg(t, 1950f, 2250f); val c2 = seg(t, 1950f, 2250f); val c3 = seg(t, 500f, 2250f)
        val h = if (t >= 2200f) "1" else "0"
        val tt = if (t >= 2200f) "0" else if (t >= 1850f) "9" else "9"
        val o = if (t >= 2200f) "0" else listOf("7", "8", "9")[min(2, floor(seg(t, 500f, 2200f) * 3f).toInt())]
        val gold = if (t >= 2200f) MC_GLOW else MC_TEXT
        txt(m, h, -56f, 0f, 76f, if (h == "1") gold else MC_TEXT, 700); txt(m, tt, 0f, 0f, 76f, MC_TEXT, 700); txt(m, o, 56f, 0f, 76f, MC_TEXT, 700)
        @Suppress("UNUSED_VARIABLE") val u = c1 + c2 + c3
    }
    val burst = seg(t, 2200f, 2900f)
    if (burst in 0.001f..0.999f) {
        fade(1f - burst) { ring(0f, y0, 60f + 100f * eOut(burst), MC_LUME, 3f) }
        for (i in 0 until 10) { val a = i * 36f + 12f; val d = 70f + 80f * eOut(burst); fade(1f - burst) { circ(cosD(a) * d, y0 + sinD(a) * d, 4f, listOf(MC_LUME, MC_GLOW, MC_PINK, MC_BLUE)[i % 4]) } }
    }
    val mic = eBack(seg(t, 2600f, 3100f))
    if (mic > 0f) at(150f, y0 + 4f, if (t in 3100f..3500f) sinD((t - 3100f) * 2f) * 10f else 0f, mic) {
        withTransform({ translate(-24f, -30f) }) { rr(16f, 2f, 16f, 30f, 8f, MC_MUTED); mstrokeD("M8 26 Q8 44 24 44 Q40 44 40 26", MC_MUTED, 4.5f); mstrokeD("M24 44 V54 M15 55 H33", MC_MUTED, 4.5f); ln(6f, 6f, 42f, 52f, MC_FLASH, 6f) }
    }
    pill(m, spans("100 calls. Somebody was on mute." to false), y0 + 96f, 2900f, 22f)
}

// ── pi-day ───────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.piDay(m: MStage) {
    val t = m.t
    notice(m, m.W * .35f, 20f)
    punch(m, "3/14, 1:59.", 0f, -190f, 2600f, 28f, MC_MUTED)
    val roll = eOut(seg(t, 500f, 1900f))
    val px = lerp(m.W * .75f, 0f, roll)
    // the digits of pi ring around it
    val ringK = eOut(seg(t, 1800f, 2400f))
    if (ringK > 0f) fade(ringK) {
        val pi = "3.14159265358979323846264338327950288419"
        val turn = (t - 1800f) / 60000f * 360f
        for ((i, ch) in pi.withIndex()) { val a = i * (360f / pi.length) - 90f + turn; txt(m, ch.toString(), cosD(a) * 110f * lerp(1.4f, 1f, ringK), 20f + sinD(a) * 110f * lerp(1.4f, 1f, ringK), 17f, MC_LUME, 700) }
    }
    at(px, 20f, -(1f - roll) * 540f) {
        circ(0f, 0f, 62f, mhex("#C2415A")); circ(0f, 0f, 40f, mhex("#E0627C").copy(alpha = .55f * 1f))
        val wedgeTop = "M0 0 L23.7 -57.3 A62 62 0 1 0 57.3 -23.7 Z"
        mfillD(wedgeTop, mhex("#E3B26B")); dashD("M23.7 -57.3 A62 62 0 1 0 57.3 -23.7", mhex("#C98B3F"), 8f, 9f, 6f)
    }
    val sl = eOut(seg(t, 2300f, 3000f))
    if (sl > 0f) at(px + 70f * sl, 20f - 30f * sl) { mfillD("M0 0 L23.7 -57.3 A62 62 0 0 1 57.3 -23.7 Z", mhex("#E3B26B")); dashD("M23.7 -57.3 A62 62 0 0 1 57.3 -23.7", mhex("#C98B3F"), 8f, 9f, 6f) }
    for (i in 0..1) { val k = frac((t - 2300f - i * 600f) / 1700f); if (t > 2300f) fade(sin(k * PI.toFloat()) * .7f) { mstrokeD("M${90f + i * 22f} ${-30f - 34f * k} Q${82f + i * 22f} ${-48f - 34f * k} ${90f + i * 22f} ${-62f - 34f * k}", MC_TEXT, 3f) } }
    val kk = eBack(seg(t, 1400f, 2000f)); if (kk > 0f) keys(m, -100f, 40f + (1f - kk) * 80f, 104f, "happy", waveArm = if (t > 2000f && t < 5000f) 1f else 0f)
    pill(m, spans("Happy Pi Day. Keys brought pie." to false), 150f, 2600f, 24f)
}

// ── leap-day ─────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.leapDay(m: MStage) {
    val t = m.t
    notice(m, 0f, 0f)
    val pop = eBack(seg(t, 0f, 500f))
    val flip = eInOut(seg(t, 1500f, 2200f))
    at(0f, -20f, 0f, pop) {
        rr(-100f, -115f, 200f, 230f, 14f, mhex("#F4F7FF")); rr(-100f, -115f, 200f, 44f, 14f, MC_FLASH)
        for (i in 0..3) circ(-66f + i * 44f, -118f, 6f, MC_DEEP)
        fun page(num: String, sc: Float) { at(0f, 0f, 0f, 1f, sc) { txt(m, "FEBRUARY", 0f, -48f, 22f, MC_FLASH, 700); txt(m, num, 0f, 30f, 110f, MC_ABYSS, 700) } }
        if (flip < .5f) page("28", 1f - flip * 2f) else page("29", (flip - .5f) * 2f)
        if (flip >= 1f) for ((i, s) in listOf(-98f to -46f, 98f to -34f, -86f to 60f, 92f to 70f).withIndex()) { val k = seg(t, 1950f + i * 60f, 2500f + i * 60f); fade(sin(k * PI.toFloat())) { star4(s.first, s.second - 5f, 11f, MC_GLOW) } }
    }
    val jump = seg(t, 2200f, 3100f)
    if (jump > 0f) {
        val x = lerp(-m.W * .6f, -10f, eInOut(jump)); val y = lerp(60f, -150f, eOut(jump)) - 140f * sin(PI.toFloat() * jump)
        val sq = if (jump > .85f) 1f - .18f * sinD((jump - .85f) / .15f * 180f) else 1f
        at(x, y - 25f, 0f, 1f / sq, sq) {
            ov(-30f, -15f, 60f, 30f, mhex("#4ADE80"))
            ov(-19f, -3f, 38f, 16f, mhex("#B6F2C9"))
            circ(-14f, -18f, 11f, mhex("#4ADE80")); circ(14f, -18f, 11f, mhex("#4ADE80")); circ(-14f, -19f, 7f, MC_TEXT); circ(14f, -19f, 7f, MC_TEXT); circ(-13f, -18f, 3.4f, MC_ABYSS); circ(15f, -18f, 3.4f, MC_ABYSS)
            mstrokeD("M-12 -2 Q0 6 12 -2", mhex("#1F7A44"), 2.6f)
        }
    }
    pill(m, spans("Bonus day. Try not to waste it." to false), 170f, 2600f, 24f)
}

// ── nye-call ─────────────────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.nyeCall(m: MStage) {
    val t = m.t
    val spots = listOf(Triple(-27f, -26f, MC_GLOW) to 100f, Triple(25f, -32f, MC_PINK) to 650f, Triple(-4f, -38f, MC_LUME) to 1200f, Triple(32f, -8f, MC_TEXT) to 1650f, Triple(-33f, -6f, MC_BLUE) to 2050f, Triple(17f, -21f, MC_GLOW) to 2450f)
    for ((b, d) in spots) {
        val bx = b.first * m.vw; val by = b.second * m.vh * .8f; val c = b.third
        val rise = seg(t, d, d + 800f)
        if (rise in 0.001f..0.999f) fade(1f - rise * .2f) { ln(bx, lerp(m.H * .08f, by, eIn(rise)), bx, lerp(m.H * .08f, by, eIn(rise)) + 16f, MC_TEXT, 4f) }
        val k = seg(t, d + 800f, d + 2800f)
        if (k > 0f && k < 1f) {
            val e = eOut(min(1f, k * 2f))
            for (j in 0 until 16) { val a = j * 22.5f; val r0 = 20f + 70f * e; fade(1f - k) { ln(bx + cosD(a) * r0, by + sinD(a) * r0, bx + cosD(a) * (r0 + 22f * (1f - k)), by + sinD(a) * (r0 + 22f * (1f - k)), c, 3f) } }
            for (j in 0 until 10) { val a = j * 36f + 18f; val r0 = 60f * e; fade((1f - k) * (1f - k)) { circ(bx + cosD(a) * r0, by + sinD(a) * r0 + 90f * k * k, 3f, c) } }
        }
    }
    val yr = eBack(seg(t, 1400f, 2400f)); val yearV = nyeYear()
    if (yr > 0f) fade(yr) { txt(m, yearV.toString(), 0f, -m.H * .08f, 78f, MC_GLOW, 700) }
    pill(m, spans("Midnight, mid-call." to true, " Happy New Year!" to false), m.H * .02f, 2400f, 22f)
}
private fun nyeYear(): Int { val c = java.util.Calendar.getInstance(); return if (c.get(java.util.Calendar.MONTH) == 11) c.get(java.util.Calendar.YEAR) + 1 else c.get(java.util.Calendar.YEAR) }

@Suppress("unused") private val keepImports = listOf(cos(0.0), PI)

// ── first-friend (desktop FirstFriendCelebration: ring, plankton burst, Keys waves, "You made a friend.") ───────────

private fun DrawScope.firstFriend(m: MStage) {
    val t = m.t
    val pal = listOf(mhex("#25E0C8"), mhex("#3BEAD6"), mhex("#A8FFF1"), mhex("#5E8EE0"), mhex("#25E0C8"), mhex("#8FB8FF"), mhex("#3BEAD6"), MC_GLOW)
    val rk = seg(t, 0f, 700f); if (rk in 0.001f..0.999f) fade(1f - rk) { ring(0f, 0f, 20f + 260f * eOut(rk), MC_LUME, 4f) }
    for (i in 0 until 48) {
        val ang = (i / 48f) * 2f * PI.toFloat() + ((i * 37) % 11) / 30f
        val dist = (if (i % 2 == 1) 170f else 250f) + ((i * 53) % 90)
        val d = 150f + (i % 6) * 22f; val dur = 2500f + ((i * 71) % 600)
        val k = seg(t, d, d + dur); if (k <= 0f || k >= 1f) continue
        val fly = eOut(min(1f, k * 3f)); val sink = (50f + ((i * 29) % 70)) * k
        val x = cos(ang) * dist * 1.35f * fly * (m.W / 700f).coerceAtMost(1f) * 1.6f
        val y = (sin(ang) * dist * .95f - 20f) * fly * (m.W / 700f).coerceAtMost(1f) * 1.6f + sink
        val c = pal[i % pal.size]
        fade(if (k < .6f) 1f else 1f - (k - .6f) / .4f) {
            when (i % 3) { 0 -> circ(x, y, (4 + (i % 4) * 2) / 2f + 1.5f, c); 1 -> ring(x, y, (10 + (i % 3) * 4) / 2f, c, 1.8f); else -> at(x, y, k * 200f * (if (i % 2 == 1) 1 else -1)) { rr(-4f, -2f, 8f + (i % 2) * 2f, 4f, 1.5f, c) } }
        }
    }
    val pop = eBack(seg(t, 150f, 1100f)); val wave = seg(t, 350f, 3300f)
    if (pop > 0f) keys(m, 0f, -30f + (1f - pop) * 160f, 120f, "happy", waveArm = if (wave in 0.001f..0.999f) 1f else 0f)
    punch(m, "You made a friend.", 0f, 90f, 450f, 34f, MC_TEXT, m.W - 30f)
    punch(m, "Say hi. Only they can read it.", 0f, 138f, 600f, 20f, MC_LUME, m.W - 30f)
}
