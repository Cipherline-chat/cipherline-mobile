package chat.cipherline.nativeapp.calls.annotation

import java.io.ByteArrayOutputStream

/**
 * Rewrites the sender of a decrypted LiveKit `EncryptedPacketPayload` (protobuf wire format, no protobuf runtime needed: the app
 * cannot see livekit's shaded protobuf-lite classes). If the payload's `user` (field 1, a UserPacket) is present, its
 * `participant_sid` (1) and `participant_identity` (5) are replaced by the given SFU-attested values; every other byte is kept.
 * Anything malformed returns null (the caller keeps the original). See AnnotationTransport.SfuAttributingCryptor.
 */
object ProtoAttribution {
    private class Reader(val b: ByteArray) {
        var i = 0
        fun eof() = i >= b.size
        fun varint(): Long { var r = 0L; var s = 0; while (true) { require(i < b.size && s < 64); val x = b[i++].toInt() and 0xFF; r = r or ((x and 0x7F).toLong() shl s); if (x < 0x80) return r; s += 7 } }
    }
    private fun ByteArrayOutputStream.varint(v: Long) { var x = v; while (true) { if (x and 0x7FL.inv() == 0L) { write(x.toInt()); return }; write(((x and 0x7F) or 0x80).toInt()); x = x ushr 7 } }
    private fun ByteArrayOutputStream.bytesField(field: Int, data: ByteArray) { varint(((field shl 3) or 2).toLong()); varint(data.size.toLong()); write(data) }

    /** Splits a message into (field, wiretype, raw bytes of the whole field incl. tag, value bytes for LEN). */
    private fun fields(b: ByteArray): List<Triple<Int, ByteArray, ByteArray?>> {
        val r = Reader(b); val out = mutableListOf<Triple<Int, ByteArray, ByteArray?>>()
        while (!r.eof()) {
            val start = r.i
            val tag = r.varint(); val field = (tag ushr 3).toInt(); val wt = (tag and 7).toInt()
            var value: ByteArray? = null
            when (wt) {
                0 -> r.varint()
                1 -> { require(r.i + 8 <= b.size); r.i += 8 }
                5 -> { require(r.i + 4 <= b.size); r.i += 4 }
                2 -> { val n = r.varint().toInt(); require(n >= 0 && r.i + n <= b.size); value = b.copyOfRange(r.i, r.i + n); r.i += n }
                else -> throw IllegalArgumentException("wire type $wt")
            }
            out += Triple(field or (wt shl 29), b.copyOfRange(start, r.i), value)
        }
        return out
    }

    fun reattribute(payload: ByteArray, sid: String, identity: String): ByteArray? = runCatching {
        val top = fields(payload)
        if (top.none { (it.first and 0x1FFFFFFF) == 1 && (it.first ushr 29) == 2 }) return payload
        val out = ByteArrayOutputStream()
        for ((key, raw, value) in top) {
            val field = key and 0x1FFFFFFF; val wt = key ushr 29
            if (field != 1 || wt != 2 || value == null) { out.write(raw); continue }
            val user = ByteArrayOutputStream()
            for ((k2, raw2, _) in fields(value)) { val f2 = k2 and 0x1FFFFFFF; if (f2 != 1 && f2 != 5) user.write(raw2) }
            if (sid.isNotEmpty()) user.bytesField(1, sid.toByteArray())
            user.bytesField(5, identity.toByteArray())
            out.bytesField(1, user.toByteArray())
        }
        out.toByteArray()
    }.getOrNull()
}
