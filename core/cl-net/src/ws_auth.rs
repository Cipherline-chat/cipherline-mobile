//! Gateway credential transport (audit N-02).
//!
//! The access JWT and the attestation used to ride the WebSocket URL (`?token=&attest=`), where edge / ingress access logs capture them.
//! They now travel in the `Sec-WebSocket-Protocol` request header, exactly as the desktop does (`apps/desktop/src/utils/wsAuth.ts`):
//!
//! ```text
//! Sec-WebSocket-Protocol: cipherline.v1, cl-token.<access JWT>, cl-attest.<base64url attest>
//! ```
//!
//! The server echoes ONLY `cipherline.v1`. Non-secret params (`version`, `platform`) stay in the query.
//!
//! An API that predates header auth accepts the upgrade and then closes 1008 "no token". [`WsAuthState`] detects that with ONE query-form
//! probe after an unconfirmed header attempt (the desktop's `probeQueryAuth`) and only a probe that really connects (first inbound frame)
//! marks the server legacy for the rest of the session. No function here logs, and none of the types print a credential.
use std::fmt;

use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Request, Response};

pub const WS_SUBPROTOCOL: &str = "cipherline.v1";
const TOKEN_PREFIX: &str = "cl-token.";
const ATTEST_PREFIX: &str = "cl-attest.";
const CLOSE_POLICY_VIOLATION: u16 = 1008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsAuthMode {
    /// Credentials in `Sec-WebSocket-Protocol` (default).
    Header,
    /// The legacy `?token=&attest=` form: only for an API that predates header auth.
    Query,
}

/// Standard base64 -> base64url, no padding (a valid RFC 6455 subprotocol token).
pub fn to_base64url(b64: &str) -> String {
    b64.chars().filter(|c| *c != '=').map(|c| match c { '+' => '-', '/' => '_', c => c }).collect()
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// The non-secret query: `version` and `platform` only (the phone has never sent `device_id`: see docs/handoff/conn-stability.md).
fn base_url(ws_url: &str, version: &str, platform: &str) -> String {
    format!("{ws_url}?version={}&platform={}", enc(version), enc(platform.trim()))
}

/// The value of the `Sec-WebSocket-Protocol` request header.
pub fn protocol_header(token: &str, attest: Option<&str>) -> String {
    let mut v = format!("{WS_SUBPROTOCOL}, {TOKEN_PREFIX}{token}");
    if let Some(a) = attest.filter(|a| !a.is_empty()) {
        v.push_str(&format!(", {ATTEST_PREFIX}{}", to_base64url(a)));
    }
    v
}

/// A credential-bearing request. Never `Debug`-print or log it: the header (Header mode) or the URL (Query mode) holds the secrets.
pub struct WsRequest(pub Request<()>);

impl fmt::Debug for WsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WsRequest(<redacted>)")
    }
}

/// Build the upgrade request for `mode`. `None` when the URL or the token is not a valid request (a token that is not a legal header
/// value cannot be sent in Header mode; the caller treats it as "no token yet").
pub fn build_request(ws_url: &str, token: &str, version: &str, platform: &str, attest: Option<&str>, mode: WsAuthMode) -> Option<WsRequest> {
    let attest = attest.filter(|a| !a.is_empty());
    let (url, header) = match mode {
        WsAuthMode::Header => (base_url(ws_url, version, platform), Some(protocol_header(token, attest))),
        WsAuthMode::Query => {
            let mut u = format!("{}?token={}&version={}&platform={}", ws_url, enc(token), enc(version), enc(platform.trim()));
            if let Some(a) = attest {
                u.push_str(&format!("&attest={}", enc(a)));
            }
            (u, None)
        }
    };
    let mut req = url.into_client_request().ok()?;
    if let Some(h) = header {
        let mut v = HeaderValue::from_str(&h).ok()?;
        v.set_sensitive(true);
        req.headers_mut().insert("Sec-WebSocket-Protocol", v);
    }
    Some(WsRequest(req))
}

/// Header mode only: the server must have selected exactly `cipherline.v1`. Anything else (none, a credential entry echoed back, extra
/// entries) is a failed handshake.
pub fn selected_protocol_ok<B>(resp: &Response<B>) -> bool {
    let mut it = resp.headers().get_all("sec-websocket-protocol").iter();
    matches!((it.next(), it.next()), (Some(v), None) if v.as_bytes() == WS_SUBPROTOCOL.as_bytes())
}

/// Per-gateway-session transport state. Pure, so the fallback is unit-tested without a socket.
#[derive(Debug, Default)]
pub struct WsAuthState {
    /// A probe confirmed that this API only understands the query form: stay on it for the session.
    lacks_header: bool,
    /// The next dial is the one query-form probe.
    probe_next: bool,
    /// A probe was dialled and has not been followed by a confirmed connection: no second probe (never a loop).
    probe_spent: bool,
}

