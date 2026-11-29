package chat.cipherline.nativeapp.ui

/** Cookies / storage the embed player may have left in the shared WebView jar (no multi-profile support, or an older build's data). */
object EmbedWebData {
    fun clearShared() {
        val clear = {
            runCatching { android.webkit.CookieManager.getInstance().removeAllCookies(null); android.webkit.CookieManager.getInstance().flush() }
            runCatching { android.webkit.WebStorage.getInstance().deleteAllData() }
        }
        if (android.os.Looper.myLooper() === android.os.Looper.getMainLooper()) clear() else android.os.Handler(android.os.Looper.getMainLooper()).post { clear() }
    }
}
