import XCTest
import ImageIO
import UniformTypeIdentifiers

/// photo-orient: a HEIC with GPS (and an EXIF orientation) loses its location and keeps its pixels and orientation. The JPEG / PNG / WebP / video
/// cleaning is the Rust core's (`photo_prep`, tested there); this is the iOS-only half (ImageIO).
final class HeicStripTests: XCTestCase {
    private func makeImage(w: Int, h: Int) -> CGImage {
        let cs = CGColorSpaceCreateDeviceRGB()
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        ctx.setFillColor(CGColor(red: 0.1, green: 0.3, blue: 0.8, alpha: 1)); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        ctx.setFillColor(CGColor(red: 1, green: 0.8, blue: 0, alpha: 1)); ctx.fill(CGRect(x: 0, y: h / 2, width: w / 3, height: h / 2))
        return ctx.makeImage()!
    }

    private func write(type: UTType, orientation: Int, to url: URL) throws {
        guard let d = CGImageDestinationCreateWithURL(url as CFURL, type.identifier as CFString, 1, nil) else { throw XCTSkip("no \(type.identifier) encoder on this runtime") }
        let props: [CFString: Any] = [
            kCGImagePropertyOrientation: orientation,
            kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 47.5, kCGImagePropertyGPSLatitudeRef: "N", kCGImagePropertyGPSLongitude: 95.1, kCGImagePropertyGPSLongitudeRef: "W"],
            kCGImagePropertyTIFFDictionary: [kCGImagePropertyTIFFMake: "SECRETMAKE"],
        ]
        CGImageDestinationAddImage(d, makeImage(w: 120, h: 80), props as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(d))
    }

    private func props(_ url: URL) -> [String: Any] {
        guard let s = CGImageSourceCreateWithURL(url as CFURL, nil), let p = CGImageSourceCopyPropertiesAtIndex(s, 0, nil) as? [String: Any] else { return [:] }
        return p
    }

    func testHeicLosesItsGpsAndKeepsOrientationAndPixels() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("po-\(UUID().uuidString).heic")
        defer { try? FileManager.default.removeItem(at: url) }
        try write(type: .heic, orientation: 6, to: url)
        let before = props(url)
        XCTAssertNotNil(before[kCGImagePropertyGPSDictionary as String], "the fixture must carry GPS or this test proves nothing")
        XCTAssertTrue(HeicStrip.strip(url))
        let after = props(url)
        XCTAssertNil(after[kCGImagePropertyGPSDictionary as String])
        XCTAssertNil((after[kCGImagePropertyTIFFDictionary as String] as? [String: Any])?[kCGImagePropertyTIFFMake as String], "camera make must go too")
        XCTAssertEqual(after[kCGImagePropertyOrientation as String] as? Int, before[kCGImagePropertyOrientation as String] as? Int)
        XCTAssertEqual(after[kCGImagePropertyPixelWidth as String] as? Int, 120)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.appendingPathExtension("prep").path))
    }

    func testAFileThatIsNotAnImageIsLeftAlone() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("po-\(UUID().uuidString).heic")
        defer { try? FileManager.default.removeItem(at: url) }
        try Data("not an image".utf8).write(to: url)
        XCTAssertFalse(HeicStrip.strip(url))
        XCTAssertEqual(try Data(contentsOf: url), Data("not an image".utf8))
    }

    func testMimeMatch() {
        XCTAssertTrue(HeicStrip.isHeic("image/heic")); XCTAssertTrue(HeicStrip.isHeic("IMAGE/HEIF"))
        XCTAssertFalse(HeicStrip.isHeic("image/jpeg"))
    }
}
