import Network
import SwiftUI
import WebKit

// Page snapshots (desktop `electron/unfurl/page-snapshot.ts`; docs/handoff/embeds-send.md): when a page has no preview picture of its own, this phone
// renders the page in a locked-down hidden WKWebView and the core turns the pixels into the card's picture. Receivers never load the page.
//
// The core owns every decision: which page (only one it flagged), the guarded loopback proxy the page's whole network goes through (https to 443 only,
// every host resolved and vetted by the core, the tunnel pinned to the vetted address, byte and tunnel caps), the per-request policy, the verdict (a
// login page, captcha / bot wall, error or blank page is NEVER a picture) and the re-encode. This file is the web view that obeys:
//
//   isolation       a NON-PERSISTENT WKWebsiteDataStore (own cookies / storage / cache, nothing written to disk, nothing shared with the app or any account);
//   network         the data store's proxyConfigurations point at the core's proxy (iOS 17+); a WKContentRuleList refuses http / ws, private literal
//                   addresses and ports other than 443 for every request the page makes. NOT enforceable on iOS: desktop's per-request COUNT cap
//                   (WebKit gives no per-request hook for subresources): the proxy's cap on tunnels and bytes stands in for it;
//   JavaScript      ON (most pages draw nothing without it);
//   denied          popups (window.open), JS dialogs, camera / microphone / motion permissions, downloads, HTTP auth prompts, WebRTC (the constructors are
//                   removed at document start in every frame), any navigation after the first load and any cross-site / sign-in navigation;
//   facts           the facts script runs in an ISOLATED content world (the page's scripts cannot see or patch it), as on desktop;
//   never shown     the web view lives in an off-screen window that is never on screen;
//   limits          4 s hard cap from load, 700 ms settle, 7 s watchdog, one at a time, cancelled when the link leaves the draft.
//
// Fail closed: before iOS 17 there is no way to route a WKWebView through a proxy, so NO snapshot is taken there (cards go without a picture).
@MainActor
final class PageSnapshotWorker {
    static let shared = PageSnapshotWorker()
    private var running = false

    static var supported: Bool { if #available(iOS 17.0, *) { return true } else { return false } }

    /// Start taking the snapshots that are waiting (one at a time), if any. Cheap to call often.
    func kick(engine: ClEngine) {
        guard LinkPreviewsGate.available, !running else { return }
        running = true
        Task { @MainActor in
            defer { self.running = false }
            while true {
                // "Always a thumbnail": a real frame of a video first (the core feeds the platform decoder; see FrameGrab), a page snapshot after it
                // (iOS 17+ only: it needs the proxy API).
                if let g = await engine.linkGrabNext() {
                    if !(await FrameGrab.take(engine: engine, ticket: g)) { engine.linkGrabAbort(token: g.token, reason: "failed") }
                    continue
                }
                guard Self.supported, let t = await engine.linkSnapshotNext() else { break }
                await self.take(engine: engine, ticket: t)
            }
        }
    }

    private func take(engine: ClEngine, ticket t: SnapshotTicketFfi) async {
        guard #available(iOS 17.0, *) else { await engine.linkSnapshotAbort(token: t.token, reason: "unsupported"); return }
        let limits = engine.linkSnapshotLimits()
        let session = SnapshotSession(engine: engine, ticket: t, limits: limits)
        await session.run()
    }
}

@available(iOS 17.0, *)
@MainActor
private final class SnapshotSession: NSObject, WKNavigationDelegate, WKUIDelegate {
    let engine: ClEngine
    let t: SnapshotTicketFfi
    let limits: SnapshotLimitsFfi
    var web: WKWebView?
    var window: UIWindow?
    var loaded = false, committed = false, failed = false, gone = false, loginSeen = false
    var redirects = 0
    var httpStatus: UInt32 = 0
    var startSite = ""
    private var finish: CheckedContinuation<Void, Never>?
    private var finished = false

