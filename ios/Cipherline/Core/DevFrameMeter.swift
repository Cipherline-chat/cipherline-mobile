import UIKit
import Combine

#if DEBUG
/// DEV ONLY (ios-jank): frame-time meter for scripted scroll / navigation runs. `SIMCTL_CHILD_CL_DEV_FRAMELOG=<file>` appends one line per
/// 500 ms: `epoch frames slow(>1.5x) bad(>2.5x) worstMs meanMs`. A "frame" is one CADisplayLink callback on the main run loop, so a main-thread
/// stall (layout, body re-evaluation, FFI) shows as a long gap. Compiled out of Release.
/// ios-120-all: each line also carries the frame duration the display granted (`targetTimestamp - timestamp`: 8.33 ms = 120 Hz, 16.67 = 60)
/// and the share of frames the full-rate booster was running for; `# link …` / `# boost …` notes record every display link's requested range
/// and each boost's achieved cadence.
final class DevFrameMeter: NSObject {
    static let shared = DevFrameMeter()
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var frames = 0, slow = 0, bad = 0
    private var worst: CFTimeInterval = 0, sum: CFTimeInterval = 0
    private var granted: CFTimeInterval = 0, boosted = 0
    private var windowStart: CFTimeInterval = 0
    private var path = ""

    func startIfRequested() {
        guard link == nil, let p = ProcessInfo.processInfo.environment["CL_DEV_FRAMELOG"], !p.isEmpty else { return }
        path = p
        let l = CADisplayLink(target: self, selector: #selector(tick(_:)))
        // `CL_DEV_FRAMELOG_PASSIVE=1`: the meter asks for nothing itself, so on a phone it shows the rate the APP's own requests produce.
        if ProcessInfo.processInfo.environment["CL_DEV_FRAMELOG_PASSIVE"] == nil { l.preferredFrameRateRange = ClFrameRate.interactive }
        l.add(to: .main, forMode: .common)
        link = l
        installBusyObserver()
        let r = l.preferredFrameRateRange
        note(String(format: "meter range=%.0f-%.0f preferred=%.0f maxFPS=%d", r.minimum, r.maximum, r.preferred ?? 0, UIScreen.main.maximumFramesPerSecond))
        for n in pending { note(n) }
        pending.removeAll()
    }

    // smooth-ios: main-thread BUSY time per display frame (run-loop afterWaiting -> beforeWaiting), the 4th field of each `# f` line. The
    // simulator's display runs at 60 Hz, so a frame gap cannot show whether the main thread fit an 8.33 ms (120 Hz) budget; this can.
    private var busy: CFTimeInterval = 0
    private var busyStart: CFTimeInterval = 0
    private func installBusyObserver() {
        let o = CFRunLoopObserverCreateWithHandler(kCFAllocatorDefault, CFRunLoopActivity.afterWaiting.rawValue | CFRunLoopActivity.beforeWaiting.rawValue, true, 0) { [weak self] _, act in
            guard let self else { return }
            let now = CACurrentMediaTime()
            if act == .afterWaiting { self.busyStart = now } else if self.busyStart > 0 { self.busy += now - self.busyStart; self.busyStart = 0 }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), o, .commonModes)
    }
    /// Busy time since the last call (an iteration still running is split at now).
    private func takeBusy() -> CFTimeInterval {
        if busyStart > 0 { let now = CACurrentMediaTime(); busy += now - busyStart; busyStart = now }
        defer { busy = 0 }
        return busy
    }

    /// A `# <text> <epoch>` line in the frame log (display-link requests, boosts). Notes before the meter started are kept until it does.
    private var pending: [String] = []
    func note(_ text: String) {
        guard !path.isEmpty else { if pending.count < 50 { pending.append(text) }; return }
        mark(text)
    }

