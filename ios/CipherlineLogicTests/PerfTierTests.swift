import XCTest
import UIKit

/// perf lane E: the old-phone GPU budget rule (DesignSystem/PerfTier.swift) and its cheap shadow bitmap.
final class PerfTierTests: XCTestCase {
    private let gb: UInt64 = 1_073_741_824

    // MARK: chip generation from the model id

    func testChipGenerationFromModelId() {
        XCTAssertEqual(PerfTier.chipGeneration(machine: "iPhone10,3"), 11)   // iPhone X, A11
        XCTAssertEqual(PerfTier.chipGeneration(machine: "iPhone11,8"), 12)   // XR, A12
        XCTAssertEqual(PerfTier.chipGeneration(machine: "iPhone12,8"), 13)   // SE 2nd gen, A13
        XCTAssertEqual(PerfTier.chipGeneration(machine: "iPhone14,6"), 15)   // SE 3rd gen, A15
        XCTAssertEqual(PerfTier.chipGeneration(machine: "iPhone17,1"), 18)   // 16 Pro, A18 Pro
    }

    func testNotAnIPhoneHasNoChipGeneration() {
        XCTAssertNil(PerfTier.chipGeneration(machine: "arm64"))       // simulator without SIMULATOR_MODEL_IDENTIFIER
        XCTAssertNil(PerfTier.chipGeneration(machine: "iPad13,4"))
        XCTAssertNil(PerfTier.chipGeneration(machine: "iPhone"))
        XCTAssertNil(PerfTier.chipGeneration(machine: ""))
    }

    // MARK: old device

    func testOldDeviceByChipEvenWithMemory() {
        XCTAssertTrue(PerfTier.isOldDevice(machine: "iPhone11,2", physicalMemory: 4 * gb))    // XS: A12, 4 GB
        XCTAssertFalse(PerfTier.isOldDevice(machine: "iPhone12,1", physicalMemory: 4 * gb))   // 11: A13, 4 GB
    }

    func testOldDeviceByMemoryEvenWithNewChip() {
        XCTAssertTrue(PerfTier.isOldDevice(machine: "iPhone12,8", physicalMemory: 3 * gb))    // SE 2nd gen: A13 but 3 GB
        XCTAssertTrue(PerfTier.isOldDevice(machine: "arm64", physicalMemory: 2 * gb))
        XCTAssertFalse(PerfTier.isOldDevice(machine: "arm64", physicalMemory: 6 * gb))
        XCTAssertFalse(PerfTier.isOldDevice(machine: "iPad13,4", physicalMemory: 0))        // unknown memory reads as "not low" (DeviceClass)
    }

    // MARK: the decision table

    func testCapablePhoneIsFullExactlyAsBefore() {
        XCTAssertEqual(PerfTier.decide(machine: "iPhone16,1", physicalMemory: 8 * gb, lowPower: false, thermal: .nominal), .full)
        XCTAssertEqual(PerfTier.decide(machine: "iPhone16,1", physicalMemory: 8 * gb, lowPower: false, thermal: .fair), .full)
    }

    func testOldPhoneIsLite() {
        XCTAssertEqual(PerfTier.decide(machine: "iPhone10,6", physicalMemory: 3 * gb, lowPower: false, thermal: .nominal), .lite)
    }

    func testLowPowerModeIsLiteOnAnyPhone() {
        XCTAssertEqual(PerfTier.decide(machine: "iPhone17,1", physicalMemory: 8 * gb, lowPower: true, thermal: .nominal), .lite)
        XCTAssertEqual(PerfTier.decide(machine: "iPhone10,6", physicalMemory: 3 * gb, lowPower: true, thermal: .nominal), .lite)
    }

    func testThermal() {
        let new = (m: "iPhone17,1", r: 8 * gb), old = (m: "iPhone10,6", r: 3 * gb)
        XCTAssertEqual(PerfTier.decide(machine: new.m, physicalMemory: new.r, lowPower: false, thermal: .serious), .lite)
        XCTAssertEqual(PerfTier.decide(machine: old.m, physicalMemory: old.r, lowPower: false, thermal: .serious), .still)
        XCTAssertEqual(PerfTier.decide(machine: new.m, physicalMemory: new.r, lowPower: false, thermal: .critical), .still)
        XCTAssertEqual(PerfTier.decide(machine: new.m, physicalMemory: new.r, lowPower: true, thermal: .critical), .still)
    }

    func testOverrideWins() {
        XCTAssertEqual(PerfTier.decide(machine: "iPhone10,6", physicalMemory: 2 * gb, lowPower: true, thermal: .critical, override: "full"), .full)
        XCTAssertEqual(PerfTier.decide(machine: "iPhone17,1", physicalMemory: 8 * gb, lowPower: false, thermal: .nominal, override: "LITE"), .lite)
        // Garbage is ignored, not "full".
        XCTAssertEqual(PerfTier.decide(machine: "iPhone10,6", physicalMemory: 2 * gb, lowPower: false, thermal: .nominal, override: "fast"), .lite)
    }

