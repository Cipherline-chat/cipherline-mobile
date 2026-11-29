package chat.cipherline.nativeapp.ui

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import android.webkit.ConsoleMessage
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ProfileStore
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.nio.ByteBuffer
import java.util.concurrent.Executor
import kotlin.coroutines.resume

// Page snapshots (desktop `electron/unfurl/page-snapshot.ts`; docs/handoff/embeds-send.md): when a page has no preview picture of its own, this
// phone renders the page in a locked-down hidden WebView and the core turns the pixels into the card's picture. Receivers never load the page.
//
// The core owns every decision: which page (only one it flagged), the guarded loopback proxy the page's whole network goes through (https to 443
// only, every host resolved and vetted by the core, the tunnel pinned to the vetted address, byte and tunnel caps), the per-request policy, the
// verdict (a login page, captcha / bot wall, error or blank page is NEVER a picture) and the re-encode. This file is the WebView that obeys:
//
//   isolation       a throw-away WebView PROFILE (own cookies / storage / cache, deleted afterwards): nothing shared with the app or any account;
//   network         ProxyController override to the core's proxy with the implicit loopback bypass removed, so even loopback names go through it
//                   and are refused there; every request also passes the core's policy in shouldInterceptRequest (scheme, private literals, cap);
//   JavaScript      ON (most pages draw nothing without it); no DOM storage, no database, no form saving, no file / content access;
//   denied          popups (window.open), JS dialogs, every permission (camera, mic, location, MIDI, protected media), downloads, file choosers,
//                   HTTP auth prompts, WebRTC (the constructors are removed at document start in every frame), any navigation after the first
//                   load and any cross-site / sign-in navigation during it;
//   never shown     the view is never attached to a window: laid out and drawn into a bitmap;
//   limits          4 s hard cap from load, 700 ms settle, 7 s watchdog, one at a time, cancelled when the link leaves the draft.
//
// Fail closed: without PROXY_OVERRIDE, DOCUMENT_START_SCRIPT or MULTI_PROFILE (an old WebView) no snapshot is ever taken.
//
// The proxy override is PROCESS-WIDE (security audit N-04): while it is in force every WebView of the app would go through the snapshot's
// proxy. So snapshots and the app's own WebViews (link players, the sign-up human check) never overlap: a WebView of the app first CLAIMS the
// foreground ([rememberWebViewClear] / [claimForeground]), which cancels a running snapshot and waits until its override is cleared before the
// view is even created; no snapshot starts while any claim is held.
object PageSnapshotWorker {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    @Volatile private var running = false
    @Volatile private var appCtx: android.content.Context? = null
    private val foreground = java.util.concurrent.atomic.AtomicInteger(0)
    /** Completes when the override of the snapshot in progress is cleared; null = no override in force. */
    @Volatile private var overrideLive: CompletableDeferred<Unit>? = null

    /** An app WebView is about to exist: no snapshot overlaps it. Returns once no snapshot proxy override is in force; call the result to release. */
    suspend fun claimForeground(): () -> Unit {
        foreground.incrementAndGet()
        overrideLive?.let { withTimeoutOrNull(8000) { it.await() } }
        var released = false
        return { if (!released) { released = true; foreground.decrementAndGet() } }
    }
    private fun foregroundHeld() = foreground.get() > 0

    /** Work that must outlive the screen that started it (a late preview attaches after you leave the chat). */
    fun background(block: suspend () -> Unit) { scope.launch { block() } }