/// What a dial was, so its outcome can be reported back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dial {
    pub mode: WsAuthMode,
    pub probe: bool,
}

impl WsAuthState {
    pub fn lacks_header(&self) -> bool {
        self.lacks_header
    }

    /// The mode for the next dial; consumes a pending probe.
    pub fn next_dial(&mut self) -> Dial {
        if self.lacks_header {
            return Dial { mode: WsAuthMode::Query, probe: false };
        }
        if self.probe_next {
            self.probe_next = false;
            self.probe_spent = true;
            return Dial { mode: WsAuthMode::Query, probe: true };
        }
        Dial { mode: WsAuthMode::Header, probe: false }
    }

    /// The first inbound frame of a socket arrived: the credentials were accepted. A confirmed probe marks the API legacy; a confirmed
    /// header connect re-arms the (single) probe for a future streak.
    pub fn on_confirmed(&mut self, d: Dial) {
        match d.mode {
            WsAuthMode::Query if d.probe => self.lacks_header = true,
            WsAuthMode::Header => self.probe_spent = false,
            WsAuthMode::Query => {}
        }
    }

    /// A socket closed. A header attempt that never confirmed and closed 1008 queues ONE query probe.
    pub fn on_closed(&mut self, d: Dial, confirmed: bool, code: u16) {
        if d.mode == WsAuthMode::Header && !confirmed && code == CLOSE_POLICY_VIOLATION && !self.probe_spent {
            self.probe_next = true;
        }
    }

