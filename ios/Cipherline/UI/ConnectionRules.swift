import Foundation

// offline-banner: what the UI says about the connection. Pure (no UIKit / FFI) so the logic-test target compiles it.
//
// The core tells the screens a JUDGED state (cl-sync conn_judge): `Open` (also while a blip is still inside its grace period, or while
// REST still works), `Connecting` (a cold start that is slow), `Reconnecting` (an outage the core is sure of), `Paused` (the socket was
// closed on purpose: a backgrounded phone is woken by push) and `Stopped` (no socket task: launch, sign-out, a gate screen owns the
// reason). Only `Reconnecting` means "you cannot reach Cipherline". `Paused` and `Stopped` used to read "Offline" in the headers, so a
// socket that was closed for battery (or never reopened) said "Offline" over an app that was syncing fine over HTTP.

/// The line a header shows under its title for the judged connection state; `nil` = nothing to say.
func connectionLabel(_ s: String) -> String? {
    if s.hasPrefix("Reconnecting") { return "Reconnecting…" }
    if s == "Connecting" { return "Connecting…" }
    return nil
}

/// Settings > Diagnostics: the state as the core reports it, in words (that screen is the place that may say "Paused" / "Stopped").
func connectionRawLabel(_ s: String) -> String {
    if s.hasPrefix("Reconnecting") { return "Reconnecting…" }
    switch s {
    case "Open": return "Connected"
    case "Connecting": return "Connecting…"
    case "Paused": return "Paused (app in the background)"
    case "Stopped": return "Not connected"
    default: return s
    }
}

/// Only a socket that waits to redial is an outage. Drives the "Queued — waiting for connection" caption and the strip.
func connectionIsOutage(_ s: String) -> Bool { s.hasPrefix("Reconnecting") }

/// What the event bus does with a socket-state event while the app may be off screen (Android `connectionGate`): a `Paused` / `Connecting`
/// / `Stopped` that happens while nobody is looking must not be the first thing the person sees on return, and an `Open` is replayed on
/// return. A `Reconnecting` ALWAYS passes: the core's judge announces a change once, so a dropped outage notice would leave the screens
/// saying "connected" over a phone that really is offline until the next change.
enum ConnGate: Equatable { case pass, holdOpen, drop }

func connectionGate(onScreen: Bool, state: String) -> ConnGate {
    if onScreen || state.hasPrefix("Reconnecting") { return .pass }
    return state == "Open" ? .holdOpen : .drop
}