    func testTierIsMonotoneInEveryInput() {
        // Turning any input "worse" never gives a richer tier.
        let thermals: [ProcessInfo.ThermalState] = [.nominal, .fair, .serious, .critical]
        for m in ["iPhone10,6", "iPhone12,8", "iPhone17,1", "arm64"] { for r in [2 * gb, 3 * gb, 8 * gb] { for lp in [false, true] {
            var prev = PerfTier.full
            for t in thermals {
                let tier = PerfTier.decide(machine: m, physicalMemory: r, lowPower: lp, thermal: t)
                XCTAssertGreaterThanOrEqual(tier, prev, "\(m) \(r) \(lp) \(t.rawValue)")
                prev = tier
                if !lp { XCTAssertGreaterThanOrEqual(PerfTier.decide(machine: m, physicalMemory: r, lowPower: true, thermal: t), tier) }
            }
        } } }
    }

    // MARK: what each tier allows

    func testFullAllowsEverythingAsBefore() {
        let t = PerfTier.full
        XCTAssertTrue(t.liveBlur); XCTAssertTrue(t.liveShadows); XCTAssertTrue(t.decorativeLoops)
        XCTAssertEqual(t.artFps(30, small: false), 30)
        XCTAssertEqual(t.artFps(15, small: true), 15)
    }

    func testLiteCapsCanvasesAndStillsSmallArt() {
        let t = PerfTier.lite
        XCTAssertFalse(t.liveBlur); XCTAssertFalse(t.liveShadows); XCTAssertFalse(t.decorativeLoops)
        XCTAssertEqual(t.artFps(30, small: false), 15)
        XCTAssertEqual(t.artFps(10, small: false), 10)
        XCTAssertEqual(t.artFps(15, small: true), 0)
    }

    func testStillIsStill() {
        XCTAssertEqual(PerfTier.still.artFps(30, small: false), 0)
        XCTAssertEqual(PerfTier.still.artFps(15, small: true), 0)
        XCTAssertFalse(PerfTier.still.decorativeLoops)
    }

    // MARK: the pre-rendered shadow bitmap

    private func alpha(_ img: UIImage, _ x: CGFloat, _ y: CGFloat) -> CGFloat {
        let s = img.scale
        guard let cg = img.cgImage, let data = cg.dataProvider?.data, let p = CFDataGetBytePtr(data) else { return -1 }
        let px = Int(x * s), py = Int(y * s)
        let i = py * cg.bytesPerRow + px * (cg.bitsPerPixel / 8)
        // Alpha position depends on the bitmap's layout; UIGraphicsImageRenderer gives premultiplied BGRA/RGBA with alpha last or first.
        let info = cg.alphaInfo
        let ai = (info == .premultipliedFirst || info == .first) ? 0 : 3
        return CGFloat(p[i + ai]) / 255
    }

    func testShadowBitmapReachAndOffset() {
        let spec = ClShadowSpec(.black.opacity(0.5), radius: 10, y: 8)
        let reach = PrerenderedShadow.reach([spec])
        XCTAssertEqual(reach, 28)   // 2 x radius + offset
        let size = CGSize(width: 120, height: 40)
        let img = PrerenderedShadow.image(size: size, corner: 20, specs: [spec], scale: 2)
        XCTAssertEqual(img.size.width, size.width + 2 * reach, accuracy: 0.5)
        XCTAssertEqual(img.size.height, size.height + 2 * reach, accuracy: 0.5)
        let cx = reach + size.width / 2
        // The shape itself is cut out (the view sits there).
        XCTAssertEqual(alpha(img, cx, reach + size.height / 2), 0, accuracy: 0.01)
        // Offset y = +8 points DOWN: more shadow just below the shape than just above it.
        let below = alpha(img, cx, reach + size.height + 6), above = alpha(img, cx, reach - 6)
        XCTAssertGreaterThan(below, 0.05, "below \(below)")
        XCTAssertGreaterThan(below, above + 0.05, "below \(below) above \(above)")
        // Fades out before the canvas edge.
        XCTAssertLessThan(alpha(img, 1, 1), 0.02)
    }

    func testShadowBitmapIsCached() {
        let spec = ClShadowSpec(.black.opacity(0.35), radius: 12, y: 8)
        let a = PrerenderedShadow.image(size: CGSize(width: 240, height: 61), corner: 30.5, specs: [spec], scale: 3)
        let b = PrerenderedShadow.image(size: CGSize(width: 240, height: 61), corner: 30.5, specs: [spec], scale: 3)
        XCTAssertTrue(a === b)
    }

    func testPreBlurIsTinyAndKeepsAspect() {
        let src = UIGraphicsImageRenderer(size: CGSize(width: 400, height: 200)).image { c in UIColor.red.setFill(); c.fill(CGRect(x: 0, y: 0, width: 400, height: 200)) }
        let b = PreBlurred.image(src)
        XCTAssertEqual(b.size.width * b.scale, 12)
        XCTAssertEqual(b.size.height * b.scale, 6)
        XCTAssertTrue(PreBlurred.image(src) === b)
    }
}