    init(engine: ClEngine, ticket: SnapshotTicketFfi, limits: SnapshotLimitsFfi) { self.engine = engine; self.t = ticket; self.limits = limits }

    private func signalLoaded() { if !finished { finished = true; finish?.resume(); finish = nil } }

    func run() async {
        defer { teardown() }
        do {
            startSite = engine.linkSnapshotSiteOf(url: t.url)
            let rules = try await WKContentRuleListStore.default().compileContentRuleList(forIdentifier: "cl-snapshot-\(t.token)", encodedContentRuleList: PageSnapshotRules.json)
            let cfg = WKWebViewConfiguration()
            let store = WKWebsiteDataStore.nonPersistent()
            guard let port = NWEndpoint.Port(rawValue: t.proxyPort) else { throw SnapErr.setup }
            store.proxyConfigurations = [ProxyConfiguration(httpCONNECTProxy: .hostPort(host: "127.0.0.1", port: port))]
            cfg.websiteDataStore = store
            if let rules { cfg.userContentController.add(rules) }
            cfg.userContentController.addUserScript(WKUserScript(source: PageSnapshotRules.noWebRTC, injectionTime: .atDocumentStart, forMainFrameOnly: false))
            cfg.mediaTypesRequiringUserActionForPlayback = .all
            cfg.allowsInlineMediaPlayback = false
            cfg.defaultWebpagePreferences.allowsContentJavaScript = true
            cfg.defaultWebpagePreferences.preferredContentMode = .desktop
            cfg.preferences.javaScriptCanOpenWindowsAutomatically = false
            cfg.preferences.isFraudulentWebsiteWarningEnabled = false
            let size = CGSize(width: CGFloat(limits.viewportWidth), height: CGFloat(limits.viewportHeight))
            let v = WKWebView(frame: CGRect(origin: .zero, size: size), configuration: cfg)
            v.customUserAgent = limits.userAgent
            v.navigationDelegate = self
            v.uiDelegate = self
            v.isInspectable = false
            v.allowsLinkPreview = false
            v.allowsBackForwardNavigationGestures = false
            web = v
            // An OFF-SCREEN window of the app's scene: never on screen, but a real window so the page lays out and paints.
            if let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first {
                let w = UIWindow(windowScene: scene)
                w.frame = CGRect(x: -20000, y: -20000, width: size.width, height: size.height)
                w.windowLevel = UIWindow.Level(rawValue: -1000)
                w.isUserInteractionEnabled = false
                let vc = UIViewController(); vc.view = v
                w.rootViewController = vc
                w.isHidden = false
                window = w
            } else { throw SnapErr.setup }

            let t0 = Date()
            var req = URLRequest(url: URL(string: t.url)!)
            req.setValue("en-US,en;q=0.9", forHTTPHeaderField: "Accept-Language")
            req.httpShouldHandleCookies = false
            v.load(req)
            let cap = t0.addingTimeInterval(Double(limits.hardCapMs) / 1000)
            // did-finish-load + settle, within the hard cap; polled for cancellation.
            while !finished && Date() < cap {
                if engine.linkSnapshotCancelled(token: t.token) { await engine.linkSnapshotAbort(token: t.token, reason: "cancelled"); return }
                try? await Task.sleep(nanoseconds: 100_000_000)
            }
            if loaded && !failed {
                let until = min(Date().addingTimeInterval(Double(limits.settleMs) / 1000), max(cap, Date().addingTimeInterval(0.15)))
                while Date() < until {
                    if engine.linkSnapshotCancelled(token: t.token) { await engine.linkSnapshotAbort(token: t.token, reason: "cancelled"); return }
                    try? await Task.sleep(nanoseconds: 100_000_000)
                }
            }
            loaded = true // from here on nothing navigates
            if gone { await engine.linkSnapshotAbort(token: t.token, reason: "failed"); return }
            if failed { await engine.linkSnapshotAbort(token: t.token, reason: "error"); return }

            // The page facts, in an ISOLATED world; the core validates and judges them.
            var factsJSON: String? = nil
            if let r = try? await withTimeout(1.5, { try await v.evaluateJavaScript(self.t.factsScript, in: nil, contentWorld: .defaultClient) }), JSONSerialization.isValidJSONObject(r),
               let d = try? JSONSerialization.data(withJSONObject: r) { factsJSON = String(data: d, encoding: .utf8) }
            let cfgSnap = WKSnapshotConfiguration()
            cfgSnap.rect = CGRect(origin: .zero, size: size)
            cfgSnap.snapshotWidth = NSNumber(value: Double(size.width))
            let img = try await v.takeSnapshot(configuration: cfgSnap)
            guard let (px, w, h) = Self.rgba(img, size: size) else { await engine.linkSnapshotAbort(token: t.token, reason: "failed"); return }
            let verdict = await engine.linkSnapshotSubmit(token: t.token, factsJson: factsJSON, httpStatus: httpStatus, loginSeen: loginSeen, width: w, height: h, bgra: false, pixels: Data(px))
            NSLog("snapshot verdict=%@ status=%d login=%d", String(describing: verdict), Int(httpStatus), loginSeen ? 1 : 0)
        } catch {
            let ne = error as NSError
            NSLog("snapshot setup/run error %@ %d", ne.domain, ne.code)
            await engine.linkSnapshotAbort(token: t.token, reason: "failed")
        }
    }

