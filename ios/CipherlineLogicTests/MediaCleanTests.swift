import XCTest
import ImageIO
import UniformTypeIdentifiers

/// A9 (PRIV-07 / IOS-04): the iOS half of the fail-closed location strip. The core call is injected, so these run without the Rust core.
final class MediaCleanTests: XCTestCase {
    private struct Boom: Error {}

    private func tmp(_ ext: String = "") -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("mc-\(UUID().uuidString)" + (ext.isEmpty ? "" : ".\(ext)"))
    }

    private func image(_ type: UTType, to url: URL, orientation: Int = 1) throws {
        let cs = CGColorSpaceCreateDeviceRGB()
        let ctx = CGContext(data: nil, width: 120, height: 80, bitsPerComponent: 8, bytesPerRow: 0, space: cs, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        ctx.setFillColor(CGColor(red: 0.1, green: 0.3, blue: 0.8, alpha: 1)); ctx.fill(CGRect(x: 0, y: 0, width: 120, height: 80))
        guard let d = CGImageDestinationCreateWithURL(url as CFURL, type.identifier as CFString, 1, nil) else { throw XCTSkip("no \(type.identifier) encoder here") }
        let props: [CFString: Any] = [
            kCGImagePropertyOrientation: orientation,
            kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 47.5, kCGImagePropertyGPSLatitudeRef: "N", kCGImagePropertyGPSLongitude: 95.1, kCGImagePropertyGPSLongitudeRef: "W"],
        ]
        CGImageDestinationAddImage(d, ctx.makeImage()!, props as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(d))
    }

    func testAFormatTheCoreCannotCleanBecomesAMetadataFreeJpeg() throws {
        let url = tmp()   // NO extension: only the content says it is a TIFF
        defer { try? FileManager.default.removeItem(at: url); try? FileManager.default.removeItem(at: url.appendingPathExtension("jpg")) }
        try image(.tiff, to: url, orientation: 6)
        XCTAssertTrue(MediaClean.hasGPS(url), "the fixture must carry GPS or this proves nothing")
        var calls: [String] = []
        let c = try MediaClean.clean(url: url, name: "IMG_9", mime: "application/octet-stream") { p, m in
            calls.append(m)
            return p.hasSuffix(".jpg") ? "stripped" : "needs_transcode"
        }
        XCTAssertEqual(calls, ["application/octet-stream", "image/jpeg"], "the core sees the original, then checks the re-render")
        XCTAssertEqual(c.name, "IMG_9.jpg"); XCTAssertEqual(c.mime, "image/jpeg")
        XCTAssertFalse(MediaClean.hasGPS(c.url))
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path), "the plaintext original is gone")
        // The orientation (6 = rotate 90) is baked into the pixels: 120x80 comes out 80x120.
        let s = CGImageSourceCreateWithURL(c.url as CFURL, nil)!
        let p = CGImageSourceCopyPropertiesAtIndex(s, 0, nil) as! [String: Any]
        XCTAssertEqual(p[kCGImagePropertyPixelWidth as String] as? Int, 80)
        XCTAssertEqual(p[kCGImagePropertyPixelHeight as String] as? Int, 120)
        XCTAssertNil(p[kCGImagePropertyGPSDictionary as String])
    }

    func testACoreFailureRefusesAndDeletesTheStagedCopy() throws {
        let url = tmp(); try Data("bytes".utf8).write(to: url)
        XCTAssertThrowsError(try MediaClean.clean(url: url, name: "a.jpg", mime: "image/jpeg") { _, _ in throw Boom() }) { e in
            XCTAssertEqual((e as? MediaClean.Refused)?.message, MediaClean.refusal("a.jpg"))
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path), "never left behind, never sent")
    }

    func testAFileImageIOCannotDecodeIsRefused() throws {
        let url = tmp(); try Data("this is not a picture at all".utf8).write(to: url)
        XCTAssertThrowsError(try MediaClean.clean(url: url, name: "x.heic", mime: "image/heic") { _, _ in "needs_transcode" })
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    }

    func testARenderTheCoreStillDoesNotLikeIsRefused() throws {
        let url = tmp(); try image(.tiff, to: url)
        let jpg = url.appendingPathExtension("jpg")
        defer { try? FileManager.default.removeItem(at: jpg) }
        XCTAssertThrowsError(try MediaClean.clean(url: url, name: "x.tif", mime: "image/tiff") { _, _ in "needs_transcode" })
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: jpg.path))
    }

    func testACleanedFileIsReturnedUntouched() throws {
        let url = tmp(); try Data("x".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        for a in ["stripped", "rotated", "orientation_kept", "untouched"] {
            let c = try MediaClean.clean(url: url, name: "n.pdf", mime: "application/pdf") { _, _ in a }
            XCTAssertEqual(c.url, url); XCTAssertEqual(c.name, "n.pdf"); XCTAssertEqual(c.mime, "application/pdf")
        }
    }

    func testJpegName() {
        XCTAssertEqual(MediaClean.jpegName("IMG_0001.HEIC"), "IMG_0001.jpg")
        XCTAssertEqual(MediaClean.jpegName("a.b.tiff"), "a.b.jpg")
        XCTAssertEqual(MediaClean.jpegName("noext"), "noext.jpg")
        XCTAssertEqual(MediaClean.jpegName(""), "photo.jpg")
    }
}
