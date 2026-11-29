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

import AVFoundation
import CoreImage

/// Receives broadcast samples from another process.
final class BroadcastReceiver: Sendable {
    /// Sample received from the other process with associated metadata.
    enum IncomingSample {
        case image(CVImageBuffer, VideoRotation)
        /// CIPHERLINE PATCH: the sample as it arrived (format description + bytes). The stock decode into an `AVAudioPCMBuffer` fails for
        /// the big-endian packed 16-bit PCM ReplayKit delivers for `.audioApp`, and nothing here may reach the microphone mixer.
        case audioRaw(ShareAudioPacket)
    }

    enum Error: Swift.Error {
        case missingSampleData
    }

    private let channel: IPCChannel

    /// Creates a receiver with an open connection to another process.
    init(socketPath: SocketPath) async throws {
        channel = try await IPCChannel(acceptingOn: socketPath)
    }

    /// Whether or not the connection to the uploader has been closed.
    var isClosed: Bool {
        channel.isClosed
    }

    /// Close the connection to the uploader.
    func close() {
        channel.close()
    }

    struct AsyncSampleSequence: AsyncSequence, AsyncIteratorProtocol, Loggable {
        fileprivate let upstream: IPCChannel.AsyncMessageSequence<BroadcastIPCHeader>

        private let imageCodec = BroadcastImageCodec()

        func next() async throws -> IncomingSample? {
            while let (header, payload) = try await upstream.next(), let payload {
                switch header {
                case let .image(metadata, rotation):
                    let imageBuffer = try imageCodec.decode(payload, with: metadata)
                    return IncomingSample.image(imageBuffer, rotation)

                case let .audio(metadata):
                    // CIPHERLINE PATCH
                    return IncomingSample.audioRaw(ShareAudioPacket(format: metadata.description, frames: Int(metadata.sampleCount), data: payload))

                default:
                    log("Unhandled incoming message: \(header)", .debug)
                    continue
                }
            }
            return nil
        }

        func makeAsyncIterator() -> Self { self }
    }

    var incomingSamples: AsyncSampleSequence {
        AsyncSampleSequence(upstream: channel.incomingMessages(BroadcastIPCHeader.self))
    }

    /// Tells the uploader to begin sending audio samples.
    func enableAudio() async throws {
        try await channel.send(header: BroadcastIPCHeader.wantsAudio(true))
    }

    /// Tells the uploader to stop sending audio samples.
    func disableAudio() async throws {
        try await channel.send(header: BroadcastIPCHeader.wantsAudio(false))
    }
}

#endif
