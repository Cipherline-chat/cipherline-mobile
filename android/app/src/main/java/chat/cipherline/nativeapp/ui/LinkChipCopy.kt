package chat.cipherline.nativeapp.ui

/**
 * What a composer link-preview chip SAYS in each state (pure, unit-tested; desktop `ComposerEmbedPreviews` copy, 2026-11-28 embed-reliability).
 *
 *  - loading:    "Building preview…" / the host
 *  - failed:     nothing came because of a passing failure (a timeout, a reset, a 5xx, a verify page): "Preview didn’t load" + Retry
 *  - transient:  a card came but a passing failure spoiled it (no picture): "<site> · didn’t fully load" + Retry
 *  - snapshotting: a page picture is being made: "Capturing a picture of the page…" (no Retry while it runs)
 *  - otherwise:  the title and the site
 * A link with NO preview (a definitive "none") has no chip at all; it is not a state here.
 */
object LinkChipCopy {
    fun title(loading: Boolean, failed: Boolean, title: String?, host: String): String =
        if (loading) "Building preview…" else if (failed) "Preview didn’t load" else (title ?: host)

    fun subtitle(loading: Boolean, snapshotting: Boolean, transient: Boolean, site: String?, host: String): String =
        if (loading) host
        else if (snapshotting) "Capturing a picture of the page…"
        else if (transient) "${site ?: host} · didn’t fully load"
        else (site ?: host)

    /** Retry is offered for a failed or spoiled chip, never while something is already being built or captured. */
    fun canRetry(loading: Boolean, snapshotting: Boolean, failed: Boolean, transient: Boolean): Boolean = !loading && !snapshotting && (failed || transient)

    fun retryDescription(host: String): String = "Try the preview of $host again"
}
