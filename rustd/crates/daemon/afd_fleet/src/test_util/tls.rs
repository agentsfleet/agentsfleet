//! Ephemeral certificate authority for one exact host: the configured storage
//! host, or the fixed GitHub origin.
#![expect(
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test support: a fixture CA that cannot be made is a broken test"
)]

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::Arc;
use tokio_rustls::TlsAcceptor;

/// A CA the caller trusts, and a TLS acceptor serving a leaf it signed for `host`.
#[must_use]
pub fn server(host: &str) -> (reqwest::Certificate, TlsAcceptor) {
    let mut authority = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    authority.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let issuer = CertifiedIssuer::self_signed(authority, KeyPair::generate().expect("CA key"))
        .expect("CA certificate");
    let leaf_key = KeyPair::generate().expect("leaf key");
    let leaf = CertificateParams::new(vec![host.to_owned()])
        .expect("host parameters")
        .signed_by(&leaf_key, &issuer)
        .expect("leaf certificate");
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("TLS versions")
    .with_no_client_auth()
    .with_single_cert(
        vec![leaf.der().clone()],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
    )
    .expect("TLS server");
    (
        reqwest::Certificate::from_der(issuer.der()).expect("CA trust"),
        TlsAcceptor::from(Arc::new(config)),
    )
}