    private enum SnapErr: Error { case setup, timeout }

    private func withTimeout<T>(_ s: Double, _ f: @escaping () async throws -> T) async throws -> T {
        try await withThrowingTaskGroup(of: T.self) { g in
            g.addTask { try await f() }
            g.addTask { try await Task.sleep(nanoseconds: UInt64(s * 1e9)); throw SnapErr.timeout }
            let r = try await g.next()!
            g.cancelAll()
            return r
        }
    }

    /// The snapshot as 32-bit RGBA (non-premultiplied alpha is not needed: the page is opaque and the core forces alpha to 255).
    private static func rgba(_ img: UIImage, size: CGSize) -> ([UInt8], UInt32, UInt32)? {
        let w = Int(size.width), h = Int(size.height)
        var data = [UInt8](repeating: 0, count: w * h * 4)
        let ok = data.withUnsafeMutableBytes { p -> Bool in
            guard let ctx = CGContext(data: p.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
                  let cg = img.cgImage else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        return ok ? (data, UInt32(w), UInt32(h)) : nil
    }

    private func teardown() {
        web?.stopLoading()
        web?.navigationDelegate = nil
        web?.uiDelegate = nil
        window?.isHidden = true
        window = nil
        web = nil
        Task { await engine.linkSnapshotAbort(token: t.token, reason: "end") } // a no-op when the core already has its answer
        Task { try? await WKContentRuleListStore.default().removeContentRuleList(forIdentifier: "cl-snapshot-\(t.token)") }
    }

    // MARK: navigation

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard action.targetFrame?.isMainFrame ?? false, let target = action.request.url?.absoluteString else { return .allow }
        if action.shouldPerformDownload { return .cancel }
        if committed == false && redirects == 0 && !loaded && action.navigationType == .other && target == t.url { return .allow } // the first request
        let login = engine.linkSnapshotIsLoginUrl(url: target)
        let https = target.lowercased().hasPrefix("https:")
        if !committed {
            // A server redirect of the page itself (frames load freely, through the same guards).
            redirects += 1
            if login { loginSeen = true; return .cancel }
            return (loaded || redirects > Int(limits.maxRedirects) || !https) ? .cancel : .allow
        }
        // Renderer-initiated (a script, a meta refresh, a click): never after the first load, never to another site.
        if login { loginSeen = true }
        return (loaded || login || engine.linkSnapshotSiteOf(url: target) != startSite || !https) ? .cancel : .allow
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        if response.isForMainFrame, let http = response.response as? HTTPURLResponse { httpStatus = UInt32(http.statusCode) }
        return response.canShowMIMEType ? .allow : .cancel // a download is never taken
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) { committed = true }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { loaded = true; signalLoaded() }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { if (error as NSError).code != NSURLErrorCancelled { failed = true }; signalLoaded() }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { if (error as NSError).code != NSURLErrorCancelled { failed = true }; signalLoaded() }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { gone = true; signalLoaded() }
    func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        // HTTP auth is a login: never answered. (TLS trust uses the system's default evaluation.)
        if challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust { return (.performDefaultHandling, nil) }
        loginSeen = true
        return (.cancelAuthenticationChallenge, nil)
    }

