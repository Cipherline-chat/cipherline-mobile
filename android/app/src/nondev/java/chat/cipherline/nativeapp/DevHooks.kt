package chat.cipherline.nativeapp

import androidx.compose.runtime.Composable

/** Non-dev builds (staging / prod): no test hooks, no dev screens. The real ones are in src/devstack/java and are never compiled here. */
object DevHooks {
    const val enabled = false
    fun onIntent(activity: android.app.Activity, intent: android.content.Intent?) {}
    fun page(intent: android.content.Intent?): String? = null
    fun gateDebug(context: android.content.Context): org.json.JSONObject? = null
    fun forcePending(activity: android.app.Activity?): Boolean = false
    fun seedMedia(e: uniffi.cl_ffi.ClEngineInterface) {}
    @Composable fun PageHost(activity: android.app.Activity, dev: String) {}
}
