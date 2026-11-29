#if DEBUG
import Foundation
import UserNotifications

/// DEV ONLY (compiled out of Release, with the extension sources it calls): runs the Notification Service Extension's own code
/// (`NotificationService.didReceive`, the lean core, the builder) inside a fresh launch of the app, BEFORE the app opens its database,
/// then exits. Why: on Xcode 27.2 `xcrun simctl push` hands the alert straight to the notification centre (CoreSimulatorBridge
/// "Adding notification request") and never launches a service extension, so the simulator cannot run the real extension process.
///   SIMCTL_CHILD_CL_DEV_NSE_SELFTEST=1 xcrun simctl launch <udid> chat.cipherline.app
/// The content the extension hands back is posted 2 s later (the app is gone by then, so it banners over the home screen exactly as
/// iOS would show the extension's result), and a summary is written to `<group>/Library/nse-selftest.json`.
enum NseSelfTest {
    static func run() {
        guard DevHooks.env["CL_DEV_NSE_SELFTEST"] != nil else { return }
        let c = UNMutableNotificationContent()
        c.title = NsePlan.fallbackTitle; c.body = NsePlan.fallbackBody; c.sound = .default; c.userInfo = ["t": "wake"]
        let req = UNNotificationRequest(identifier: UUID().uuidString, content: c, trigger: nil)
        // The app is frontmost while this runs inside its launch: give the notification centre a delegate to ask (an extension
        // process is never frontmost, so the real extension never meets this).
        UNUserNotificationCenter.current().delegate = presenter
        let svc = NotificationService()
        let box = Box()
        let t0 = Date()
        svc.didReceive(req) { content in box.set(content) }
        // Spin the main run loop (the extension's work runs off it) until it hands content back, or iOS's ~30 s would have run out.
        while box.get() == nil && Date().timeIntervalSince(t0) < 29 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        var expired = false
        if box.get() == nil { expired = true; svc.serviceExtensionTimeWillExpire() }
        let ms = Int(Date().timeIntervalSince(t0) * 1000)
        let out = box.get() ?? c
        var summary: [String: Any] = ["ms": ms, "expired": expired, "title": out.title, "subtitle": out.subtitle, "body": out.body,
                                      "sound": out.sound != nil, "thread": out.threadIdentifier, "mark": out.userInfo[NsePlan.markKey] as? String ?? "",
                                      "has_conversation": out.userInfo["conversation_id"] != nil, "category": out.categoryIdentifier, "badge": out.badge?.intValue ?? -1]
        if #available(iOS 15.0, *) { summary["interruption"] = out.interruptionLevel.rawValue; summary["communication"] = out.targetContentIdentifier != nil || out.title != c.title }
        if let u = SharedStore.groupRoot?.appendingPathComponent("Library/nse-selftest.json"), let d = try? JSONSerialization.data(withJSONObject: summary, options: [.sortedKeys]) { try? d.write(to: u) }
        NSLog("nse-selftest %@", String(describing: summary))
        let posted = DispatchSemaphore(value: 0)
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: req.identifier, content: out, trigger: UNTimeIntervalNotificationTrigger(timeInterval: 2, repeats: false))) { _ in posted.signal() }
        while posted.wait(timeout: .now()) == .timedOut && Date().timeIntervalSince(t0) < 33 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        exit(0)
    }

    private static let presenter = Presenter()
    private final class Presenter: NSObject, UNUserNotificationCenterDelegate {
        func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) { completionHandler([.banner, .list, .sound]) }
    }

    private final class Box: @unchecked Sendable {
        private let lock = NSLock(); private var v: UNNotificationContent?
        func set(_ c: UNNotificationContent) { lock.lock(); if v == nil { v = c }; lock.unlock() }
        func get() -> UNNotificationContent? { lock.lock(); defer { lock.unlock() }; return v }
    }
}
#endif
