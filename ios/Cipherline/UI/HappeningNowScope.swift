import Foundation

/// Owner 2026-11-26: the "Happening now" rows at the top of a server's channel list show ONLY the open server's calls — a call in
/// server B must not appear while server A is open (B still shows on the rail badge; your own call has the call bar/pill).
/// Pure (server ids in, indices out) so the logic test needs no FFI types. Android twin: `scopeHappeningNow` (ServerCalls.kt).
enum HappeningNowScope {
    /// Indices of the rows to list. `summarised`: the open server's 3+ calls are summed up in ServerCallsSummary, so list none.
    static func indices(serverIds: [String], open: String, summarised: Bool) -> [Int] {
        if summarised { return [] }
        return serverIds.indices.filter { serverIds[$0] == open }
    }
}
