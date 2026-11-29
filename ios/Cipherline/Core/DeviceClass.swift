import Foundation

/// Which kind of phone this is, decided once per process (perf-1; the iOS twin of Android `core/DeviceClass.kt`). A low-end phone gets cheaper
/// decoration (smaller image caches); a normal phone is unchanged. Nothing here touches security or message delivery.
///
/// Inputs: physical memory (iPhones with 3 GB or less: iPhone 6s .. X / 8 Plus / XR) or Low Power Mode being on right now is NOT used (it
/// changes at run time); `ProcessInfo.physicalMemory` is. Unit-testable pure rule: `decide`.
/// The DRAWING budget (blur, shadows, decorative loops, canvas frame rates) is `PerfTier` (DesignSystem/PerfTier.swift): this RAM rule
/// plus the chip, Low Power Mode and the thermal state, live. This type stays the memory rule for cache sizes.
enum DeviceClass {
    static let lowRamBytes: UInt64 = 3_300_000_000

    static func decide(physicalMemory: UInt64) -> Bool { physicalMemory > 0 && physicalMemory < lowRamBytes }

    static let lowEnd: Bool = decide(physicalMemory: ProcessInfo.processInfo.physicalMemory)

    /// A memory ceiling for a cache: `normal` on a normal phone, 40 % of it on a low-end one.
    static func cacheBytes(_ normal: Int) -> Int { lowEnd ? normal * 2 / 5 : normal }
}
