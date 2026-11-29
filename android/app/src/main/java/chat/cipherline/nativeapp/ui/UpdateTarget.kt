package chat.cipherline.nativeapp.ui

/**
 * Where the "Update required" screen sends people. A Play install updates through Play (the `market://` listing, the https Play page as the
 * fallback when no Play app answers); anything else (a sideloaded APK) keeps the website download, which is also what the screen's "Having
 * trouble? Download from cipherline.chat" link opens. Pure, so `UpdateTargetTest` pins it.
 */
object UpdateTarget {
    const val PLAY_INSTALLER = "com.android.vending"
    const val PACKAGE = "chat.cipherline.app"
    const val WEBSITE = "https://cipherline.chat/download"
    const val PLAY_HTTPS = "https://play.google.com/store/apps/details?id=$PACKAGE"
    const val PLAY_MARKET = "market://details?id=$PACKAGE"

    fun fromPlay(installer: String?): Boolean = installer == PLAY_INSTALLER

    /** What "Update now" tries, in order. [web] = the server's `update_url` (already checked by LinkGuard) or the website. */
    fun primary(installer: String?, web: String = WEBSITE): List<String> = if (fromPlay(installer)) listOf(PLAY_MARKET, PLAY_HTTPS) else listOf(web)

    /** The package that installed this app, or null (sideload, adb, unknown). */
    fun installerOf(context: android.content.Context): String? = runCatching {
        if (android.os.Build.VERSION.SDK_INT >= 30) context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName
        else @Suppress("DEPRECATION") context.packageManager.getInstallerPackageName(context.packageName)
    }.getOrNull()
}