    /** The WebView features every guard needs; all of them or no snapshots at all. */
    fun supported(): Boolean =
        WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    /** Start taking the snapshots that are waiting (one at a time), if any. Cheap to call often. */
    fun kick(context: android.content.Context) {
        if (!LinkPreviewState.available || running) return
        appCtx = context.applicationContext
        running = true
        scope.launch {
            try {
                while (true) {
                    // "Always a thumbnail": a real frame of a video first (the core feeds the platform decoder; see FrameGrab), a page snapshot
                    // after it, and only where the WebView has every guard.
                    val g = withContext(Dispatchers.IO) { Core.engine.linkGrabNext() }
                    if (g != null) {
                        val ok = runCatching { FrameGrab.take(g.token, g.size.toLong()) }.getOrDefault(false)
                        // (a finished grab already left the core's table; an abort of an unknown token is a no-op)
                        if (!ok) withContext(Dispatchers.IO) { Core.engine.linkGrabAbort(g.token, "failed") }
                        continue
                    }
                    if (!supported() || foregroundHeld()) break
                    val t = withContext(Dispatchers.IO) { Core.engine.linkSnapshotNext() } ?: break
                    runCatching { take(t.token, t.url, t.proxyPort.toInt(), t.factsScript) }.onFailure { withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(t.token, "failed") } }
                }
            } finally { running = false }
        }
    }

    /** Document-start script (every frame): no WebRTC (its UDP would bypass the proxy), no device access. */
    private const val NO_WEBRTC = """(() => { for (const n of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel','RTCSessionDescription','RTCIceCandidate','RTCRtpSender','RTCRtpReceiver','MediaRecorder']) { try { Object.defineProperty(window, n, { value: undefined, configurable: false, writable: false }); } catch (e) {} } try { Object.defineProperty(navigator, 'mediaDevices', { value: undefined, configurable: false }); } catch (e) {} })();"""

    @SuppressLint("SetJavaScriptEnabled")
    private suspend fun take(token: String, url: String, proxyPort: Int, factsScript: String) {
        val limits = withContext(Dispatchers.IO) { Core.engine.linkSnapshotLimits() }
        val ctx = appCtx ?: return
        val exec = Executor { it.run() }
        val density = ctx.resources.displayMetrics.density.coerceIn(1f, 3f)
        val wPx = (limits.viewportWidth.toFloat() * density).toInt()
        val hPx = (limits.viewportHeight.toFloat() * density).toInt()
        val profile = "cl-snap-" + token.takeLast(12)
        var wv: WebView? = null
        var proxied = false
        val live = CompletableDeferred<Unit>()
        try {
            if (foregroundHeld()) { withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, "cancelled") }; live.complete(Unit); return }
            overrideLive = live
            // Network first: the proxy override must be in force before anything can load.
            val applied = CompletableDeferred<Unit>()
            ProxyController.getInstance().setProxyOverride(ProxyConfig.Builder().addProxyRule("127.0.0.1:$proxyPort").removeImplicitRules().build(), exec) { applied.complete(Unit) }
            proxied = true
            withTimeoutOrNull(2000) { applied.await() } ?: error("proxy override not applied")

            val view = WebView(ctx).also { wv = it }
            WebViewCompat.setProfile(view, profile)
            var requests = 0
            var loaded = false
            var failed = false
            var gone = false
            var loginSeen = false
            var redirects = 0
            var httpStatus = 0
            val startSite = withContext(Dispatchers.IO) { Core.engine.linkSnapshotSiteOf(url) }
            val done = CompletableDeferred<Unit>()
            view.setLayerType(View.LAYER_TYPE_SOFTWARE, null)
            view.settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = false
                @Suppress("DEPRECATION") databaseEnabled = false
                allowFileAccess = false
                allowContentAccess = false
                @Suppress("DEPRECATION") allowFileAccessFromFileURLs = false
                @Suppress("DEPRECATION") allowUniversalAccessFromFileURLs = false
                javaScriptCanOpenWindowsAutomatically = false
                setSupportMultipleWindows(false)
                mediaPlaybackRequiresUserGesture = true
                @Suppress("DEPRECATION") saveFormData = false
                setGeolocationEnabled(false)
                cacheMode = WebSettings.LOAD_NO_CACHE
                userAgentString = limits.userAgent
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                useWideViewPort = true
                loadWithOverviewMode = false
            }
            view.setDownloadListener { _, _, _, _, _ -> /* never downloaded */ }
            view.setInitialScale(100)
            WebViewCompat.addDocumentStartJavaScript(view, NO_WEBRTC, setOf("*"))
            view.webChromeClient = object : WebChromeClient() {
                override fun onCreateWindow(v: WebView?, isDialog: Boolean, isUserGesture: Boolean, resultMsg: android.os.Message?): Boolean = false
                override fun onPermissionRequest(request: PermissionRequest) { request.deny() }
                override fun onGeolocationPermissionsShowPrompt(origin: String?, callback: GeolocationPermissions.Callback?) { callback?.invoke(origin, false, false) }
                override fun onJsAlert(v: WebView?, u: String?, message: String?, result: JsResult): Boolean { result.cancel(); return true }
                override fun onJsConfirm(v: WebView?, u: String?, message: String?, result: JsResult): Boolean { result.cancel(); return true }
                override fun onJsPrompt(v: WebView?, u: String?, message: String?, d: String?, result: JsPromptResult): Boolean { result.cancel(); return true }
                override fun onJsBeforeUnload(v: WebView?, u: String?, message: String?, result: JsResult): Boolean { result.cancel(); return true }
                override fun onShowFileChooser(v: WebView?, cb: android.webkit.ValueCallback<Array<android.net.Uri>>?, p: FileChooserParams?): Boolean { cb?.onReceiveValue(null); return true }
                override fun onConsoleMessage(m: ConsoleMessage?): Boolean = true
            }
            view.webViewClient = object : WebViewClient() {
                override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse? {
                    // The core's per-request policy on EVERY request (main frame, subresources, scripts' fetches).
                    val d = Core.engine.linkSnapshotRequestDecision(request.url.toString(), requests.toUInt())
                    if (d == "allow") { requests++; return null }
                    return WebResourceResponse("text/plain", "utf-8", 403, "Forbidden", emptyMap(), ByteArray(0).inputStream())
                }
                override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
                    if (!request.isForMainFrame) return false
                    val target = request.url.toString()
                    val login = Core.engine.linkSnapshotIsLoginUrl(target)
                    if (request.isRedirect) {
                        // A server redirect of the page itself (frames load freely, through the same guards).
                        redirects++
                        if (login) { loginSeen = true; return true }
                        return loaded || redirects > limits.maxRedirects.toInt() || !target.startsWith("https:", ignoreCase = true)
                    }
                    // Renderer-initiated (a script, a meta refresh, a click): never after the first load, never to another site.
                    if (login) loginSeen = true
                    return loaded || login || Core.engine.linkSnapshotSiteOf(target) != startSite || !target.startsWith("https:", ignoreCase = true)
                }
                override fun onPageFinished(v: WebView?, u: String?) { loaded = true; done.complete(Unit) }
                override fun onReceivedHttpError(v: WebView, request: WebResourceRequest, errorResponse: WebResourceResponse) { if (request.isForMainFrame) httpStatus = errorResponse.statusCode }
                override fun onReceivedError(v: WebView, request: WebResourceRequest, error: android.webkit.WebResourceError) { if (request.isForMainFrame) failed = true }
                override fun onReceivedHttpAuthRequest(v: WebView?, handler: android.webkit.HttpAuthHandler?, host: String?, realm: String?) { loginSeen = true; handler?.cancel() }
                override fun onRenderProcessGone(v: WebView?, detail: RenderProcessGoneDetail?): Boolean { gone = true; done.complete(Unit); return true }
            }
            // Never attached to a window: laid out at the viewport's size and drawn into a bitmap.
            view.measure(View.MeasureSpec.makeMeasureSpec(wPx, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(hPx, View.MeasureSpec.EXACTLY))
            view.layout(0, 0, wPx, hPx)
            view.onResume()
            view.loadUrl(url, mapOf("Accept-Language" to "en-US,en;q=0.9"))

            val t0 = System.currentTimeMillis()
            val cap = t0 + limits.hardCapMs.toLong()
            // did-finish-load + settle, within the hard cap; polled for cancellation.
            suspend fun waitUntil(until: Long): Boolean {
                while (System.currentTimeMillis() < until) {
                    if (foregroundHeld() || withContext(Dispatchers.IO) { Core.engine.linkSnapshotCancelled(token) }) return false
                    if (done.isCompleted && until > cap) break
                    delay(100)
                }
                return true
            }
            var cancelled = false
            while (!done.isCompleted && System.currentTimeMillis() < cap) { if (foregroundHeld() || withContext(Dispatchers.IO) { Core.engine.linkSnapshotCancelled(token) }) { cancelled = true; break }; delay(100) }
            if (cancelled) { withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, "cancelled") }; return }
            if (loaded && !failed) { if (!waitUntil(minOf(System.currentTimeMillis() + limits.settleMs.toLong(), cap.coerceAtLeast(System.currentTimeMillis() + 150)))) { withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, "cancelled") }; return } }
            loaded = true // from here on nothing navigates
            if (gone) { withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, "failed") }; return }
            // The page facts (what is on screen): run in the page; the core validates and judges them.
            val facts = withTimeoutOrNull(1500) {
                suspendCancellableCoroutine<String?> { c -> view.evaluateJavascript(factsScript) { r -> c.resume(r?.takeIf { it != "null" }) } }
            }
            val bmp = Bitmap.createBitmap(wPx, hPx, Bitmap.Config.ARGB_8888)
            view.draw(Canvas(bmp))
            val px = ByteArray(wPx * hPx * 4)
            bmp.copyPixelsToBuffer(ByteBuffer.wrap(px))
            bmp.recycle()
            // (Android's ARGB_8888 bitmap memory is R, G, B, A bytes.)
            val why = if (failed) "error" else withContext(Dispatchers.IO) { Core.engine.linkSnapshotSubmit(token, facts, httpStatus.toUInt(), loginSeen, wPx.toUInt(), hPx.toUInt(), false, px) }
            if (failed) withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, why) }
        } finally {
            val v = wv
            if (v != null) { runCatching { v.stopLoading(); v.onPause(); v.loadUrl("about:blank"); v.destroy() } }
            runCatching { ProfileStore.getInstance().deleteProfile(profile) }
            if (proxied) {
                val cleared = CompletableDeferred<Unit>()
                ProxyController.getInstance().clearProxyOverride(exec) { cleared.complete(Unit) }
                withTimeoutOrNull(2000) { cleared.await() }
            }
            overrideLive = null
            live.complete(Unit)
            // Whatever happened, the core's session ends here (a no-op when it was already answered).
            withContext(Dispatchers.IO) { Core.engine.linkSnapshotAbort(token, "end") }
        }
    }
}

/**
 * True once no snapshot proxy override can affect a WebView created now (security audit N-04): claims the foreground for as long as the caller
 * is in composition. Create the app's own WebView only when this is true.
 */
@androidx.compose.runtime.Composable
fun rememberWebViewClear(): Boolean {
    val clear = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    androidx.compose.runtime.DisposableEffect(Unit) {
        var release: (() -> Unit)? = null
        val job = kotlinx.coroutines.MainScope().launch { release = PageSnapshotWorker.claimForeground(); clear.value = true }
        onDispose { job.cancel(); release?.invoke() }
    }
    return clear.value
}
