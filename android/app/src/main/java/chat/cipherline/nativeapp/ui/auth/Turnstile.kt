package chat.cipherline.nativeapp.ui.auth

import android.annotation.SuppressLint
import android.os.Handler
import android.os.Looper
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay

/**
 * Cloudflare Turnstile — the human check (desktop TurnstileFrame + the website's
 * turnstile-embed page). Shown ONLY when the server refused a registration with "Challenge
 * verification failed" and this build carries a site key (`CL_TURNSTILE_SITE_KEY`); otherwise
 * registration never sees it.
 *
 * The widget is rendered in a WebView whose document is given the base URL
 * `https://cipherline.chat/`: a site key only works on the hostnames registered for it, and that
 * is the one the website's own embed page uses. The page can only hand back a token through a
 * narrow JS bridge, and the WebView refuses to navigate anywhere but Cloudflare's challenge host.
 */
object Turnstile {
    val siteKey: String get() = BuildConfig.TURNSTILE_SITE_KEY
    val enabled: Boolean get() = Regex("^[0-3]x[A-Za-z0-9_-]{8,64}$").matches(siteKey)
    /** The server's words when it wants the check (auth.service register()). */
    fun demanded(message: String?): Boolean = message?.contains("Challenge verification failed", ignoreCase = true) == true
}

private fun page(key: String) = """
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<style>html,body{margin:0;padding:0;background:#131A30;height:100%;display:flex;align-items:center;justify-content:center}</style></head>
<body><div id="w"></div><script>
function go(){try{turnstile.render('#w',{sitekey:'$key',theme:'dark',
 callback:function(t){ClTurnstile.token(t)},'expired-callback':function(){ClTurnstile.expired()},
 'error-callback':function(c){ClTurnstile.error(String(c))}});ClTurnstile.ready()}catch(e){ClTurnstile.error('render')}}
</script><script src="https://challenges.cloudflare.com/turnstile/v0/api.js?onload=go&render=explicit" async defer onerror="ClTurnstile.error('script')"></script>
</body></html>
""".trimIndent()

/** A bottom sheet with the widget. `onToken` gets a fresh token; Cancel closes without one. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun TurnstileSheet(onToken: (String) -> Unit, onCancel: () -> Unit, siteKey: String = Turnstile.siteKey) {
    var status by remember { mutableStateOf<String?>(null) }
    var ready by remember { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    // The website never answering (offline, blocked) reads as an error after 15 s, like desktop.
    LaunchedEffect(reload) { ready = false; delay(15_000); if (!ready) status = "The human-check couldn't load. Check your connection and retry." }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onCancel)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onCancel: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            ClText("Quick check", Cl.Roles.title, align = TextAlign.Center)
            ClText("Cipherline asks new sign-ups to prove they’re a person. It’s Cloudflare’s privacy-respecting check — no puzzles to solve.", Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
            Box(Modifier.fillMaxWidth().height(130.dp), contentAlignment = Alignment.Center) {
                // No page-snapshot proxy override may be in force while this WebView exists (security audit N-04; PageSnapshot.kt).
                val webClear = chat.cipherline.nativeapp.ui.rememberWebViewClear()
                if (webClear) androidx.compose.runtime.key(reload) {
                    AndroidView(factory = { ctx ->
                        val main = Handler(Looper.getMainLooper())
                        WebView(ctx).apply {
                            setBackgroundColor(android.graphics.Color.TRANSPARENT)
                            settings.javaScriptEnabled = true
                            settings.domStorageEnabled = true
                            settings.allowFileAccess = false
                            settings.allowContentAccess = false
                            webViewClient = object : WebViewClient() {
                                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
                                    request.url.host != "challenges.cloudflare.com"
                            }
                            addJavascriptInterface(object {
                                @JavascriptInterface fun ready() { main.post { ready = true; status = null } }
                                @JavascriptInterface fun token(t: String) { if (t.isNotEmpty() && t.length <= 4096) main.post { onToken(t) } }
                                @JavascriptInterface fun expired() { main.post { status = "The check expired. Try again." } }
                                @JavascriptInterface fun error(code: String) { main.post { ready = true; status = "The human-check couldn't load. Check your connection and retry." } }
                            }, "ClTurnstile")
                            loadDataWithBaseURL("https://cipherline.chat/", page(siteKey.filter { it.isLetterOrDigit() || it == '_' || it == '-' }), "text/html", "utf-8", null)
                        }
                    }, modifier = Modifier.fillMaxWidth().height(120.dp))
                }
            }
            status?.let { ClText(it, Cl.Roles.fieldNote, ClTone.Careful, align = TextAlign.Center) }
            if (status != null) ClButton("Retry", { status = null; reload++ }, size = ClButtonSize.Sm)
            ClButton("Cancel", onCancel, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
}

/**
 * DEV (`adb shell am start … --es page turnstile`): the widget on its own, with this build's key or
 * Cloudflare's public always-pass test key, showing the token it hands back. Proves the WebView,
 * the hostname trick and the JS bridge without a server that demands the check.
 */
@Composable
fun TurnstileDevPage() {
    var token by remember { mutableStateOf<String?>(null) }
    var open by remember { mutableStateOf(true) }
    Column(Modifier.fillMaxWidth().padding(24.dp).padding(top = 48.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        ClText("Turnstile dev page", Cl.Roles.title)
        ClText("Key: " + (if (Turnstile.enabled) "this build's" else "Cloudflare test key 1x00000000000000000000AA"), Cl.Roles.caption, ClTone.Tertiary)
        ClText(token?.let { "Token received (${it.length} chars): ${it.take(24)}\u2026" } ?: "No token yet.", Cl.Roles.mono, if (token != null) ClTone.Ok else ClTone.Secondary)
        ClButton("Open the check", { open = true; token = null })
    }
    if (open) TurnstileSheet(onToken = { token = it; open = false }, onCancel = { open = false }, siteKey = if (Turnstile.enabled) Turnstile.siteKey else "1x00000000000000000000AA")
}
