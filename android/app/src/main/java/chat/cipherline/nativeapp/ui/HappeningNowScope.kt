package chat.cipherline.nativeapp.ui

/**
 * Owner 2026-11-26: the "HAPPENING NOW" rows at the top of a server's channel list show ONLY the open server's calls — a call in
 * server B must not appear while server A is open (B stays on the rail badge; your own call has the call pill / Return bar).
 * [summarised]: the open server's 3+ calls are summed up in CallsSummaryRow, so list none. iOS twin: HappeningNowScope.swift.
 */
internal fun <T> scopeHappeningNow(all: List<T>, openServerId: String, summarised: Boolean, serverId: (T) -> String): List<T> =
    if (summarised) emptyList() else all.filter { serverId(it) == openServerId }
