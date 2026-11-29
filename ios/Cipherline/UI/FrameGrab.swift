import AVFoundation
import CoreGraphics
import UniformTypeIdentifiers

// A real frame of a video as a link preview's picture (desktop `src/utils/linkEmbeds/frameGrab.ts`; docs/handoff/embeds-send.md round 3).
//
// The platform decoder (AVAssetImageGenerator) is fed ONLY by bytes the core's guarded fetch returned: the asset's resource loader below answers every
// read through `linkGrabRead` (the same SSRF-checked, address-pinned, cookie-less, Range-based client the phone's own video player uses, under a
// 24 MiB byte budget and a request cap). The decoder is never handed a network URL (its asset URL is a private `clgrab://` scheme only this loader
// answers), so it cannot connect anywhere, follow a redirect, send a cookie or read a local file. Memory is bounded twice: frames are generated
// already scaled to at most `maxFrameEdge` on a side (the core refuses anything bigger), and the loader keeps at most 8 blocks of 512 KiB.
//
// The core owns every decision (which video, which moments, which frame is best, whether it is flat, the re-encode); this file only decodes.
// A container AVFoundation cannot open (WebM) fails closed: the card keeps its designed picture.
@MainActor
enum FrameGrab {
    /// Decode the frames of one grab ticket and hand them to the core. Never throws; false = the caller aborts the ticket.
    static func take(engine: ClEngine, ticket t: GrabTicketFfi) async -> Bool {
        let limits = engine.linkGrabLimits()
        let loader = GrabLoader(engine: engine, token: t.token, size: Int64(t.size), mime: t.mime)
        guard loader.supported else { return false }
        let asset = AVURLAsset(url: URL(string: "clgrab://\(t.token)/video.mp4")!)
        asset.resourceLoader.setDelegate(loader, queue: GrabLoader.queue)
        return await withTaskGroup(of: Bool.self) { group in
            group.addTask { await decode(engine: engine, token: t.token, asset: asset, maxEdge: CGFloat(limits.maxFrameEdge)) }
            group.addTask { try? await Task.sleep(nanoseconds: (UInt64(limits.timeoutMs) + 2000) * 1_000_000); return false }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
    }

    private static func decode(engine: ClEngine, token: String, asset: AVURLAsset, maxEdge: CGFloat) async -> Bool {
        do {
            guard let track = try await asset.loadTracks(withMediaType: .video).first else { return false }
            let (natural, transform) = try await track.load(.naturalSize, .preferredTransform)
            let size = natural.applying(transform)
            let vw = Int(abs(size.width.rounded())), vh = Int(abs(size.height.rounded()))
            guard vw > 0, vh > 0 else { return false }
            let duration = try await asset.load(.duration)
            let durationS = duration.isNumeric ? max(0, duration.seconds) : 0
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true
            gen.maximumSize = CGSize(width: maxEdge, height: maxEdge)
            gen.requestedTimeToleranceBefore = .zero
            gen.requestedTimeToleranceAfter = .zero
            for at in engine.linkGrabSampleTimes(durationS: durationS) {
                if engine.linkGrabCancelled(token: token) || Task.isCancelled { return false }
                guard let cg = try? await gen.image(at: CMTime(seconds: at, preferredTimescale: 600)).image, let px = rgba(cg, maxEdge: Int(maxEdge)) else { continue }
                if !engine.linkGrabOffer(token: token, atS: at, width: UInt32(px.w), height: UInt32(px.h), rgba: px.data) { break }
            }
            return await engine.linkGrabFinish(token: token, videoWidth: UInt32(vw), videoHeight: UInt32(vh), durationS: durationS) == "ok"
        } catch {
            return false
        }
    }

    /// A frame as straight RGBA bytes, never larger than `maxEdge` (the generator already scaled it; this is the bound the core enforces anyway).
    private static func rgba(_ cg: CGImage, maxEdge: Int) -> (data: Data, w: Int, h: Int)? {
        let k = min(1.0, Double(maxEdge) / Double(max(cg.width, cg.height)))
        let w = max(1, Int(Double(cg.width) * k)), h = max(1, Int(Double(cg.height) * k))
        var data = Data(count: w * h * 4)
        let ok = data.withUnsafeMutableBytes { raw -> Bool in
            guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.interpolationQuality = .medium
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        return ok ? (data, w, h) : nil
    }
}

/// The resource loader behind a grab's asset: bytes only from the core, block-aligned and cached so a decoder's small reads cost few requests.
private final class GrabLoader: NSObject, AVAssetResourceLoaderDelegate, @unchecked Sendable {
    static let queue = DispatchQueue(label: "chat.cipherline.frame-grab")
    static let block: Int64 = 512 * 1024
    static let keep = 8
    let engine: ClEngine
    let token: String
    let size: Int64
    let contentType: String?
    private let lock = NSLock()
    private var blocks: [Int64: Data] = [:]
    private var order: [Int64] = []

    var supported: Bool { contentType != nil }

    init(engine: ClEngine, token: String, size: Int64, mime: String) {
        self.engine = engine; self.token = token; self.size = size
        switch mime { case "video/mp4": contentType = UTType.mpeg4Movie.identifier; case "video/quicktime": contentType = UTType.quickTimeMovie.identifier; default: contentType = nil }
    }

    func resourceLoader(_ resourceLoader: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource req: AVAssetResourceLoadingRequest) -> Bool {
        // Only our private scheme; anything else (a redirect AVFoundation would follow itself) is refused.
        guard let url = req.request.url, url.scheme == "clgrab", url.host == token else { return false }
        Task { await self.serve(req) }
        return true
    }

    private func block(_ idx: Int64) async throws -> Data {
        if let hit = lock.withLock({ blocks[idx] }) { return hit }
        let off = idx * Self.block
        let want = UInt32(min(Self.block, size - off))
        let got = Data(try await engine.linkGrabRead(token: token, offset: UInt64(off), len: want))
        lock.withLock {
            blocks[idx] = got; order.removeAll { $0 == idx }; order.append(idx)
            while order.count > Self.keep { blocks[order.removeFirst()] = nil }
        }
        return got
    }

    private func serve(_ req: AVAssetResourceLoadingRequest) async {
        if let info = req.contentInformationRequest {
            info.contentType = contentType
            info.contentLength = size
            info.isByteRangeAccessSupported = true
        }
        guard let dr = req.dataRequest else { if !req.isCancelled { req.finishLoading() }; return }
        do {
            var pos = max(0, dr.requestedOffset)
            let end = dr.requestsAllDataToEndOfResource ? size : min(size, dr.requestedOffset + Int64(dr.requestedLength))
            while pos < end, !req.isCancelled {
                let idx = pos / Self.block
                let b = try await block(idx)
                let inBlock = Int(pos - idx * Self.block)
                if inBlock >= b.count { break }
                let n = min(Int(end - pos), b.count - inBlock)
                dr.respond(with: b.subdata(in: inBlock..<(inBlock + n)))
                pos += Int64(n)
            }
            if !req.isCancelled { req.finishLoading() }
        } catch {
            if !req.isCancelled { req.finishLoading(with: error) }
        }
    }
}
