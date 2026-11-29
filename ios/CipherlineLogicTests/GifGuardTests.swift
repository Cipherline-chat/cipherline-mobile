import XCTest

/// gif-freeze: the header-only budget rules for received animations (twin of Android `AnimationGuardTest`).
final class GifGuardTests: XCTestCase {
    /// A GIF with a `w x h` logical screen and `n` 1x1 frames: a few hundred bytes whatever the canvas.
    private func gif(_ w: Int, _ h: Int, frames n: Int, fw: Int = 1, fh: Int = 1) -> Data {
        var b: [UInt8] = Array("GIF89a".utf8)
        b += [UInt8(w & 255), UInt8(w >> 8), UInt8(h & 255), UInt8(h >> 8), 0x80, 0, 0]
        b += [0, 0, 0, 255, 255, 255]
        b += [0x21, 0xFF, 0x0B] + Array("NETSCAPE2.0".utf8) + [0x03, 0x01, 0, 0, 0]
        for _ in 0..<n {
            b += [0x21, 0xF9, 0x04, 0x04, 0x05, 0x00, 0x00, 0x00]
            b += [0x2C, 0, 0, 0, 0, UInt8(fw & 255), UInt8(fw >> 8), UInt8(fh & 255), UInt8(fh >> 8), 0]
            b += [2, 1, 0x44, 0]     // LZW min code size, one sub-block, terminator (the data itself is never read)
        }
        b += [0x3B]
        return Data(b)
    }

    func testReadsCanvasAndFrameCountFromTheHeadersOnly() {
        let s = GifGuard.scanGif(gif(240, 180, frames: 20))
        XCTAssertEqual(s?.width, 240); XCTAssertEqual(s?.height, 180); XCTAssertEqual(s?.frames, 20)
        XCTAssertNil(GifGuard.scanGif(Data([1, 2, 3])))
    }

    func testANormalGifAnimates() {
        XCTAssertEqual(GifGuard.plan(gif(240, 180, frames: 20)).plan, .animate)
        XCTAssertEqual(GifGuard.plan(gif(1920, 1080, frames: 190)).plan, .animate)         // 2 MP x 190 = 394 M <= 400 M
    }

    func testAHundredAndEightByteGifDeclaringASixtyThousandSquareCanvasIsRefusedNotDecoded() {
        let bomb = gif(60_000, 60_000, frames: 3)
        XCTAssertLessThan(bomb.count, 200)
        XCTAssertEqual(GifGuard.plan(bomb).plan, .refuse)
        XCTAssertFalse(GifGuard.stillAllowed(bomb))
        XCTAssertEqual(GifGuard.plan(gif(10_000, 9_000, frames: 3)).plan, .refuse)
        XCTAssertEqual(GifGuard.plan(gif(4097, 10, frames: 3)).plan, .refuse)
    }

    func testABigButSaneCanvasShowsItsFirstFrameOnly() {
        XCTAssertEqual(GifGuard.plan(gif(4000, 4000, frames: 40)).plan, .still)            // 16 MP > 8.4 MP: no play, still allowed
        XCTAssertTrue(GifGuard.stillAllowed(gif(4000, 4000, frames: 40)))
        XCTAssertEqual(GifGuard.plan(gif(4096, 2049, frames: 2)).plan, .still)
        XCTAssertEqual(GifGuard.plan(gif(3840, 2160, frames: 2)).plan, .animate)           // 4K UHD is exactly inside
    }

    func testTooManyFramesOrTooMuchWorkFreezesOnTheFirstFrame() {
        XCTAssertEqual(GifGuard.plan(gif(64, 64, frames: 601)).plan, .still)
        XCTAssertEqual(GifGuard.plan(gif(64, 64, frames: 600)).plan, .animate)
        XCTAssertEqual(GifGuard.plan(gif(1920, 1080, frames: 200)).plan, .still)           // 415 M > 400 M
        XCTAssertEqual(GifGuard.plan(gif(1920, 1080, frames: 300)).plan, .still)
        XCTAssertEqual(GifGuard.plan(gif(320, 240, frames: 2500)).plan, .still)
    }

    func testOversizedFilesAreNeverAnimated() {
        let v = GifGuard.judge(bytes: GifGuard.maxBytes + 1, width: 100, height: 100, frames: 10)
        XCTAssertEqual(v.plan, .still)
        XCTAssertEqual(GifGuard.judge(bytes: GifGuard.maxBytes, width: 100, height: 100, frames: 10).plan, .animate)
    }

    func testSingleFrameAndUnknownBytesAreNotAnimations() {
        XCTAssertEqual(GifGuard.plan(gif(100, 100, frames: 1)).plan, .notAnimated)
        XCTAssertEqual(GifGuard.plan(Data([0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])).plan, .notAnimated)
        XCTAssertFalse(GifGuard.isAnimation(gif(100, 100, frames: 1)))
        XCTAssertTrue(GifGuard.isAnimation(gif(100, 100, frames: 2)))
        XCTAssertTrue(GifGuard.isAnimation(gif(60_000, 60_000, frames: 3)))               // refused, but still "a GIF" (wears the tag)
    }

    func testTruncatedAndCorruptGifsNeverCrashTheScan() {
        let d = gif(100, 100, frames: 10)
        for cut in [0, 5, 12, 13, 20, 40, d.count / 2, d.count - 1] { _ = GifGuard.plan(d.prefix(cut)) }
        var junk = [UInt8](d); for i in stride(from: 14, to: junk.count, by: 7) { junk[i] = 0xAA }
        _ = GifGuard.plan(Data(junk))
        XCTAssertEqual(GifGuard.plan(d.prefix(14)).plan, .refuse)                           // header only: no frame at all
    }

    func testAnimatedWebPAndApngAreJudgedByTheirCanvasAndFrames() {
        func riff(_ w: Int, _ h: Int, anmf: Int) -> Data {
            var b: [UInt8] = Array("RIFF".utf8) + [0, 0, 0, 0] + Array("WEBPVP8X".utf8) + [10, 0, 0, 0, 0x02, 0, 0, 0]
            b += [UInt8((w - 1) & 255), UInt8(((w - 1) >> 8) & 255), UInt8((w - 1) >> 16), UInt8((h - 1) & 255), UInt8(((h - 1) >> 8) & 255), UInt8((h - 1) >> 16)]
            for _ in 0..<anmf { b += Array("ANMF".utf8) + [16, 0, 0, 0] + [UInt8](repeating: 0, count: 16) }
            return Data(b)
        }
        XCTAssertEqual(GifGuard.plan(riff(200, 200, anmf: 10)).plan, .animate)
        XCTAssertEqual(GifGuard.plan(riff(30_000, 30_000, anmf: 10)).plan, .refuse)
        XCTAssertEqual(GifGuard.plan(riff(200, 200, anmf: 700)).plan, .still)
    }

    func testPlayingSlotsAreBoundedUnlessTheTapForcesOne() {
        while GifPlayingSlots.now > 0 { GifPlayingSlots.release() }
        var held = 0
        for _ in 0..<GifGuard.maxPlaying { if GifPlayingSlots.tryAcquire() { held += 1 } }
        XCTAssertEqual(held, GifGuard.maxPlaying)
        XCTAssertFalse(GifPlayingSlots.tryAcquire())
        XCTAssertTrue(GifPlayingSlots.tryAcquire(force: true))         // a tap always plays
        for _ in 0...GifGuard.maxPlaying { GifPlayingSlots.release() }
        XCTAssertEqual(GifPlayingSlots.now, 0)
    }
}
