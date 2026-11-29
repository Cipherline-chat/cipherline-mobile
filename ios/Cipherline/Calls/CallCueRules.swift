import Foundation

/// Which join / leave cue a roster change earns, desktop `CallPane.tsx` CallAudioEffects:
///  - head-count UP past 1 after the 2 s settle window (LiveKit discovers the people already there one by one)  -> join
///  - head-count DOWN (no settle window: someone leaving is never part of the discovery burst)                  -> leave
///  - the own join cue plays once on connect, the own leave cue when you hang up (SidebarConference.handleLeave).
/// Foundation only so the logic tests can compile it. Android twin: `CallCueRules` in CallSounds.kt.
enum CallCueRules {
    enum Roster { case join, leave }
    static let settleSeconds: TimeInterval = 2

    static func rosterCue(previous: Int, now: Int, sinceConnect: TimeInterval) -> Roster? {
        if now > previous && now > 1 && sinceConnect > settleSeconds { return .join }
        if now < previous { return .leave }
        return nil
    }
}
