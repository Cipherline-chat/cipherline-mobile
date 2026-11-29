import XCTest
import UIKit

/// The "pick a picture, then position it" cover (CropItem, PickerSupport.swift). Owner 2026-11-28: with the keyboard open,
/// choosing a profile picture or banner in the setup wizard looped. Cause: the cover's item binding is rebuilt on every
/// body pass and CropItem used to mint a fresh UUID each time, so SwiftUI saw a different item on each pass.
final class CropItemTests: XCTestCase {
    private func image() -> UIImage {
        UIGraphicsImageRenderer(size: CGSize(width: 4, height: 4)).image { ctx in UIColor.red.setFill(); ctx.fill(CGRect(x: 0, y: 0, width: 4, height: 4)) }
    }

    func testSamePictureKeepsItsIdentityAcrossReads() {
        let img = image()
        // What `Binding(get: { cropping.map { CropItem(image: $0) } })` does on every body pass.
        let reads = (0..<50).map { _ in CropItem(image: img).id }
        XCTAssertEqual(Set(reads).count, 1, "the cover's item changed between reads of the same picture")
    }
    func testDifferentPicturesAreDifferentItems() {
        let a = image(), b = image()   // both alive: a freed image's address can be reused
        XCTAssertNotEqual(CropItem(image: a).id, CropItem(image: b).id)
    }
    func testAnimatedSourceBytesDoNotChangeIdentity() {
        let img = image()
        XCTAssertEqual(CropItem(image: img).id, CropItem(image: img, data: Data([1, 2, 3])).id)
    }
}
