//! QUIC endpoints with Callio's TLS and timeout settings.

use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use quinn::{
    ClientConfig, Connection, Endpoint, IdleTimeout, ServerConfig, TransportConfig, VarInt,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
};
use rustls::{
    CertificateError, DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
    version::TLS13,
};
use thiserror::Error;

use crate::{Fingerprint, ServerIdentity};

const ALPN: &[u8] = b"callio/1";
const KEEP_ALIVE: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT_MS: u32 = 15_000;
/// First guess of the round-trip time, which paces handshake retries.
const INITIAL_RTT: Duration = Duration::from_millis(100);
/// About 100 ms of high-fidelity voice for several speakers. When the link stalls,
/// the oldest datagrams are dropped instead of building up delay.
const DATAGRAM_SEND_BUFFER: usize = 32 * 1024;

/// A connection could not be made.
#[derive(Debug, Error)]
pub enum ConnectError {
    /// The TLS settings are not usable.
    #[error("invalid TLS configuration")]
    Tls(#[from] rustls::Error),
    /// The connection could not be started.
    #[error("could not start the connection")]
    Start(#[from] quinn::ConnectError),
    /// The server has another certificate than the pinned one.
    #[error("the server's certificate does not match the fingerprint")]
    FingerprintMismatch,
    /// The handshake failed.
    #[error("the connection failed")]
    Handshake(#[from] quinn::ConnectionError),
}

/// Opens the server's endpoint.
///
/// # Errors
///
/// Fails when the identity is not valid or the address cannot be bound.
pub fn server_endpoint(addr: SocketAddr, identity: &ServerIdentity) -> io::Result<Endpoint> {
    let (certificate, key) = identity.tls_parts();
    let mut tls =
        rustls::ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_protocol_versions(&[&TLS13])
            .map_err(io::Error::other)?
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .map_err(io::Error::other)?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = QuicServerConfig::try_from(tls).map_err(io::Error::other)?;
    let mut config = ServerConfig::with_crypto(Arc::new(crypto));
    config.transport_config(transport_config());
    Endpoint::server(config, addr)
}

/// Opens an endpoint that can reach servers of the same address family as `server`.
///
/// # Errors
///
/// Fails when no local socket can be bound.
pub fn client_endpoint(server: SocketAddr) -> io::Result<Endpoint> {
    Endpoint::client(match server {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    })
}

/// Connects to a server, accepting only the certificate with this fingerprint.
///
/// # Errors
///
/// Fails when the server cannot be reached or has another certificate.
pub async fn connect(
    endpoint: &Endpoint,
    server: SocketAddr,
    fingerprint: Fingerprint,
) -> Result<Connection, ConnectError> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let mismatch = Arc::new(AtomicBool::new(false));
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCertificate {
            fingerprint,
            mismatch: Arc::clone(&mismatch),
            provider,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = QuicClientConfig::try_from(tls)
        .map_err(|error| rustls::Error::General(error.to_string()))?;
    let mut config = ClientConfig::new(Arc::new(crypto));
    config.transport_config(transport_config());
    endpoint
        .connect_with(config, server, "callio")?
        .await
        .map_err(|error| {
            if mismatch.load(Ordering::Relaxed) {
                ConnectError::FingerprintMismatch
            } else {
                error.into()
            }
        })
}

fn transport_config() -> Arc<TransportConfig> {
    let mut config = TransportConfig::default();
    config
        .initial_rtt(INITIAL_RTT)
        .keep_alive_interval(Some(KEEP_ALIVE))
        .max_idle_timeout(Some(IdleTimeout::from(VarInt::from_u32(IDLE_TIMEOUT_MS))))
        .datagram_send_buffer_size(DATAGRAM_SEND_BUFFER);
    Arc::new(config)
}

/// Trusts one certificate by fingerprint. The handshake signature is still checked,
/// which proves that the server holds the certificate's private key.
#[derive(Debug)]
struct PinnedCertificate {
    fingerprint: Fingerprint,
    mismatch: Arc<AtomicBool>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if Fingerprint::of(end_entity) == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            self.mismatch.store(true, Ordering::Relaxed);
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
