import Foundation
import LiveKit

/// DEBUG builds only (compiled to nothing in Release; the env var does not exist there either).
/// `SIMCTL_CHILD_CL_DEV_SHAREAUDIO_LOOPBACK=call` runs the in-process share-audio loopback once, right after a call connects: a tone through
/// a second peer-connection factory + audio device (plain, E2EE right key, E2EE wrong key) into a PCM sink, measured. It never touches the
/// microphone or the call's audio device; the result line proves that by comparing the audio session before and after.
enum ShareAudioDebug {
    #if DEBUG
    private static var ran = false
    static func run(_ when: String) {
        guard !ran, DevHooks.env["CL_DEV_SHAREAUDIO_LOOPBACK"] == when else { return }
        ran = true
        NSLog("[share-audio] loopback (\(when)) starting; session=\(ShareAudioConn.sessionLine())")
        Task.detached {
            let r = await ExternalAudioLoopbackCheck.run()
            NSLog("[share-audio] loopback (\(when)) done:\n\(r.summary)\n[share-audio] loopback RESULT \(r.ok ? "PASS" : "FAIL")")
        }
    }
    #else
    static func run(_ when: String) {}
    #endif
}
