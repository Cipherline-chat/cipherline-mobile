package chat.cipherline.nativeapp.calls

import org.json.JSONArray
import org.json.JSONObject

/** Adds the call's receive-side evidence to a built report body (`payload.call_events`). The body is the exact text previewed and sent. */
object RxVideoReport {
    fun attach(body: String, category: String?): String {
        if (category != "call_audio" && category != "screen_share" && category != "video_camera") return body
        val events = RxVideoDiag.toCallEventsJson() ?: return body
        return runCatching {
            val o = JSONObject(body)
            val p = o.getJSONObject("payload")
            // calls-3: MERGE with the core's call_events (it used to be skipped whenever the core had any, which dropped the
            // receive-side evidence and the new audio_route / camera_problem / camera_failed rows). Oldest first, newest 300 kept.
            val mine = JSONArray(events)
            val all = p.optJSONArray("call_events")?.let { have -> JSONArray().also { out -> for (i in 0 until have.length()) out.put(have.get(i)); for (i in 0 until mine.length()) out.put(mine.get(i)) } } ?: mine
            val sorted = (0 until all.length()).map { all.getJSONObject(it) }.sortedBy { it.optDouble("t_s", 0.0) }.takeLast(300)
            p.put("call_events", JSONArray(sorted))
            o.toString(2)
        }.getOrDefault(body)
    }
}
