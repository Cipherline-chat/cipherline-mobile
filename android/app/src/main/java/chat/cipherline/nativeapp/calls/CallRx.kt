package chat.cipherline.nativeapp.calls

import kotlinx.coroutines.delay

/**
 * DEV builds only (dev API): a one-line receive summary every 5 s in logcat (tag `CallRx`) so the
 * layout's subscription policy can be MEASURED from adb — what each remote video actually delivers
 * (resolution, fps, kbit/s), how many videos are being decoded, and the total. Switch on with
 * `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity --es cl_dev_setting dev.call_rx_log=true`.
 * Reads local WebRTC stats only; nothing leaves the device. (The share-rx lane's per-track stats /
 * overlay is the user-facing diagnostic; this is a measuring tool for the call-layouts lane.)
 */
object CallRx {
    /** Dev measuring: participant-tile compositions since the last summary (recomposition cost of speaking ticks). */
    @Volatile var tileCompositions = 0
    /** Dev measuring: call-page compositions since the last summary. */
    @Volatile var pageCompositions = 0
    val log: Boolean get() = chat.cipherline.nativeapp.BuildConfig.IS_DEV && MainSafeSettings.get("dev.call_rx_log") == "true"

    suspend fun run(room: CallRoom) {
        var prev: CallStats.Sample? = null
        while (true) {
            delay(5_000)
            if (!log) { prev = null; continue }
            val s = runCatching { room.statsSample() }.getOrNull() ?: continue
            val names = room.tiles.value.associate { it.identity to it.name }
            var total = 0; var decoding = 0
            val parts = s.remote.entries.filter { it.value.second.kind == "video" }.map { (sid, v) ->
                val (id, st) = v
                val kb = CallStats.kbps(prev?.remote?.get(sid)?.second, st) ?: 0
                total += kb
                if ((st.fps ?: 0.0) > 0.5) decoding++
                "${names[id] ?: id.take(6)}:${st.width ?: 0}x${st.height ?: 0}@${"%.0f".format(st.fps ?: 0.0)}fps/${kb}k"
            }
            chat.cipherline.nativeapp.core.ClLog.i("CallRx", "video_rx total=${total}kbps decoding=$decoding tracks=${parts.size} tile_comp/5s=$tileCompositions page_comp/5s=$pageCompositions | ${parts.joinToString(" ")}")
            tileCompositions = 0; pageCompositions = 0
            prev = s
        }
    }
}
