use axum::serve::Listener;
use rustls::DEFAULT_VERSIONS;
use rustls::crypto::aws_lc_rs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::CryptoProvider;
use tokio_rustls::rustls::pki_types::CertificateDer;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::server::ClientHello;
use tokio_rustls::rustls::server::ResolvesServerCert;
use tokio_rustls::rustls::sign::CertifiedKey;
use tokio_rustls::server::TlsStream;
use tracing::debug;
use tracing::error;

pub struct TlsListener<U: Listener> {
    acceptor: TlsAcceptor,
    under_layer: U,
}

impl<U: Listener> TlsListener<U> {
    pub fn new(acceptor: TlsAcceptor, under_layer: U) -> Self {
        Self {
            acceptor,
            under_layer,
        }
    }
}

impl<U: Listener<Addr = SocketAddr>> Listener for TlsListener<U>
where
    U::Addr: std::fmt::Display,
{
    type Io = TlsStream<U::Io>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (io, addr) = self.under_layer.accept().await;
            match timeout(Duration::from_secs(3), self.acceptor.accept(io)).await {
                Ok(r) => {
                    match r {
                        Ok(cnx) => {
                            return (cnx, addr);
                        }
                        Err(e) => {
                            error!(
                                "error during tls handshake connection from {}. error: {}",
                                addr, e
                            );
                            // let _ = e.source().
                        }
                    }
                }
                Err(_) => {
                    debug!("handshake timed out");
                }
            };
            // io.poll_shutdown(self).await;
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.under_layer.local_addr()
    }
}

/// Hot-reloadable certificate resolver.
///
/// A running TLS stack shares an `Arc<CertResolver>`; when the ACME job
/// renews the certificate on disk it can swap the in-memory chain without
/// restarting the server.
#[derive(Debug)]
pub struct CertResolver {
    current: RwLock<Arc<CertifiedKey>>,
}

impl CertResolver {
    /// Load the certificate/key pair from disk and build a resolver.
    pub fn load(key: impl AsRef<Path>, cert: impl AsRef<Path>) -> std::io::Result<Arc<Self>> {
        let certified = load_certified_key(key, cert)?;
        Ok(Arc::new(Self {
            current: RwLock::new(Arc::new(certified)),
        }))
    }

    /// Replace the in-memory certificate/key pair with the files on disk.
    pub fn reload(&self, key: impl AsRef<Path>, cert: impl AsRef<Path>) -> std::io::Result<()> {
        let certified = Arc::new(load_certified_key(key, cert)?);
        *self.current.write().unwrap() = certified;
        Ok(())
    }
}

impl ResolvesServerCert for CertResolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current.read().unwrap().clone())
    }
}

fn load_certified_key(
    key: impl AsRef<Path>,
    cert: impl AsRef<Path>,
) -> std::io::Result<CertifiedKey> {
    let key = PrivateKeyDer::from_pem_file(key).map_err(std::io::Error::other)?;

    let certs = CertificateDer::pem_file_iter(cert)
        .map_err(std::io::Error::other)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(std::io::Error::other)?;

    let provider = CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()));

    CertifiedKey::from_der(certs, key, &provider).map_err(std::io::Error::other)
}

pub fn rustls_server_config(key: impl AsRef<Path>, cert: impl AsRef<Path>) -> Arc<ServerConfig> {
    let resolver = CertResolver::load(key, cert).expect("bad certificate/key");
    rustls_server_config_with_resolver(resolver)
}

pub fn rustls_server_config_with_resolver(resolver: Arc<CertResolver>) -> Arc<ServerConfig> {
    let p = CryptoProvider::get_default().unwrap_or_else(|| {
        let provider = aws_lc_rs::default_provider();
        let _ = provider.install_default();
        CryptoProvider::get_default().expect("install crypto provider error")
    });

    let mut config = ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(DEFAULT_VERSIONS)
        .expect("initial server config error!")
        .with_no_client_auth()
        .with_cert_resolver(resolver);

    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    Arc::new(config)
}
