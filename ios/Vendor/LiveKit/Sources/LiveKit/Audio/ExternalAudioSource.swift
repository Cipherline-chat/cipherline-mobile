/*
 * Cipherline addition to the vendored LiveKit Swift SDK (see ios/Vendor/LiveKit/CIPHERLINE-PATCHES.md). Apache-2.0, like the rest of
 * the package (the original files keep their LiveKit copyright headers; this file is new).
 *
 * Share audio as its own stream: a peer-connection factory per Room whose AUDIO DEVICE is not the microphone but a pull
 * source the app feeds with PCM (the broadcast extension's app audio). The process-wide factory / audio device module /
 * `AudioManager` are never touched by a Room that uses it.
 */

#if os(iOS)

import AudioToolbox
import AVFoundation
import Foundation

internal import LiveKitWebRTC

// Plain lock helper: no `Sendable` requirement on what the body returns (WebRTC objects are not Sendable).
private extension NSLock {
    func sync<T>(_ body: () -> T) -> T { lock(); defer { unlock() }; return body() }
}

/// Carries a WebRTC delegate (not `Sendable`) onto the pacing thread; it is only ever called from that one thread.
private struct DelegateBox: @unchecked Sendable { let value: LKRTCAudioDeviceDelegate }

// MARK: - Extension -> app hand-off

/// One ReplayKit `.audioApp` sample exactly as the broadcast extension sent it: the stream description plus the raw bytes.
public struct ShareAudioPacket: @unchecked Sendable {
    public let format: AudioStreamBasicDescription
    /// Frames (samples per channel).
    public let frames: Int
    public let data: Data

    public init(format: AudioStreamBasicDescription, frames: Int, data: Data) {
        self.format = format
        self.frames = frames
        self.data = data
    }
}

/// Where the broadcast's app audio goes. NOT the microphone: with no handler attached the audio is neither requested from the
/// extension nor kept; with one attached the extension is told `wantsAudio(true)` and every packet is handed over.
public final class ShareAudioTap: @unchecked Sendable {
    public static let shared = ShareAudioTap()

    private let lock = NSLock()
    private var handler: (@Sendable (ShareAudioPacket) -> Void)?
    private var observers: [UUID: @Sendable (Bool) -> Void] = [:]

    public var isAttached: Bool { lock.sync { handler != nil } }

    /// Starts receiving (and makes the extension send) app audio. Replaces any earlier handler.
    public func attach(_ handler: @escaping @Sendable (ShareAudioPacket) -> Void) {
        let (changed, obs): (Bool, [@Sendable (Bool) -> Void]) = lock.sync {
            let was = self.handler != nil
            self.handler = handler
            return (!was, Array(observers.values))
        }
        if changed { obs.forEach { $0(true) } }
    }

    /// Stops receiving; the extension is told to stop sending.
    public func detach() {
        let (changed, obs): (Bool, [@Sendable (Bool) -> Void]) = lock.sync {
            let was = handler != nil
            handler = nil
            return (was, Array(observers.values))
        }
        if changed { obs.forEach { $0(false) } }
    }

    func deliver(_ packet: ShareAudioPacket) {
        let h = lock.sync { handler }
        h?(packet)
    }

    func observeWanted(_ block: @escaping @Sendable (Bool) -> Void) -> UUID {
        let id = UUID()
        lock.sync { observers[id] = block }
        return id
    }

    func removeObserver(_ id: UUID) {
        lock.sync { observers[id] = nil }
    }
}

// MARK: - The audio device

/// A recording-only audio source for ONE Room's own factory. `pull` is called every 10 ms on a dedicated thread and must fill
/// `frames` (480) 48 kHz mono Int16 samples (zeros when it has nothing). Playout is a no-op: nothing is ever rendered.
public final class ExternalAudioSource: NSObject, @unchecked Sendable {
    public static let sampleRate = 48_000
    public static let framesPerBuffer = 480
    public typealias Pull = @Sendable (_ destination: UnsafeMutablePointer<Int16>, _ frames: Int) -> Void

    private let device: ExternalAudioDevice
    private let factoryLock = NSLock()
    private var factory: LKRTCPeerConnectionFactory?

    public init(pull: @escaping Pull) {
        device = ExternalAudioDevice(pull: pull)
        super.init()
    }

    /// Whether WebRTC has started the recording side (a sender with audio is live on this source's factory).
    public var isRecording: Bool { device.isRecording }

    /// 10 ms buffers handed to WebRTC so far (diagnostics).
    public var deliveredBuffers: Int { device.deliveredBuffers }

    /// Hand the Room's own factory to the release queue (its destructor blocks on WebRTC threads). Call after the Room is disconnected;
    /// a later use of this source would build a fresh factory.
    public func release() {
        let f = factoryLock.sync { () -> LKRTCPeerConnectionFactory? in let f = factory; factory = nil; return f }
        _ = device.stopRecording()
        if let f { RTC.park(f) }
    }

