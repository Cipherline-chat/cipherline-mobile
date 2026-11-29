import XCTest

final class BiometricOfferPlanTests: XCTestCase {
    typealias P = BiometricOfferPlan
    func testOffersAfterPinSetWhenReadyAndOff() {
        for k in [P.Kind.faceID, .touchID, .opticID, .generic] {
            XCTAssertTrue(P.shouldOffer(pinJustSet: true, capability: .ready(k), alreadyEnabled: false))
        }
    }
    func testSkipsWhenNoPinJustSet() { XCTAssertFalse(P.shouldOffer(pinJustSet: false, capability: .ready(.faceID), alreadyEnabled: false)) }
    func testSkipsSilentlyWhenNotEnrolledOrUnavailable() {
        XCTAssertFalse(P.shouldOffer(pinJustSet: true, capability: .notEnrolled, alreadyEnabled: false))
        XCTAssertFalse(P.shouldOffer(pinJustSet: true, capability: .unavailable, alreadyEnabled: false))
    }
    func testSkipsWhenAlreadyEnabled() { XCTAssertFalse(P.shouldOffer(pinJustSet: true, capability: .ready(.touchID), alreadyEnabled: true)) }
    func testExactlyTheReadyCombinationOffers() {
        let caps: [P.Capability] = [.ready(.faceID), .notEnrolled, .unavailable]
        var n = 0
        for p in [true, false] { for c in caps { for a in [true, false] where P.shouldOffer(pinJustSet: p, capability: c, alreadyEnabled: a) { n += 1 } } }
        XCTAssertEqual(n, 1)
    }
    func testCopyNamesTheRightBiometric() {
        XCTAssertEqual(P.title(.faceID), "Unlock with Face ID too?"); XCTAssertEqual(P.accept(.faceID), "Use Face ID")
        XCTAssertEqual(P.title(.touchID), "Unlock with Touch ID too?"); XCTAssertEqual(P.accept(.touchID), "Use Touch ID")
        XCTAssertEqual(P.title(.opticID), "Unlock with Optic ID too?")
        XCTAssertEqual(P.title(.generic), "Unlock with biometrics too?"); XCTAssertEqual(P.accept(.generic), "Use biometrics")
    }
}
