package chat.cipherline.nativeapp.calls

import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build

/**
 * What THIS phone's video decoders can do, once per call, into the report timeline (share-rx lane). A frozen /
 * distorted 1080p60 share is a decoder-capacity question as much as a transport one, and no stat tells you what the
 * decoder was ever able to do — so say it: per codec the best decoder (hardware first), whether it claims 1080p60 and
 * 1440p60, the AVC profile / level ceiling, and whether the OS lists it as software. Codec component names only —
 * nothing about the person.
 */
object RxVideoCaps {
    private val MIMES = listOf("video/avc" to "h264", "video/hevc" to "h265", "video/x-vnd.on2.vp9" to "vp9", "video/av01" to "av1", "video/x-vnd.on2.vp8" to "vp8")

    fun log() {
        runCatching {
            val infos = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { !it.isEncoder }
            for ((mime, word) in MIMES) {
                val cands = infos.filter { i -> i.supportedTypes.any { it.equals(mime, true) } }
                if (cands.isEmpty()) { RxVideoDiag.event("dec_caps", mapOf("codec" to word, "present" to false)); continue }
                // Hardware first (what WebRTC's hardware factory picks), then whatever is left.
                val best = cands.sortedByDescending { hw(it) }.first()
                val cap = best.getCapabilitiesForType(mime)
                val vc = cap.videoCapabilities
                val d = LinkedHashMap<String, Any>()
                d["codec"] = word; d["present"] = true; d["hw"] = hw(best)
                d["impl"] = best.name.take(32).replace(Regex("[^A-Za-z0-9_.-]"), "_")
                d["p1080_60"] = runCatching { vc.areSizeAndRateSupported(1920, 1080, 60.0) }.getOrDefault(false)
                d["p1440_60"] = runCatching { vc.areSizeAndRateSupported(2560, 1440, 60.0) }.getOrDefault(false)
                d["p2160_30"] = runCatching { vc.areSizeAndRateSupported(3840, 2160, 30.0) }.getOrDefault(false)
                if (mime == "video/avc") {
                    val high = cap.profileLevels.filter { it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh }.maxOfOrNull { it.level }
                    val base = cap.profileLevels.filter { it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileConstrainedBaseline || it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline }.maxOfOrNull { it.level }
                    high?.let { d["avc_high_lvl"] = it }; base?.let { d["avc_base_lvl"] = it }
                    // WebRTC's Android decoder only ADVERTISES H.264 High for Qualcomm / Exynos component names.
                    d["high_adv"] = best.name.startsWith("OMX.qcom.") || (best.name.startsWith("OMX.Exynos.") && Build.VERSION.SDK_INT >= 23)
                }
                RxVideoDiag.event("dec_caps", d)
            }
        }
    }

    private fun hw(i: MediaCodecInfo) = if (Build.VERSION.SDK_INT >= 29) i.isHardwareAccelerated else !(i.name.startsWith("OMX.google.") || i.name.startsWith("c2.android."))
}
