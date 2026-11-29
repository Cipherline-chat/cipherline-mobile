import Foundation

/// iPhone share audio as its own Watch-gated stream: the decisions (docs/specs/ios-share-audio-fork.md; Android `ShareAudioMode` +
/// `CallRoom.startShareAudio`). Pure, so the mode decision, token handling, key mirroring and teardown order are unit tests; the
/// I/O (`ShareAudioConn`, `CallRoom`) only carries them out.
///
/// `.helper` = its own end-to-end-encrypted stream (Watch-gated on the viewer side). `.mixed` = the FALLBACK when the helper is not
/// available (server flag off / route missing / helper failed): the sound is mixed into the microphone track like Android's mixed
/// mode (silent while the mic is off, not Watch-gated), and viewers on phones start watching that share on their own
/// (`ShareAutoWatch`). `.off` = no share sound is sent (no key, or nothing to send). The helper path never touches the call's own
/// connection; the mixed path is the only code that feeds share sound into the call's microphone.
enum ShareAudioMode: Equatable { case off, helper, mixed }

/// When to fall back to mixing after the helper ended in `.off(reason)`.
enum ShareAudioFallback {
    /// Every "the helper is not available" reason falls back (the owner's call: a share with sound beats a silent one). Not without
    /// the call key (nothing local is sent without it) and not when there is no share to carry sound for.
    static func mixedAfter(_ reason: ShareAudioReason) -> Bool {
        switch reason {
        case .serverRefused, .networkExhausted, .shareNotListed, .badGrant, .unexpectedHost, .connectFailed, .lost: return true
        case .noKey, .notSharing: return false
        }
    }
}

/// How the token request's failure reads (pure; Android `ShareAudioHelper.tokenFailureIsTransient`).
enum ShareAudioFetchClass {
    /// The server's words for "LiveKit does not list your screen share yet".
    static let notListedMessage = "Not sharing a screen in this call"
    static func classify(network: Bool, message: String?) -> ShareAudioLifecycle.Fetch {
        if network { return .network }
        if message?.contains(notListedMessage) == true { return .notListed }
        return .refused
    }
}

/// What the server hands out for `POST /v1/calls/:room/share-audio-token`.
struct ShareAudioGrant: Equatable {
    let token: String
    let url: String
    let identity: String

    /// nil = unusable: never connect on a guess. The identity must be THIS user's helper identity, so a grant for somebody else's
    /// (or a plain person's) identity is refused.
    static func parse(_ json: String?, userId: String?) -> ShareAudioGrant? {
        guard let json, let data = json.data(using: .utf8), let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let token = (o["token"] as? String).flatMap({ $0.isEmpty ? nil : $0 }),
              let url = (o["livekit_url"] as? String).flatMap({ $0.isEmpty ? nil : $0 }),
              let identity = o["identity"] as? String, ShareAudioHelper.isHelper(identity),
              let userId, !userId.isEmpty, identity == ShareAudioHelper.helperIdentity(userId: userId) else { return nil }
        return ShareAudioGrant(token: token, url: url, identity: identity)
    }
}

enum ShareAudioReason: String, Equatable {
    case noKey            // refuse to send share audio without the call key (no unencrypted path)
    case notSharing       // the share is not up
    case serverRefused    // the server answered no (404 = server without the route / flag off, 403, 503...): never retried
    case networkExhausted // network errors, retries used up
    case shareNotListed   // the server kept saying "you are not sharing a screen" for the whole wait (LiveKit never listed the share)
    case badGrant         // the answer was not a usable helper grant
    case unexpectedHost   // the LiveKit address is not this deployment's
    case connectFailed
    case lost             // the helper connection dropped (one retry already used)
}

/// The helper's life, as a reducer: `(state, event) -> (state, actions)`.
enum ShareAudioLifecycle {
    /// `afterLoss`: this run is the ONE retry after the helper connection dropped (a second drop ends share audio for the share).
    enum State: Equatable {
        case idle
        case requesting(attempt: Int, afterLoss: Bool)
        case waiting(attempt: Int, afterLoss: Bool)   // network error; a retry is scheduled
        case connecting(ShareAudioGrant, afterLoss: Bool)
        case live(ShareAudioGrant, afterLoss: Bool)
        case off(ShareAudioReason)
    }

    /// The server's answer, abstracted from `ClError`: `.refused` = `.Failed` (the server said no), `.network` = `.Network`.
    /// `.notListed` = the server's 403 "Not sharing a screen in this call": LiveKit has not LISTED our screen share yet. On a phone
    /// that can take many seconds (a still screen sends almost no frames, and the server lists a track only once media arrives), so it
    /// is retried on its own, longer schedule (`notListedBackoff`) instead of being believed (Android retries it too).
    enum Fetch: Equatable { case ok(String), refused, notListed, network }

