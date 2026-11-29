package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.runBlocking

/**
 * Media3 DataSource for a link embed's `clmedia://<token>` handle (desktop clmedia://): every byte comes THROUGH THE CORE
 * (cl_sync::embed_media_proxy — guarded client, per-hop host + public-address checks, no cookies / referrer), never from a
 * socket the player opens itself. It accepts nothing but `clmedia:` URIs. Runs on ExoPlayer's loader thread (blocking is fine).
 */
@OptIn(UnstableApi::class)
class EmbedMediaSource : BaseDataSource(true) {
    private var uri: Uri? = null
    private var handle: ULong? = null
    private var remaining: Long = C.LENGTH_UNSET.toLong()
    private var buf: ByteArray = ByteArray(0)
    private var pos = 0

    override fun open(dataSpec: DataSpec): Long {
        if (dataSpec.uri.scheme != "clmedia") throw HttpDataSource.HttpDataSourceException("not a clmedia handle", dataSpec, androidx.media3.common.PlaybackException.ERROR_CODE_IO_UNSPECIFIED, HttpDataSource.HttpDataSourceException.TYPE_OPEN)
        transferInitializing(dataSpec)
        val len = if (dataSpec.length == C.LENGTH_UNSET.toLong()) null else dataSpec.length.toULong()
        val o = try { runBlocking { Core.engine.embedMediaOpen(dataSpec.uri.toString(), dataSpec.position.toULong(), len) } }
            catch (e: Exception) { throw HttpDataSource.HttpDataSourceException("open failed", dataSpec, androidx.media3.common.PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED, HttpDataSource.HttpDataSourceException.TYPE_OPEN) }
        uri = dataSpec.uri
        handle = o.handle
        remaining = o.length?.toLong() ?: len?.toLong() ?: C.LENGTH_UNSET.toLong()
        transferStarted(dataSpec)
        return remaining
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (remaining == 0L) return C.RESULT_END_OF_INPUT
        if (pos >= buf.size) {
            val h = handle ?: return C.RESULT_END_OF_INPUT
            buf = try { runBlocking { Core.engine.embedMediaRead(h, 256u * 1024u) } } catch (e: Exception) { throw java.io.IOException("read failed") }
            pos = 0
            if (buf.isEmpty()) return C.RESULT_END_OF_INPUT
        }
        var n = minOf(length, buf.size - pos)
        if (remaining != C.LENGTH_UNSET.toLong()) n = minOf(n.toLong(), remaining).toInt()
        System.arraycopy(buf, pos, buffer, offset, n)
        pos += n
        if (remaining != C.LENGTH_UNSET.toLong()) remaining -= n
        bytesTransferred(n)
        return n
    }

    override fun getUri(): Uri? = uri

    override fun close() {
        handle?.let { runCatching { Core.engine.embedMediaClose(it) } }
        if (handle != null) transferEnded()
        handle = null; uri = null; buf = ByteArray(0); pos = 0
    }

    class Factory : DataSource.Factory { override fun createDataSource(): DataSource = EmbedMediaSource() }
}
