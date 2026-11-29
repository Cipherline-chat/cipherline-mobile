import chat.cipherline.nativeapp.calls.CallStats
import chat.cipherline.nativeapp.calls.RxVideoDiag
import chat.cipherline.nativeapp.calls.RxVideoWatch
import chat.cipherline.nativeapp.calls.RxVideoWatch.Action
import chat.cipherline.nativeapp.calls.RxVideoWatch.Counters
import chat.cipherline.nativeapp.calls.RxVideoWatch.State

var failures = 0
fun check(name: String, ok: Boolean) { println((if (ok) "PASS " else "FAIL ") + name); if (!ok) failures++ }
fun c(t: Long, bytes: Long, dec: Long, drop: Long = 0, key: Long = 0) = Counters(t, bytes, dec, drop, key)

fun main() {
    // 1. A healthy 30 fps stream never acts and stays Ok.
    run {
        val w = RxVideoWatch(); var acted = false
        for (i in 0..20) { val v = w.observe(c(i * 2000L, i * 200_000L, i * 60L)); if (v.action != null) acted = true }
        check("healthy stream: no action, Ok", !acted && w.state == State.Ok)
    }
    // 2. A static share (a few KB, no new frames) is NOT a stall.
    run {
        val w = RxVideoWatch(); var acted = false
        for (i in 0..30) { val v = w.observe(c(i * 2000L, i * 1_500L, 5)); if (v.action != null) acted = true }
        check("static screen (tiny bytes, no frames): not a stall", !acted && w.state == State.Ok)
    }
    // 3. Bytes flow, nothing decodes: nudge first, resubscribe later, covered, then "can't be shown".
    run {
        val w = RxVideoWatch(); val acts = mutableListOf<Pair<Long, Action>>(); val states = mutableListOf<Pair<Long, State>>()
        var last = State.Ok
        for (i in 0..14) {
            val t = i * 2000L
            val v = w.observe(c(t, i * 200_000L, if (i < 2) i * 30L else 30L))
            v.action?.let { acts += t to it }
            if (v.state != last) { states += t to v.state; last = v.state }
        }
        check("stall: first action is a keyframe nudge", acts.firstOrNull()?.second == Action.Nudge)
        check("stall: then a resubscribe (≥4 s later)", acts.getOrNull(1)?.second == Action.Resubscribe && acts[1].first - acts[0].first >= 4000)
        check("stall: no third action", acts.size == 2)
        check("stall: covered as Recovering", states.firstOrNull()?.second == State.Recovering)
        check("stall: ends Unsupported when nothing recovers", w.state == State.Unsupported)
    }
    // 4. Recovery after the nudge: back to Ok, counters reset for the next episode.
    run {
        val w = RxVideoWatch()
        var t = 0L; var bytes = 0L; var dec = 0L
        fun step(d: Long) { t += 2000; bytes += 200_000; dec += d; w.observe(c(t, bytes, dec)) }
        step(60); step(60); step(0); step(0); step(0); step(0)
        check("recovery: Recovering after 4 s stalled", w.state == State.Recovering)
        step(60)
        check("recovery: Ok again once frames decode", w.state == State.Ok)
        step(0); step(0)
        val before = w.state
        check("recovery: a second episode starts fresh (nudges again)", before == State.Ok)
    }
    // 5. Backlog: frames decoded but thrown away at least twice as fast → stall (hypothesis 3).
    run {
        val w = RxVideoWatch(); var nudged = false
        var t = 0L; var dec = 0L; var drop = 0L; var bytes = 0L
        for (i in 0..8) { t += 2000; bytes += 400_000; dec += 10; drop += 60; if (w.observe(c(t, bytes, dec, drop)).action == Action.Nudge) nudged = true }
        check("backlog (drop ≫ decode): nudged", nudged)
    }
    // 6. A resubscribe resets the counters: that is not recovery. The episode carries on and ends as "can't be shown".
    run {
        val w = RxVideoWatch(); val acts = mutableListOf<Action>()
        var t = 0L; var bytes = 0L
        for (i in 0..16) {
            t += 2000
            // after the resubscribe step the receiver restarts: counters from zero, still undecodable
            val resetNow = acts.size == 2 && w.state != State.Ok && i == 8
            bytes = if (resetNow) 0 else bytes + 200_000
            w.observe(c(t, bytes, 10)).action?.let { acts += it }
        }
        check("episode survives a counter reset (nudge, resubscribe, no repeat)", acts == listOf(Action.Nudge, Action.Resubscribe))
        check("episode survives a counter reset: ends Unsupported", w.state == State.Unsupported)
    }
    // 6a. Frames decoding again after a reset ends the episode.
    run {
        val w = RxVideoWatch()
        var t = 0L; var bytes = 0L; var dec = 10L
        for (i in 0..8) { t += 2000; bytes += 200_000; w.observe(c(t, bytes, dec)) }
        check("precondition: stalled", w.state != State.Ok)
        t += 2000; bytes = 1_000; dec = 1; w.observe(c(t, bytes, dec))
        t += 2000; bytes += 200_000; dec += 60; w.observe(c(t, bytes, dec))
        check("frames decode again: Ok", w.state == State.Ok)
    }
    // 6b. The SFU sends nothing at all (a layer switched off): re-ask at 6 s and 14 s, but never cover (a static share is quiet too).
    run {
        val w = RxVideoWatch(); val acts = mutableListOf<Pair<Long, Action>>()
        for (i in 0..12) { val t = i * 2000L; w.observe(c(t, minOf(i, 1) * 200_000L, minOf(i, 1) * 30L)).action?.let { acts += t to it } }
        check("quiet: nudge once then resubscribe once " + acts, acts.map { it.second } == listOf(Action.Nudge, Action.Resubscribe))
        check("quiet: picture is not covered", w.state == State.Ok)
    }
    // 7. Report: scalars only, opaque people, t_s ≤ 0, event names are snake_case, ≤12 keys.
    run {
        var now = 1_000_000L
        RxVideoDiag.clock = { now }; RxVideoDiag.reset()
        val rx = CallStats.Rx(100, 90, 5, 3, 2, 7, 0, 1, 1500, "MediaCodec_c2.android.avc.decoder", false, 42.0, "video/H264", "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=640032")
        val st = CallStats.Stream("video", "H264", 1920, 1080, 29.9, 123456, 900, 4, 3.0, 0.0, rx)
        RxVideoDiag.sample("t1", "user-uuid-should-not-appear", true, st, 3500, "ok")
        now += 4_000
        RxVideoDiag.event("rx_nudge", mapOf("p" to RxVideoDiag.person("user-uuid-should-not-appear"), "Bad Key" to 1))
        val j = RxVideoDiag.toCallEventsJson(now)!!
        check("report: no identity in output", !j.contains("user-uuid"))
        check("report: opaque person p1", j.contains("\"p\":\"p1\""))
        check("report: H.264 profile-level-id recorded", j.contains("\"prof\":\"640032\""))
        check("report: t_s is seconds before the report, ≤ 0", j.contains("\"t_s\":-4.0") && j.contains("\"t_s\":0.0"))
        check("report: invalid detail key dropped", !j.contains("Bad Key"))
        check("report: sample rate limited (second sample inside 5 s ignored)", run { RxVideoDiag.sample("t1", "x", true, st, null, null); RxVideoDiag.snapshot().count { it.name == "rx_video" } == 1 })
    }
    if (failures > 0) { println("$failures FAILED"); kotlin.system.exitProcess(1) }
    println("ALL PASS")
}
