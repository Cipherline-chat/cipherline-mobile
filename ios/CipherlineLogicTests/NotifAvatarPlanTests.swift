import XCTest

/// The picture of a message banner: which face / badge, the badge's geometry (Android `NotifArt.withBadge`'s proportions) and the fallbacks.
final class NotifAvatarPlanTests: XCTestCase {
    typealias P = NotifAvatarPlan

    func testDMWithPhoto() { XCTAssertEqual(P.choose(showPictures: true, havePhoto: true, isServer: false, haveServerIcon: false), .init(face: .photo, badge: .none)) }
    func testDMWithoutPhotoFallsBackToInitials() { XCTAssertEqual(P.choose(showPictures: true, havePhoto: false, isServer: false, haveServerIcon: false), .init(face: .initials, badge: .none)) }
    func testPicturesOffIgnoresAPhoto() { XCTAssertEqual(P.choose(showPictures: false, havePhoto: true, isServer: false, haveServerIcon: false).face, .initials) }
    func testServerBannerWithIcon() { XCTAssertEqual(P.choose(showPictures: true, havePhoto: true, isServer: true, haveServerIcon: true), .init(face: .photo, badge: .serverIcon)) }
    func testServerBannerWithoutIconGetsTheInitialTile() { XCTAssertEqual(P.choose(showPictures: true, havePhoto: true, isServer: true, haveServerIcon: false).badge, .serverInitials) }
    func testServerBannerWithNothingStillBadged() { XCTAssertEqual(P.choose(showPictures: true, havePhoto: false, isServer: true, haveServerIcon: false), .init(face: .initials, badge: .serverInitials)) }
    func testNoBadgeOutsideServers() {
        for show in [true, false] { for photo in [true, false] { for icon in [true, false] {
            XCTAssertEqual(P.choose(showPictures: show, havePhoto: photo, isServer: false, haveServerIcon: icon).badge, .none)
        } } }
    }

    func testBadgeProportionsMatchAndroid() {
        let g = P.badgeGeometry(size: 256)
        XCTAssertEqual(g.box.width, 256 * 0.32, accuracy: 0.001)
        XCTAssertEqual(g.box.width, g.box.height, accuracy: 0.001)
        XCTAssertEqual(g.ringBox.width - g.box.width, 2 * 256 * 0.03, accuracy: 0.001)
        XCTAssertEqual(g.cornerRadius, g.box.width * 0.24, accuracy: 0.001)
    }

    func testBadgeSitsTopLeftAndInsideTheCircle() {
        for size in [96.0, 192.0, 256.0] {
            let g = P.badgeGeometry(size: size), c = size / 2
            XCTAssertLessThan(g.box.midX, size / 2)
            XCTAssertLessThan(g.box.midY, size / 2)
            XCTAssertEqual(g.box.midX, g.box.midY, accuracy: 0.001)
            // The painted ring's farthest point (its rounded corner, along the diagonal) is inside the circle: not cropped by the system.
            let r = g.ringCornerRadius, half = g.ringBox.width / 2
            let farthest = (c - g.ringBox.midX) * 2.0.squareRoot() + ((half - r) * 2.0.squareRoot() + r)
            XCTAssertLessThanOrEqual(farthest, c + 0.001)
            XCTAssertGreaterThanOrEqual(g.ringBox.minX, 0)
            XCTAssertGreaterThanOrEqual(g.ringBox.minY, 0)
        }
    }

    func testServerInitials() {
        XCTAssertEqual(P.serverInitials("Iron Lab"), "IL")
        XCTAssertEqual(P.serverInitials("my-cool_server extra"), "MC")
        XCTAssertEqual(P.serverInitials("alpha"), "A")
        XCTAssertEqual(P.serverInitials("   "), "?")
        XCTAssertEqual(P.serverInitials(""), "?")
    }

    func testPersonInitialsMatchTheApp() {
        XCTAssertEqual(P.initials("Alice Reef"), "AR")
        XCTAssertEqual(P.initials("alice"), "AL")
        XCTAssertEqual(P.initials("A B C"), "AB")
        XCTAssertEqual(P.initials(""), "?")
    }

    func testNetworkBudget() {
        XCTAssertTrue(P.mayUseNetwork(spent: 0))
        XCTAssertTrue(P.mayUseNetwork(spent: P.networkBudget - 0.01))
        XCTAssertFalse(P.mayUseNetwork(spent: P.networkBudget))
        XCTAssertFalse(P.mayUseNetwork(spent: 60))
    }

    func testBoundsAreSmall() {
        XCTAssertLessThanOrEqual(P.side, 256)
        XCTAssertLessThanOrEqual(P.decodeMax, 256)
        XCTAssertLessThanOrEqual(P.maxBytes, 8 * 1024 * 1024)
    }
}
