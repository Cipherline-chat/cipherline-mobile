# Cipherline's patched copy of LiveKit Swift

- Upstream: <https://github.com/livekit/client-sdk-swift>, tag **2.18.0**, commit `93a7251057bdb6a80a7b1f6d11464d578ebdc09b`.
- Licence: **Apache-2.0** (`LICENSE`, `NOTICE` and the per-file headers are unchanged; `Sources/LiveKit/Broadcast/NOTICE` too). New files
  we added carry their own Apache-2.0 header and say so. Listed in the app's licences screen (`ios/Cipherline/licenses.txt`) as
  "LiveKit Swift SDK (patched fork)".
- WebRTC is NOT patched: `LiveKitWebRTC` 150.7871.03 (webrtc-xcframework, BSD-3-Clause) is the stock binary, pinned in `Package.swift`.
- Why: the stock SDK cannot publish a second, independent audio stream (its peer-connection factory, audio device module and
  `AudioManager` are process-wide, `LocalAudioTrack.init` is internal). We need iPhone screen-share audio as its own end-to-end
  encrypted, Watch-gated stream. Design: `docs/specs/ios-share-audio-fork.md`.

## What differs from upstream (every edit is tagged `CIPHERLINE PATCH`; full diff: `../patches/livekit-2.18.0-cipherline.patch`)
| File | Change |
|---|---|
| `Package.swift` | test targets, swift-protobuf (test-only) and swift-docc-plugin dropped; original in `Package.upstream.swift.txt` |
| `Audio/ExternalAudioSource.swift` (NEW) | `ExternalAudioSource` (a recording-only `LKRTCAudioDevice`: 48 kHz mono, 10 ms pacing thread pulls PCM from the app; playout no-op; owns the Room's own `LKRTCPeerConnectionFactory`), `ShareAudioTap` + `ShareAudioPacket` (extension to app hand-off) |
| `Core/RTC.swift` | `createPeerConnection(..., factory:)` |
| `Core/Transport.swift`, `Core/RoomDependencies.swift` | `Transport.init(factory:)`; the 3 call sites pass `room.externalRTCFactory` |
| `Core/Room.swift` | `externalRTCFactory` (nil unless `RoomOptions.externalAudioSource` is set) |
| `Types/Options/RoomOptions.swift` | `externalAudioSource` (init param, equality, hash) |
| `E2EE/E2EEManager.swift` | frame cryptors use the Room's factory |
| `Track/Local/LocalAudioTrack.swift` | `createExternalSourceTrack(source:name:trackSource:)`; an external-source track never starts or reads the process-wide audio device |
| `Participant/LocalParticipant.swift` | no global-device frame wait for external-source tracks |
| `Broadcast/IPC/BroadcastReceiver.swift` | `.audioRaw(ShareAudioPacket)` (raw format + bytes) instead of an `AVAudioPCMBuffer` decode |
| `Broadcast/BroadcastScreenCapturer.swift` | broadcast audio goes to `ShareAudioTap` ONLY; the call to `AudioManager.mixer.capture(appAudio:)` (mix into the microphone) is gone; the extension is asked for audio only while a tap is attached |
| `Audio/AudioSessionEngineObserver.swift` | `isMixWithOthersEnabled` (default false): adds `.mixWithOthers` to the `.playAndRecord` options the automatic configuration picks, applied at once when the session is live (ios-share-audio-2) |
| `Broadcast/IPC/BroadcastUploader.swift` | `.audioApp` buffers: one ordered writer task (was a Task per buffer, unordered), at most `BroadcastAudioAdmit.maxInFlight` waiting (newest dropped beyond that), every outcome counted in `BroadcastAudioCounters` (ios-share-audio-2) |
| `Broadcast/IPC/BroadcastAudioAdmit.swift` (NEW) | the pure admit decision + the numbers-only counters (compiled by the logic tests) |
| `Broadcast/IPC/BroadcastAudioCodec.swift` | the buffer's bytes are copied with `CMBlockBufferCopyDataBytes` (was `GetDataPointer` + `totalLength`, which only vouches for the first contiguous run) |
| `Broadcast/LKSampleHandler.swift` | `audioCounters` (public, read by the extension's stats) |

With no `externalAudioSource` and no tap attached every code path is the stock one.

## Upgrading upstream (mechanical)
1. After ANY edit under `LiveKit/Sources`, refresh the patch file: `ios/Vendor/regen-livekit-patch.sh 2.18.0`.
2. Fetch the new tag; `diff -ruN` the old pristine tree against the new one to see what upstream changed in the files above.
3. Replace `ios/Vendor/LiveKit/Sources` with the new tree, re-apply `patches/livekit-<old>-cipherline.patch`
   (`patch -p1 -d ios/Vendor/LiveKit < ...` after stripping the `a/`/`b/` prefix; hunks that fail are the ones listed in the table,
   each a few lines), re-create `Package.swift` from the new upstream one by dropping the same test/docs entries, bump the version here
   and in `project.yml`'s comment, and re-run `ios/Vendor/regen-livekit-patch.sh <new-version>`.
4. Build, run CipherlineLogicTests, and the normal-call smoke test (join, audio, mute, leave, second call).
