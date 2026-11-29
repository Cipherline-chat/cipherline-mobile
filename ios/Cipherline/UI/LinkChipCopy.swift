import Foundation

/// What a composer link-preview chip SAYS in each state (pure, unit-tested; desktop `ComposerEmbedPreviews` copy, 2026-11-28 embed-reliability).
///
///  - loading:      "Building preview…" / the host
///  - failed:       nothing came because of a passing failure (a timeout, a reset, a 5xx, a verify page): "Preview didn’t load" + Retry
///  - transient:    a card came but a passing failure spoiled it (no picture): "<site> · didn’t fully load" + Retry
///  - snapshotting: a page picture is being made: "Capturing a picture of the page…" (no Retry while it runs)
///  - otherwise:    the title and the site
/// A link with NO preview (a definitive "none") has no chip at all; it is not a state here.
enum LinkChipCopy {
    static func title(loading: Bool, failed: Bool, title: String?, host: String) -> String {
        loading ? "Building preview…" : (failed ? "Preview didn’t load" : (title ?? host))
    }

    static func subtitle(loading: Bool, snapshotting: Bool, transient: Bool, site: String?, host: String) -> String {
        if loading { return host }
        if snapshotting { return "Capturing a picture of the page…" }
        if transient { return "\(site ?? host) · didn’t fully load" }
        return site ?? host
    }

    /// Retry is offered for a failed or spoiled chip, never while something is already being built or captured.
    static func canRetry(loading: Bool, snapshotting: Bool, failed: Bool, transient: Bool) -> Bool {
        !loading && !snapshotting && (failed || transient)
    }

    static func retryDescription(host: String) -> String { "Try the preview of \(host) again" }
}
