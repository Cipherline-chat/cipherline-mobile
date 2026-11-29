import Foundation

/// Which server this build talks to, chosen at BUILD time exactly like Android's `CL_ENV` switch
/// (`android/app/build.gradle.kts`): `dev` (the default; the simulator reaches the dev API through
/// an SSH reverse tunnel to the build Mac, `ssh -R 3005:127.0.0.1:3005 <mac-host>`), `staging`
/// (https://api-staging.cipherline.chat, a pre-release server) or `prod`
/// (https://api.cipherline.chat). The build passes `CL_ENV=<env>` to xcodebuild; Info.plist carries it as `CLEnv`.
/// `staging` and `prod` talk TLS only and carry NEITHER the dev CA nor the media redirect. Like desktop's
/// `VITE_API_HOST`, only the API/WS host changes; every other host (media, website, invite, billing portal) is the
/// production one and LiveKit's URL comes from the API. A missing / unexpanded / unknown value is dev, like Android
/// (Android fails the build on an unknown value; the Run Script phase "Verify CL_ENV" in project.yml does the same here).
/// Written blind (Mac unreachable).
enum ApiEnv {
    /// "dev" | "staging" | "prod".
    static let env: String = {
        let v = (Bundle.main.object(forInfoDictionaryKey: "CLEnv") as? String) ?? ""
        if v == "prod" || v == "staging" || v == "dev" { return v }
        // Missing, unexpanded ("$(CL_ENV)") or unknown. A Debug build falls back to dev; a RELEASE build fails CLOSED to prod (real TLS host,
        // no cleartext, no dev CA), never to the dev stack (security review I-4).
        #if DEBUG
        return "dev"
        #else
        return "prod"
        #endif
    }()
    static let isProd = env == "prod"
    static let isStaging = env == "staging"
    /// True for every build that talks to a real server (staging AND prod): TLS only, no dev CA.
    static let isRealServer = env != "dev"
    private static let apiHost: String? = isProd ? "api.cipherline.chat" : (isStaging ? "api-staging.cipherline.chat" : nil)
    /// DEBUG dev builds only: `CL_DEV_API_PORT` (simctl launch with `SIMCTL_CHILD_CL_DEV_API_PORT=3791`) moves the loopback port, so a lane can reach
    /// its own fake server through its own tunnel while another lane's tunnel holds 3005. Still 127.0.0.1; never reachable in a Release build.
    private static let devPort: String = {
        #if DEBUG
        if let p = ProcessInfo.processInfo.environment["CL_DEV_API_PORT"], let n = Int(p), (1024...65535).contains(n) { return String(n) }
        #endif
        return "3005"
    }()
    static let base = apiHost.map { "https://\($0)/v1" } ?? "http://127.0.0.1:\(devPort)/v1"
    static let ws = apiHost.map { "wss://\($0)/v1/ws" } ?? "ws://127.0.0.1:\(devPort)/v1/ws"
    /// Settings → About shows this for staging builds ("STAGING · api-staging.cipherline.chat · <sha>").
    static let stagingMarker: String? = isStaging ? "STAGING · \(apiHost ?? "") · " + ((Bundle.main.object(forInfoDictionaryKey: "CLGitSha") as? String) ?? "unknown") : nil
    /// Diagnostics channel, like desktop: stable (prod) / staging / dev.
    static let channel = isProd ? "stable" : (isStaging ? "staging" : "dev")
    static let appVersion = "0.2.0"
    /// Client attestation secret of an OFFICIAL build (`CL_ATTEST_SECRET` at build time, via Info.plist `CLAttestSecret`;
    /// never committed). Empty / unexpanded = no header, like Android's `BuildConfig.ATTEST_SECRET`.
    static let attestSecret: String? = {
        let v = (Bundle.main.object(forInfoDictionaryKey: "CLAttestSecret") as? String) ?? ""
        return v.isEmpty || v.hasPrefix("$(") ? nil : v
    }()

    /// DEV: presigned media URLs name https://media.cipherline.chat, served by the dev box's Caddy
    /// under its local CA. The simulator reaches it through the same tunnel (`-R 8443:127.0.0.1:443`)
    /// and trusts the CA in `DevStack/dev-roots.pem`. A staging or prod build has neither.
    static let mediaOverrides = [HostOverride(host: "media.cipherline.chat", addr: "127.0.0.1:8443")]
    static var devRoots: String? {
        if isRealServer { return nil }
        return Bundle.main.url(forResource: "dev-roots", withExtension: "pem").flatMap { try? String(contentsOf: $0, encoding: .utf8) }
    }
}