    // MARK: UI (everything denied)

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async {}
    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async -> Bool { false }
    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo) async -> String? { nil }
    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision { .deny }
    func webView(_ webView: WKWebView, requestDeviceOrientationAndMotionPermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo) async -> WKPermissionDecision { .deny }
}

private enum PageSnapshotRules {
    static var json: String { PageSnapshotWorkerRules.ruleJSON }
    static var noWebRTC: String { PageSnapshotWorkerRules.noWebRTC }
}

/// The shared rule texts (kept outside the worker so the session can read them without actor hops).
enum PageSnapshotWorkerRules {
    static let noWebRTC = "(() => { for (const n of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel','RTCSessionDescription','RTCIceCandidate','RTCRtpSender','RTCRtpReceiver','MediaRecorder']) { try { Object.defineProperty(window, n, { value: undefined, configurable: false, writable: false }); } catch (e) {} } try { Object.defineProperty(navigator, 'mediaDevices', { value: undefined, configurable: false }); } catch (e) {} })();"
    /// WebKit content rules accept only a small regex dialect (no alternation, no `(a|b)` groups): every alternative is its OWN rule.
    /// Compiling with an unsupported pattern fails the whole list (WKErrorDomain 6), and the snapshot then fails CLOSED.
    static let ruleJSON: String = {
        var f: [(String, String)] = []   // (url-filter, action)
        // ORDER MATTERS: "ignore-previous-rules" cancels every rule above it, so the :443 exception comes FIRST (right after the any-port block)
        // and every other refusal below it still applies to a :443 URL (a private literal on :443 is still blocked).
        for scheme in ["https", "wss"] { f.append(("^\(scheme)://[^/:]*:[0-9]+", "block")) }
        for scheme in ["https", "wss"] { f.append(("^\(scheme)://[^/:]*:443/", "ignore-previous-rules")); f.append(("^\(scheme)://[^/:]*:443$", "ignore-previous-rules")) }
        f.append(("^http://", "block")); f.append(("^ws://", "block"))
        let hosts4 = ["127\\.", "10\\.", "192\\.168\\.", "169\\.254\\.", "172\\.1[6-9]\\.", "172\\.2[0-9]\\.", "172\\.3[01]\\.",
                      "100\\.6[4-9]\\.", "100\\.[7-9][0-9]\\.", "100\\.1[01][0-9]\\.", "100\\.12[0-7]\\.", "0\\."]
        for h in hosts4 { f.append(("^https?://\(h)", "block")) }
        f.append(("^https?://\\[", "block"))
        f.append(("^https?://localhost", "block"))
        for suffix in ["local", "internal", "localhost"] {
            for scheme in ["https", "wss"] {
                f.append(("^\(scheme)://[^/]*\\.\(suffix)[:/]", "block"))
                f.append(("^\(scheme)://[^/]*\\.\(suffix)$", "block"))
            }
        }
        let rules: [[String: Any]] = f.map { ["trigger": ["url-filter": $0.0], "action": ["type": $0.1]] }
        let data = (try? JSONSerialization.data(withJSONObject: rules, options: [.sortedKeys])) ?? Data("[]".utf8)
        return String(data: data, encoding: .utf8) ?? "[]"
    }()
}