    enum Event: Equatable {
        case shareUp(hasKey: Bool)             // the share's video is published
        case fetched(Fetch, userId: String?, hostAllowed: Bool)
        case retryDue
        case connectResult(Bool)
        case lost                              // the helper connection dropped after it was live
        case shareDown                         // share stopped / broadcast ended
        case callEnded                         // leave / call end
    }

    enum Action: Equatable {
        case requestToken
        case scheduleRetry(after: Double)
        case connect(ShareAudioGrant)
        case teardown                           // helper only: ShareAudioConn.stop()
        case log(String)
    }

    /// Network errors back off 1 s, 2 s, 4 s (3 retries after the first try); anything the server answered is final.
    static let backoff: [Double] = [1, 2, 4]
    /// "Not listed as sharing yet": ~30 s in all (1+1+1+2+2+3+3+4+4+5+5), then the fallback. The Watch gate costs nothing while
    /// waiting; the sound is simply not sent yet (the mixed fallback only starts when this is used up).
    static let notListedBackoff: [Double] = [1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5]

    static func reduce(_ state: State, _ event: Event) -> (State, [Action]) {
        switch (state, event) {
        // Stop events win in every state: teardown order is "helper first, always".
        case (.idle, .shareDown), (.idle, .callEnded), (.off, .shareDown), (.off, .callEnded):
            return (.idle, [])
        case (_, .shareDown):
            return (.idle, [.teardown, .log("share ended")])
        case (_, .callEnded):
            return (.idle, [.teardown, .log("call ended")])

        case (.idle, .shareUp(let hasKey)):
            guard hasKey else { return (.off(.noKey), [.log("no call key: no share audio")]) }
            return (.requesting(attempt: 0, afterLoss: false), [.requestToken])

        case (.requesting(let attempt, let afterLoss), .fetched(let fetch, let userId, let hostAllowed)):
            switch fetch {
            case .refused:
                return (.off(.serverRefused), [.log("server answered no (route missing / flag off / not sharing): no share audio")])
            case .notListed:
                guard attempt < notListedBackoff.count else { return (.off(.shareNotListed), [.log("the server never listed the share: no helper")]) }
                return (.waiting(attempt: attempt + 1, afterLoss: afterLoss), [.scheduleRetry(after: notListedBackoff[attempt]), .log("share not listed yet, retry \(attempt + 1)")])
            case .network:
                guard attempt < backoff.count else { return (.off(.networkExhausted), [.log("network errors: no share audio")]) }
                return (.waiting(attempt: attempt + 1, afterLoss: afterLoss), [.scheduleRetry(after: backoff[attempt])])
            case .ok(let json):
                guard let grant = ShareAudioGrant.parse(json, userId: userId) else { return (.off(.badGrant), [.log("unusable grant: no share audio")]) }
                guard hostAllowed else { return (.off(.unexpectedHost), [.log("grant carries an unexpected LiveKit address: no share audio")]) }
                return (.connecting(grant, afterLoss: afterLoss), [.connect(grant)])
            }

        case (.waiting(let attempt, let afterLoss), .retryDue):
            return (.requesting(attempt: attempt, afterLoss: afterLoss), [.requestToken])

        case (.connecting(let grant, let afterLoss), .connectResult(let ok)):
            return ok ? (.live(grant, afterLoss: afterLoss), [.log("share audio rides its own connection")])
                      : (.off(.connectFailed), [.teardown, .log("helper connection failed: no share audio")])

        case (.live(_, let afterLoss), .lost):
            // One reconnect attempt per share; a second loss ends it (the call itself is never affected).
            guard !afterLoss else { return (.off(.lost), [.teardown, .log("helper lost twice: no share audio")]) }
            return (.requesting(attempt: 0, afterLoss: true), [.teardown, .requestToken, .log("helper lost: one retry")])

        default:
            return (state, []) // an event that does not apply in this state (a late timer, a duplicate): ignore
        }
    }
}

/// Mirroring the call key into the helper's key provider: same slots the main provider got.
enum ShareAudioKeys {
    /// Ring slots to install `raw` at: the epoch's own slot (when not 0) AND slot 0 (the one the sender uses), like `CallRoom.setKey`.
    /// Empty = refuse (never install an empty key).
    static func slots(raw: Data, ringIndex: Int32) -> [Int32] {
        guard !raw.isEmpty else { return [] }
        return ringIndex != 0 ? [ringIndex, 0] : [0]
    }
}

/// Order the helper is taken apart in: stop FEEDING first (the extension is told to stop sending, the sample feed is cleared), then
/// leave the room (this unpublishes the track), then release the factory / audio device (only once nothing can still be using it).
enum ShareAudioTeardown {
    enum Step: Equatable { case detachTap, clearFeed, disconnectRoom, releaseSource }
    static let order: [Step] = [.detachTap, .clearFeed, .disconnectRoom, .releaseSource]
}
