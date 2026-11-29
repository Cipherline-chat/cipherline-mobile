import Foundation

/// The app's logger (security-3 A-2, the twin of Android's `ClLog`).
///
/// `NSLog` writes to the system log in EVERY build, and its arguments are not redacted: anyone who attaches the phone to a Mac (Console,
/// `sysdiagnose`, a profile-enabled log capture) reads them. The ~100 calls in this module name calls, conversations, peers and error
/// texts that can carry a LiveKit URL with its token. This file declares a module-local `NSLog` with Foundation's own signature, so
/// every existing call resolves here (a declaration in the current module shadows the imported one) and does nothing outside a DEBUG
/// build. The extensions are separate targets and do not log.
func NSLog(_ format: String, _ args: CVarArg...) {
    #if DEBUG
    withVaList(args) { NSLogv(format, $0) }
    #endif
}