    /// The Room's own factory, created on first use. Not the process-wide one.
    func rtcFactory() -> LKRTCPeerConnectionFactory {
        factoryLock.sync {
            if let factory { return factory }
            // The stock factory initialises SSL and the field trials once per process; reuse that (the call is up, so it exists).
            _ = RTC.peerConnectionFactory
            let f = LKRTCPeerConnectionFactory(encoderFactory: RTC.encoderFactory,
                                               decoderFactory: RTC.decoderFactory,
                                               audioDevice: device)
            factory = f
            return f
        }
    }
}

final class ExternalAudioDevice: NSObject, LKRTCAudioDevice, @unchecked Sendable {
    private let pull: ExternalAudioSource.Pull
    private let lock = NSLock()
    private var delegate: LKRTCAudioDeviceDelegate?
    private var initialized = false
    private var playoutInitialized = false
    private var playing = false
    private var recordingInitialized = false
    private var recording = false
    private var generation = 0
    private var delivered = 0

    init(pull: @escaping ExternalAudioSource.Pull) {
        self.pull = pull
        super.init()
    }

    var deliveredBuffers: Int { lock.sync { delivered } }

    // MARK: Format (mono, 48 kHz, 10 ms, both directions)

    var deviceInputSampleRate: Double { Double(ExternalAudioSource.sampleRate) }
    var inputIOBufferDuration: TimeInterval { 0.01 }
    var inputNumberOfChannels: Int { 1 }
    var inputLatency: TimeInterval { 0 }
    var deviceOutputSampleRate: Double { Double(ExternalAudioSource.sampleRate) }
    var outputIOBufferDuration: TimeInterval { 0.01 }
    var outputNumberOfChannels: Int { 1 }
    var outputLatency: TimeInterval { 0 }

    // MARK: Lifecycle

    var isInitialized: Bool { lock.sync { initialized } }

    func initialize(with delegate: LKRTCAudioDeviceDelegate) -> Bool {
        lock.sync { self.delegate = delegate; initialized = true }
        return true
    }

    func terminateDevice() -> Bool {
        _ = stopRecording()
        lock.sync { delegate = nil; initialized = false; playoutInitialized = false; playing = false; recordingInitialized = false }
        return true
    }

    // MARK: Playout (no-op)

    var isPlayoutInitialized: Bool { lock.sync { playoutInitialized } }
    func initializePlayout() -> Bool { lock.sync { playoutInitialized = true }; return true }
    var isPlaying: Bool { lock.sync { playing } }
    func startPlayout() -> Bool { lock.sync { playing = true }; return true }
    func stopPlayout() -> Bool { lock.sync { playing = false }; return true }

    // MARK: Recording (paced from `pull`)

    var isRecordingInitialized: Bool { lock.sync { recordingInitialized } }
    func initializeRecording() -> Bool { lock.sync { recordingInitialized = true }; return true }
    var isRecording: Bool { lock.sync { recording } }

    func startRecording() -> Bool {
        let started: (Int, LKRTCAudioDeviceDelegate)? = lock.sync {
            guard !recording, let delegate else { return nil }
            recording = true
            generation += 1
            return (generation, delegate)
        }
        guard let (gen, delegate) = started else { return lock.sync { recording } }
        let box = DelegateBox(value: delegate)
        let thread = Thread { [weak self] in self?.run(generation: gen, delegate: box.value) }
        thread.name = "chat.cipherline.share-audio.pacer"
        thread.qualityOfService = .userInteractive
        thread.start()
        return true
    }

    func stopRecording() -> Bool {
        lock.sync { recording = false; generation += 1 }
        return true
    }

    private func isCurrent(_ gen: Int) -> Bool { lock.sync { recording && generation == gen } }

    private func run(generation gen: Int, delegate: LKRTCAudioDeviceDelegate) {
        let frames = ExternalAudioSource.framesPerBuffer
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        func absolute(_ ns: UInt64) -> UInt64 { ns * UInt64(timebase.denom) / UInt64(timebase.numer) }
        let period = absolute(10_000_000)
        let late = absolute(60_000_000)
        let buffer = UnsafeMutablePointer<Int16>.allocate(capacity: frames)
        defer { buffer.deallocate() }
        let deliver = delegate.deliverRecordedData
        var sampleTime = 0.0
        var next = mach_absolute_time()
        while isCurrent(gen) {
            next += period
            let now = mach_absolute_time()
            if now > next + late { next = now } // woke far too late (suspended / starved): resync instead of bursting
            else if next > now { mach_wait_until(next) }
            guard isCurrent(gen) else { break }
            pull(buffer, frames)
            var list = AudioBufferList(mNumberBuffers: 1,
                                       mBuffers: AudioBuffer(mNumberChannels: 1, mDataByteSize: UInt32(frames * 2), mData: buffer))
            var flags = AudioUnitRenderActionFlags()
            var stamp = AudioTimeStamp()
            stamp.mSampleTime = sampleTime
            stamp.mHostTime = mach_absolute_time()
            stamp.mFlags = [.sampleTimeValid, .hostTimeValid]
            _ = withUnsafePointer(to: &list) { deliver(&flags, &stamp, 1, UInt32(frames), $0, nil, nil) }
            sampleTime += Double(frames)
            lock.sync { delivered += 1 }
        }
    }
}

#endif