    // MARK: scripted input (no XCUITest: its accessibility snapshots of a 150-row list cost ~90 % of the main thread and swamp every number)
    // `<framelog>.cmd` holds one command, deleted when read:
    //   `scroll <label> <seconds> <points/second>`  - drives the biggest on-screen vertical UIScrollView up and down at that speed
    //   `type <label> <count> <interval-ms>`        - insertText("a") into the first responder, like a hardware keyboard
    //   `back <label> <seconds> <fraction> [sign]`   - a scripted swipe through SwipeCenter.handle: drags `fraction` of the width over `seconds`, then lifts
    //                                                  (sign +1 = swipe back / pager to the left page, -1 = pager to the next page / swipe-in opener)
    //   `open <label> <seconds> <conversation id>`   - ios-120-all: opens that chat the way a tapped notification does (push.openRequest) and measures
    //                                                  the push slide + first render for `seconds`
    //   `window <label> <seconds>`                   - smooth-ios: a labelled measuring window that drives nothing: a UI test does the REAL touch
    //                                                  (XCUITest coordinate drags / taps) right after writing it
    //   `nav <label> <seconds> <target>`             - smooth-ios: opens a root page through its navigator and measures for `seconds`:
    //                                                  `profile:<user id>`, `members:<server id>`, or `close` (closes both)
    private var prepSink: AnyCancellable?
    private var script: (kind: String, label: String, until: CFTimeInterval, rate: Double, interval: Double, nextAt: CFTimeInterval)?
    private var dragStart: CFTimeInterval = 0, dragSeconds: Double = 0.3, dragFraction: CGFloat = 0.6, dragSign: CGFloat = 1, dragPhase = 0
    private weak var driven: UIScrollView?
    private var dir: CGFloat = 1
    private func mark(_ s: String) {
        let line = "# \(s) \(Date().timeIntervalSince1970)\n"
        if let h = FileHandle(forWritingAtPath: path) { h.seekToEndOfFile(); h.write(Data(line.utf8)); try? h.close() }
    }
    private func pollCommand(_ now: CFTimeInterval) {
        let cmdPath = path + ".cmd"
        if script == nil, let txt = try? String(contentsOfFile: cmdPath, encoding: .utf8) {
            try? FileManager.default.removeItem(atPath: cmdPath)
            let p = txt.split(separator: " ").map(String.init)
            guard p.count >= 3, p.count >= 4 || p[0] == "window" else { return }
            if p[0] == "scroll" {
                script = ("scroll", p[1], now + (Double(p[2]) ?? 5), Double(p[3]) ?? 1500, 0, 0)
                driven = Self.biggestScroller(); dir = 1; mark("begin \(p[1])")
            } else if p[0] == "back" {
                dragSeconds = Double(p[2]) ?? 0.3; dragFraction = CGFloat(Double(p[3]) ?? 0.6); dragSign = p.count > 4 ? CGFloat(Double(p[4]) ?? 1) : 1
                dragStart = now; dragPhase = 0
                script = ("back", p[1], now + dragSeconds + 1.2, 0, 0, 0)
                mark("begin \(p[1])")
            } else if p[0] == "open" {
                script = ("open", p[1], now + (Double(p[2]) ?? 1.5), 0, 0, 0); dragStart = now
                mark("begin \(p[1])")
                let id = p[3].trimmingCharacters(in: .whitespacesAndNewlines)
                MainActor.assumeIsolated { Push.shared.openRequest = id }
            } else if p[0] == "window" {
                script = ("window", p[1], now + (Double(p[2].trimmingCharacters(in: .whitespacesAndNewlines)) ?? 1.5), 0, 0, 0); dragStart = now
                mark("begin \(p[1])")
            } else if p[0] == "nav" {
                script = ("nav", p[1], now + (Double(p[2]) ?? 1.5), 0, 0, 0); dragStart = now
                mark("begin \(p[1])")
                let t = p[3].trimmingCharacters(in: .whitespacesAndNewlines)
                MainActor.assumeIsolated { Self.navigate(t) }
            } else if p[0] == "press" {
                // smooth-ios: `press <label> <seconds> <conversation id> <hold ms>`: the timeline of a real tap on a Home chat row, through the same
                // calls PressAhead and the row's button make: touch-down (ThreadNav.pressBegan), then after `hold` the lift (pressEnded) and the
                // tap's open. The log marks `down`, `prepared` (the pre-build mounted), `tap`, and every frame after.
                let id = p[3].trimmingCharacters(in: .whitespacesAndNewlines)
                let hold = (Double(p.count > 4 ? p[4].trimmingCharacters(in: .whitespacesAndNewlines) : "100") ?? 100) / 1000
                guard let c = MainActor.assumeIsolated({ Core.shared.engine.conversation(conversationId: id) }) else { return }
                script = ("press", p[1], now + (Double(p[2]) ?? 1.5), 0, 0, 0); dragStart = now
                mark("begin \(p[1])")
                let t0 = CACurrentMediaTime()
                prepSink = MainActor.assumeIsolated { ThreadNav.shared.$prepared.sink { [weak self] v in if v?.id == id { self?.mark(String(format: "prepared +%.1fms", (CACurrentMediaTime() - t0) * 1000)) } } }
                mark("down")
                MainActor.assumeIsolated { ThreadNav.shared.pressBegan(c) }
                DispatchQueue.main.asyncAfter(deadline: .now() + hold) { [weak self] in
                    self?.mark(String(format: "tap +%.1fms", (CACurrentMediaTime() - t0) * 1000))
                    MainActor.assumeIsolated { ThreadNav.shared.pressEnded(id); ThreadNav.shared.open = c }
                }
            } else if p[0] == "type" {
                let n = Double(p[2]) ?? 30
                script = ("type", p[1], now + n * (Double(p[3]) ?? 90) / 1000 + 0.5, 0, (Double(p[3]) ?? 90) / 1000, now)
                mark("begin \(p[1])")
            }
        }
    }
    /// smooth-ios: AppRoot opens Settings on this (DEBUG), in any tree (Settings was AppRoot `@State` before RootNav).
    static let openSettings = Notification.Name("cl.dev.openSettings")
    /// nav-ios: ThreadView acts on these (`emoji`, `emoji-close`, `lightbox`, `lightbox-close`): the state a tap writes.
    static let threadAction = Notification.Name("cl.dev.threadAction")
    /// nav-ios: the lightbox's preview (a tapped thumbnail is already decoded; this one is too).
    static let previewImage: UIImage = {
        let f = UIGraphicsImageRendererFormat(); f.scale = 1; f.opaque = true
        return UIGraphicsImageRenderer(size: CGSize(width: 600, height: 450), format: f).image { c in UIColor.systemTeal.setFill(); c.fill(CGRect(x: 0, y: 0, width: 600, height: 450)) }
    }()
    @MainActor private static func navigate(_ t: String) {
        if t == "settings" { NotificationCenter.default.post(name: openSettings, object: nil); return }
        // nav-ios: pill-tab switch (the pill's tap calls the same settle), server switch (ServersView's DEV .srv hook), a Settings pane,
        // composer keyboard, Home search field, emoji picker, image viewer.
        if t.hasPrefix("page:"), let i = Int(t.dropFirst(5)) { HomePager.dev?.settle(to: i, reduce: false); return }
        if t.hasPrefix("server:"), let p = DevPerf.path { try? String(t.dropFirst(7)).write(toFile: p + ".srv", atomically: true, encoding: .utf8); return }
        if t.hasPrefix("pane:") { SettingsPaneNav.shared.open = SettingsPane(rawValue: String(t.dropFirst(5))); return }
        if t == "focus" || t == "blur" || t == "focus-search" {
            guard let w = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.windows.first(where: \.isKeyWindow) }).first else { return }
            if t == "blur" { w.endEditing(true); return }
            if t == "focus" { editableTextView(w)?.becomeFirstResponder(); return }
            searchField(w)?.becomeFirstResponder(); return
        }
        if ["emoji", "emoji-close", "lightbox", "lightbox-close"].contains(t) { NotificationCenter.default.post(name: threadAction, object: t); return }
        if t == "settings-close" { SwipeCenter.shared.devDrag(phase: 0, t: 0, fraction: 0.6, sign: 1); SwipeCenter.shared.devDrag(phase: 2, t: 1, fraction: 0.6, sign: 1); return }
        // `prep:<conversation id>`: a finger resting on that chat's row (ThreadNav.pressBegan) with no lift, so its page is pre-built and stays
        // pre-built (accessibility check: a pre-built page must not be in the accessibility tree). `unprep:<id>` lifts it.
        if t.hasPrefix("prep:"), let c = Core.shared.engine.conversation(conversationId: String(t.dropFirst(5))) { ThreadNav.shared.pressBegan(c); return }
        if t.hasPrefix("unprep:") { ThreadNav.shared.pressEnded(String(t.dropFirst(7))); return }
        if t.hasPrefix("profile:") { ProfileNav.shared.userId = String(t.dropFirst(8)) }
        else if t.hasPrefix("members:") { let id = String(t.dropFirst(8)); ServerPageNav.shared.members = .init(id: id, name: id) }
        else if t == "close" { ProfileNav.shared.userId = nil; ServerPageNav.shared.members = nil }
    }
    private static func biggestScroller() -> UIScrollView? {
        guard let w = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.windows.first(where: \.isKeyWindow) }).first else { return nil }
        var best: UIScrollView?; var bestH: CGFloat = 0
        func walk(_ v: UIView) {
            if let sv = v as? UIScrollView, !sv.isHidden, sv.alpha > 0.01, sv.bounds.height > 200, sv.contentSize.height > sv.bounds.height * 1.5,
               w.bounds.intersects(sv.convert(sv.bounds, to: w)), sv.contentSize.height > bestH { best = sv; bestH = sv.contentSize.height }
            v.subviews.forEach(walk)
        }
        walk(w); return best
    }
    private static func firstResponder(_ v: UIView) -> UIView? {
        if v.isFirstResponder { return v }
        for s in v.subviews { if let r = firstResponder(s) { return r } }
        return nil
    }
    /// nav-ios: the first visible, on-screen text field whose placeholder says "Search".
    private static func searchField(_ v: UIView) -> UITextField? {
        if let t = v as? UITextField, !t.isHidden, t.window != nil, ((t.placeholder ?? "") + " " + (t.accessibilityLabel ?? "")).localizedCaseInsensitiveContains("search"),
           let w = t.window, w.bounds.intersects(t.convert(t.bounds, to: w)) { return t }
        for s in v.subviews { if let r = searchField(s) { return r } }
        return nil
    }
    /// The composer's text view when nothing has focus yet (a tap by coordinates does not always reach it on the simulator).
    private static func editableTextView(_ v: UIView) -> UITextView? {
        if let t = v as? UITextView, t.isEditable, !t.isHidden, t.window != nil { return t }
        for s in v.subviews { if let r = editableTextView(s) { return r } }
        return nil
    }
    private func runScript(_ now: CFTimeInterval, _ dt: CFTimeInterval) {
        guard let sc = script else { return }
        if now >= sc.until { mark("end \(sc.label)"); script = nil; return }
        if sc.kind == "back" {
            let t = CGFloat((now - dragStart) / dragSeconds)
            if dragPhase == 0 { SwipeCenter.shared.devDrag(phase: 0, t: 0, fraction: dragFraction, sign: dragSign); dragPhase = 1 }
            else if dragPhase == 1 {
                if t >= 1 { SwipeCenter.shared.devDrag(phase: 2, t: 1, fraction: dragFraction, sign: dragSign); dragPhase = 2 }
                else { SwipeCenter.shared.devDrag(phase: 1, t: t, fraction: dragFraction, sign: dragSign) }
            }
        } else if sc.kind == "scroll", let sv = driven {
            let minY = -sv.adjustedContentInset.top, maxY = max(minY, sv.contentSize.height - sv.bounds.height + sv.adjustedContentInset.bottom)
            var y = sv.contentOffset.y + dir * CGFloat(sc.rate * dt)
            if y >= maxY { y = maxY; dir = -1 } else if y <= minY { y = minY; dir = 1 }
            sv.setContentOffset(CGPoint(x: sv.contentOffset.x, y: y), animated: false)
        } else if sc.kind == "type", now >= sc.nextAt {
            script?.nextAt = now + sc.interval
            if let w = UIApplication.shared.connectedScenes.compactMap({ ($0 as? UIWindowScene)?.windows.first(where: \.isKeyWindow) }).first,
               let r = Self.firstResponder(w) as? UIKeyInput { r.insertText("a") }
        }
    }

    @objc private func tick(_ l: CADisplayLink) {
        let now = l.timestamp
        pollCommand(now)
        if last > 0 { runScript(now, now - last) }
        defer { last = now }
        guard last > 0 else { windowStart = now; return }
        let dt = now - last
        let expected = max(l.targetTimestamp - l.timestamp, 1.0 / 120)
        frames += 1; sum += dt; worst = max(worst, dt)
        granted += l.targetTimestamp - l.timestamp
        if FrameRateBoost.shared.running { boosted += 1 }
        // ios-120-all: every frame of a scripted interaction (`# f <gap ms> <granted ms>`), for the frame-interval distribution per interaction.
        let b = takeBusy()
        if script != nil { mark(String(format: "f %.2f %.2f %.2f", dt * 1000, (l.targetTimestamp - l.timestamp) * 1000, b * 1000)) }
        if script?.kind == "back", dt > expected * 1.5 { mark(String(format: "slow %.1fms phase=%d t=%.3f", dt * 1000, dragPhase, now - dragStart)) }
        if script?.kind == "open" || script?.kind == "window" || script?.kind == "nav" || script?.kind == "press", dt > expected * 1.5 { mark(String(format: "slow %.1fms t=%.3f", dt * 1000, now - dragStart)) }
        if dt > expected * 1.5 { slow += 1 }
        if dt > expected * 2.5 { bad += 1 }
        if now - windowStart >= 0.5 {
            let line = String(format: "%.3f %d %d %d %.1f %.2f %.2f %d\n", Date().timeIntervalSince1970, frames, slow, bad, worst * 1000, frames > 0 ? sum / Double(frames) * 1000 : 0,
                              frames > 0 ? granted / Double(frames) * 1000 : 0, frames > 0 ? boosted * 100 / frames : 0)
            if let h = FileHandle(forWritingAtPath: path) { h.seekToEndOfFile(); h.write(Data(line.utf8)); try? h.close() }
            else { FileManager.default.createFile(atPath: path, contents: Data(line.utf8)) }
            frames = 0; slow = 0; bad = 0; worst = 0; sum = 0; windowStart = now; granted = 0; boosted = 0
        }
    }
}
#endif
