package chat.cipherline.nativeapp.calls.annotation

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProtoAttributionTest {
    private fun len(field: Int, b: ByteArray) = byteArrayOf(((field shl 3) or 2).toByte(), b.size.toByte()) + b
    private fun str(field: Int, s: String) = len(field, s.toByteArray())

    /** Parse one level: field -> list of LEN values. */
    private fun lens(b: ByteArray): Map<Int, List<String>> {
        val out = mutableMapOf<Int, MutableList<String>>(); var i = 0
        while (i < b.size) { val tag = b[i++].toInt(); val n = b[i++].toInt(); out.getOrPut(tag shr 3) { mutableListOf() } += String(b, i, n); i += n }
        return out
    }

    @Test fun `a forged sender inside the payload is replaced by the SFU-attested one, the rest is kept`() {
        val user = str(1, "PA_forged") + str(2, "{\"t\":\"grant.list\"}") + str(4, "annot") + str(5, "mallory")
        val out = ProtoAttribution.reattribute(len(1, user), "PA_real", "alice")!!
        val inner = lens(out)[1]!!.single().toByteArray()
        val f = lens(inner)
        assertEquals(listOf("PA_real"), f[1]); assertEquals(listOf("alice"), f[5])
        assertEquals(listOf("{\"t\":\"grant.list\"}"), f[2]); assertEquals(listOf("annot"), f[4])
    }

    @Test fun `desktop packets carry no sid at all - it is added`() {
        val user = str(2, "x") + str(4, "annot")
        val f = lens(lens(ProtoAttribution.reattribute(len(1, user), "PA_d", "desk")!!)[1]!!.single().toByteArray())
        assertEquals(listOf("PA_d"), f[1]); assertEquals(listOf("desk"), f[5])
    }

    @Test fun `non-user payloads pass through untouched and garbage is refused`() {
        val chat = str(3, "hello")
        assertArrayEquals(chat, ProtoAttribution.reattribute(chat, "PA", "a"))
        assertNull(ProtoAttribution.reattribute(byteArrayOf(0x0A, 0x7F, 0x01), "PA", "a"))
    }
}
