use std::sync::Arc;

use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::CertificateDer;

use crate::NetError;

/// Mozilla roots plus `extra_roots_pem` (zero or more PEM certificates).
/// `alpn`: `["h2", "http/1.1"]` for REST; `["http/1.1"]` for the WebSocket (an upgrade
/// cannot run over HTTP/2).
pub fn client_config(extra_roots_pem: Option<&str>, alpn: &[&str]) -> Result<Arc<ClientConfig>, NetError> {
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(pem) = extra_roots_pem {
        for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            let cert = cert.map_err(|e| NetError::Config(format!("extra root: {e}")))?;
            roots.add(cert).map_err(|e| NetError::Config(format!("extra root: {e}")))?;
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| NetError::Config(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.as_bytes().to_vec()).collect();
    Ok(Arc::new(cfg))
}
