import Foundation

/// The phone's tilt → the key sculpture's motion, as ONE pure function. Mirrors Android
/// `onboarding/KeyTilt.kt` 1:1 (same constants, same maths); unit-tested in KeyTiltTests.
///
/// Input is the device's rotation since the step appeared, in radians about the screen's axes
/// (`rawX`: right edge away = positive; `rawY`: top edge away = positive). A slow baseline follows the
/// raw pose so a held tilt drifts back to centre; the difference is scaled so `maxRad` reaches the edge
/// and clamped to -1...1; a short low-pass smooths noise; calm mode is always exactly zero.
struct TiltState: Equatable {
    var baseX: Float = 0, baseY: Float = 0, x: Float = 0, y: Float = 0
    static let zero = TiltState()
}

enum KeyTilt {
    static let maxRad: Float = 0.30
    static let smoothMs: Float = 110
    static let recentreMs: Float = 3200
    static let sceneRad: Float = 0.28
    static let lightTravel: Float = 0.32

    static func step(_ s: TiltState, rawX: Float, rawY: Float, dtMs: Float, calm: Bool) -> TiltState {
        if calm { return .zero }
        if !rawX.isFinite || !rawY.isFinite { return s }
        let dt = min(max(dtMs, 0), 100)
        let kb = 1 - exp(-dt / recentreMs)
        let bx = s.baseX + (rawX - s.baseX) * kb
        let by = s.baseY + (rawY - s.baseY) * kb
        let tx = clamp1((rawX - bx) / maxRad)
        let ty = clamp1((rawY - by) / maxRad)
        let ks = 1 - exp(-dt / smoothMs)
        return TiltState(baseX: bx, baseY: by, x: clamp1(s.x + (tx - s.x) * ks), y: clamp1(s.y + (ty - s.y) * ks))
    }
    static func sceneYaw(_ s: TiltState) -> Float { s.x * sceneRad }
    static func scenePitch(_ s: TiltState) -> Float { -s.y * sceneRad }
    static func layerShiftX(_ s: TiltState, depth: Float, maxPx: Float) -> Float { s.x * depth * maxPx }
    static func layerShiftY(_ s: TiltState, depth: Float, maxPx: Float) -> Float { s.y * depth * maxPx }
    static func lightX(_ s: TiltState) -> Float { 0 - s.x * lightTravel }
    static func lightY(_ s: TiltState) -> Float { s.y * lightTravel }
    private static func clamp1(_ v: Float) -> Float { min(max(v, -1), 1) }
}
