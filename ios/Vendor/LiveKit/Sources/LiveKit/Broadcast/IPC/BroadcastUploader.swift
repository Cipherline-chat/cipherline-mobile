/*
 * Copyright 2026 LiveKit
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#if os(iOS)

import CoreMedia
import ReplayKit

/// Uploads broadcast samples to another process.
final class BroadcastUploader: Sendable, Loggable {
    private let channel: IPCChannel

    private let imageCodec = BroadcastImageCodec()
    private let audioCodec = BroadcastAudioCodec()

    private struct State {
        var isUploadingImage = false
        var shouldUploadAudio = false
        var messageLoopTask: AnyTaskCancellable?
        // CIPHERLINE PATCH: audio is written by ONE task in arrival order (a Task per buffer could reorder), at most
        // `BroadcastAudioAdmit.maxInFlight` buffers waiting, and every outcome is counted.
        var audioInFlight = 0
        var audioCounters = BroadcastAudioCounters()
        var audioSender: AsyncStream<(BroadcastAudioCodec.Metadata, Data)>.Continuation?
    }

    /// CIPHERLINE PATCH: the audio counters so far (numbers only).
    var audioCounters: BroadcastAudioCounters { state.mutate { $0.audioCounters } }

    private let state = StateSync(State())

    enum Error: Swift.Error {
        case unsupportedSample
        case connectionClosed
    }

    /// Creates an uploader with an open connection to another process.
    init(socketPath: SocketPath) async throws {
        let channel = try await IPCChannel(connectingTo: socketPath)
        self.channel = channel

        let messageLoopTask = channel.incomingMessages(BroadcastIPCHeader.self).subscribe(self) { observer, message in
            observer.processMessageHeader(message.0)
        } onFailure: { observer, error in
            observer.log("IPCChannel returned error: \(error)")
        }
        state.mutate { $0.messageLoopTask = messageLoopTask }
        startAudioSender()
    }

    /// CIPHERLINE PATCH: the single, ordered audio writer.
    private func startAudioSender() {
        let (stream, continuation) = AsyncStream<(BroadcastAudioCodec.Metadata, Data)>.makeStream(bufferingPolicy: .unbounded)
        state.mutate { $0.audioSender = continuation }
        let channel = self.channel
        Task.detached { [weak self] in
            for await (metadata, data) in stream {
                var ok = true
                do { try await channel.send(header: BroadcastIPCHeader.audio(metadata), payload: data) } catch { ok = false }
                self?.state.mutate {
                    $0.audioInFlight = max(0, $0.audioInFlight - 1)
                    if ok { $0.audioCounters.forwarded += 1 } else { $0.audioCounters.failed += 1 }
                }
            }
        }
    }

    deinit {
        close()
    }

    /// Whether or not the connection to the receiver has been closed.
    var isClosed: Bool {
        channel.isClosed
    }

    /// Close the connection to the receiver.
    func close() {
        state.mutate { $0.audioSender?.finish(); $0.audioSender = nil }
        channel.close()
    }

    /// Upload a sample from ReplayKit.
    func upload(_ sampleBuffer: CMSampleBuffer, with type: RPSampleBufferType) throws {
        guard !isClosed else {
            throw Error.connectionClosed
        }
        switch type {
        case .video:
            let canUpload = state.mutate {
                guard !$0.isUploadingImage else { return false }
                $0.isUploadingImage = true
                return true
            }
            guard canUpload else { return }

            let rotation = VideoRotation(sampleBuffer.replayKitOrientation ?? .up)
            do {
                let (metadata, imageData) = try imageCodec.encode(sampleBuffer)
                Task.discarding {
                    let header = BroadcastIPCHeader.image(metadata, rotation)
                    try await channel.send(header: header, payload: imageData)
                    state.mutate { $0.isUploadingImage = false }
                }
            } catch {
                state.mutate { $0.isUploadingImage = false }
                throw error
            }
        case .audioApp:
            // CIPHERLINE PATCH: counted, ordered, bounded (see `BroadcastAudioAdmit`).
            let verdict: BroadcastAudioAdmit.Verdict = state.mutate {
                $0.audioCounters.received += 1
                let v = BroadcastAudioAdmit.decide(wanted: $0.shouldUploadAudio, inFlight: $0.audioInFlight)
                switch v {
                case .skipNotWanted: $0.audioCounters.skippedNotWanted += 1
                case .dropBackpressure: $0.audioCounters.droppedBackpressure += 1
                case .send: break
                }
                return v
            }
            guard verdict == .send else { return }
            let encoded: (BroadcastAudioCodec.Metadata, Data)
            do { encoded = try audioCodec.encode(sampleBuffer) } catch {
                state.mutate { $0.audioCounters.failed += 1 }
                return // one unreadable buffer is a gap in the sound, never an error that ends the broadcast
            }
            state.mutate {
                if $0.audioCounters.firstRate == 0 {
                    let d = encoded.0.description
                    $0.audioCounters.firstRate = Int(d.mSampleRate); $0.audioCounters.firstChannels = Int(d.mChannelsPerFrame)
                    $0.audioCounters.firstBits = Int(d.mBitsPerChannel); $0.audioCounters.firstFlags = Int(d.mFormatFlags)
                }
                $0.audioInFlight += 1
                $0.audioSender?.yield(encoded)
            }
        default:
            throw Error.unsupportedSample
        }
    }

    private func processMessageHeader(_ header: BroadcastIPCHeader) {
        switch header {
        case let .wantsAudio(wantsAudio):
            state.mutate {
                if $0.shouldUploadAudio != wantsAudio { $0.audioCounters.wantChanges += 1 }
                $0.shouldUploadAudio = wantsAudio
                $0.audioCounters.wanted = wantsAudio
            }
        default:
            log("Unhandled incoming message: \(header)", .debug)
        }
    }
}

private extension CMSampleBuffer {
    /// Gets the video orientation attached by ReplayKit.
    var replayKitOrientation: CGImagePropertyOrientation? {
        guard let rawOrientation = CMGetAttachment(
            self,
            key: RPVideoSampleOrientationKey as CFString,
            attachmentModeOut: nil,
        )?.uint32Value else { return nil }
        return CGImagePropertyOrientation(rawValue: rawOrientation)
    }
}

private extension VideoRotation {
    init(_ orientation: CGImagePropertyOrientation) {
        switch orientation {
        case .left: self = ._90
        case .down: self = ._180
        case .right: self = ._270
        default: self = ._0
        }
    }
}

#endif