    pub fn probe_pending(&self) -> bool {
        self.probe_next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJ1c2VyX2lkIjoieCJ9.sig-_nature";

    #[test]
    fn base64url_strips_padding_and_swaps_the_alphabet() {
        assert_eq!(to_base64url("a+b/c=="), "a-b_c");
        assert_eq!(to_base64url("abc="), "abc");
        assert_eq!(to_base64url("plain"), "plain");
    }

    #[test]
    fn the_attest_entry_is_base64url_of_the_standard_attest() {
        // base64("1700000000:ab+/") has '+' and '/' and padding in the standard alphabet
        let std = "MTcwMDAwMDAwMDphYisvPz8/Pw==";
        let h = protocol_header(JWT, Some(std));
        assert_eq!(h, format!("cipherline.v1, cl-token.{JWT}, cl-attest.MTcwMDAwMDAwMDphYisvPz8_Pw"));
        assert!(!h.contains('=') && !h.contains('+') && !h.contains('/'));
    }

    #[test]
    fn no_attest_means_no_attest_entry() {
        assert_eq!(protocol_header(JWT, None), format!("cipherline.v1, cl-token.{JWT}"));
        assert_eq!(protocol_header(JWT, Some("")), format!("cipherline.v1, cl-token.{JWT}"));
    }

    #[test]
    fn header_mode_url_carries_no_secret_and_the_header_carries_both() {
        let attest = "AAAA+/BB==";
        let r = build_request("wss://api.cipherline.chat/v1/ws", JWT, "0.2.0", " android ", Some(attest), WsAuthMode::Header).unwrap().0;
        assert_eq!(r.uri().to_string(), "wss://api.cipherline.chat/v1/ws?version=0.2.0&platform=android");
        let url = r.uri().to_string();
        assert!(!url.contains("token") && !url.contains("attest") && !url.contains(JWT) && !url.contains("AAAA"), "{url}");
        let h = r.headers().get("sec-websocket-protocol").unwrap().to_str().unwrap().to_owned();
        assert_eq!(h, format!("cipherline.v1, cl-token.{JWT}, cl-attest.AAAA-_BB"));
        // the websocket handshake headers are still there
        assert!(r.headers().contains_key("sec-websocket-key") && r.headers().contains_key("upgrade"));
        assert!(r.headers().get("sec-websocket-protocol").unwrap().is_sensitive());
    }

    #[test]
    fn query_mode_is_the_legacy_form_and_sends_no_protocol_header() {
        let r = build_request("wss://h/v1/ws", "a.b+c", "0.2.0", "ios", Some("x+y=="), WsAuthMode::Query).unwrap().0;
        assert_eq!(r.uri().to_string(), "wss://h/v1/ws?token=a.b%2Bc&version=0.2.0&platform=ios&attest=x%2By%3D%3D");
        assert!(r.headers().get("sec-websocket-protocol").is_none());
    }

    #[test]
    fn a_token_that_is_not_a_legal_header_value_is_refused_not_sent_in_the_url() {
        assert!(build_request("wss://h/v1/ws", "bad\ntoken", "1", "android", None, WsAuthMode::Header).is_none());
    }

    #[test]
    fn debug_of_a_request_never_prints_the_credentials() {
        let r = build_request("wss://h/v1/ws", JWT, "1", "android", Some("QQ=="), WsAuthMode::Header).unwrap();
        assert!(!format!("{r:?}").contains("eyJ"));
        let r = build_request("wss://h/v1/ws", JWT, "1", "android", None, WsAuthMode::Query).unwrap();
        assert!(!format!("{r:?}").contains("eyJ"));
    }

    fn resp(protocols: &[&str]) -> Response<()> {
        let mut b = Response::builder().status(101);
        for p in protocols { b = b.header("Sec-WebSocket-Protocol", *p); }
        b.body(()).unwrap()
    }

    #[test]
    fn only_exactly_cipherline_v1_is_an_accepted_selection() {
        assert!(selected_protocol_ok(&resp(&["cipherline.v1"])));
        assert!(!selected_protocol_ok(&resp(&[])), "nothing selected");
        assert!(!selected_protocol_ok(&resp(&["cipherline.v1, cl-token.x"])), "credential echoed");
        assert!(!selected_protocol_ok(&resp(&["cl-token.x"])));
        assert!(!selected_protocol_ok(&resp(&["cipherline.v1", "cipherline.v1"])), "duplicate");
        assert!(!selected_protocol_ok(&resp(&["cipherline.v2"])));
    }

    // ── fallback state machine ──
    const H: Dial = Dial { mode: WsAuthMode::Header, probe: false };
    const P: Dial = Dial { mode: WsAuthMode::Query, probe: true };

    #[test]
    fn starts_on_header() {
        let mut s = WsAuthState::default();
        assert_eq!(s.next_dial(), H);
        assert_eq!(s.next_dial(), H, "no state change without an outcome");
    }

    #[test]
    fn an_unconfirmed_header_close_1008_queues_exactly_one_query_probe_and_a_confirmed_probe_marks_the_api_legacy() {
        let mut s = WsAuthState::default();
        let d = s.next_dial();
        s.on_closed(d, false, 1008);
        assert!(s.probe_pending());
        let p = s.next_dial();
        assert_eq!(p, P);
        assert_eq!(s.next_dial(), H, "the probe is consumed: one only");
        // the probe connected
        s.on_confirmed(p);
        assert!(s.lacks_header());
        for _ in 0..3 { assert_eq!(s.next_dial(), Dial { mode: WsAuthMode::Query, probe: false }, "stays on the old form for the session"); }
    }

    #[test]
    fn a_probe_that_does_not_connect_does_not_mark_the_api_legacy_and_is_not_repeated() {
        let mut s = WsAuthState::default();
        let d = s.next_dial(); s.on_closed(d, false, 1008);
        let p = s.next_dial();
        assert_eq!(p, P);
        s.on_closed(p, false, 1008); // e.g. the token really was expired: the query form fails too
        assert!(!s.lacks_header());
        assert!(!s.probe_pending(), "a query attempt never queues a probe");
        // back on header; another unconfirmed 1008 must NOT queue a second probe (no loop)
        let d = s.next_dial();
        assert_eq!(d, H);
        s.on_closed(d, false, 1008);
        assert!(!s.probe_pending());
        assert_eq!(s.next_dial(), H);
    }

    #[test]
    fn a_confirmed_header_connection_rearms_the_probe_and_a_later_1008_after_confirmation_does_not_probe() {
        let mut s = WsAuthState::default();
        let d = s.next_dial(); s.on_closed(d, false, 1008);
        let p = s.next_dial();
        s.on_closed(p, false, 1008);
        let d = s.next_dial();
        s.on_confirmed(d); // a new server really does speak header auth
        s.on_closed(d, true, 1008); // token expiry on a proven socket: refresh path, never a probe
        assert!(!s.probe_pending());
        // a fresh streak may probe once again
        let d = s.next_dial();
        s.on_closed(d, false, 1008);
        assert!(s.probe_pending());
    }

    #[test]
    fn only_1008_on_an_unconfirmed_header_attempt_probes() {
        for code in [1000u16, 1001, 1006, 4401, 4403, 4426, 4503] {
            let mut s = WsAuthState::default();
            s.on_closed(H, false, code);
            assert!(!s.probe_pending(), "{code}");
        }
        let mut s = WsAuthState::default();
        s.on_closed(H, true, 1008);
        assert!(!s.probe_pending(), "confirmed");
        s.on_closed(Dial { mode: WsAuthMode::Query, probe: false }, false, 1008);
        assert!(!s.probe_pending(), "query attempt");
    }
}
