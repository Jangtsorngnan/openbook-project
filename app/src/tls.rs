use axum::{Router, extract::ConnectInfo};
use hyper::{body::Incoming, server::conn::http1, service::{Service, service_fn}};
use hyper_util::{rt::{TokioIo, TokioTimer}, service::TowerToHyperService};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use std::{env, io, net::{IpAddr, Ipv4Addr}, path::PathBuf, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};
use tokio_rustls::TlsAcceptor;

/// Only explicitly configured shared-library listeners may use native HTTPS.
/// CLI paths take precedence when supplied as a complete pair; never mix a
/// partial CLI pair with environment values or silently fall back to HTTP.
pub(crate) fn configured_acceptor(
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
    shared: bool,
    host: &str,
) -> Result<Option<TlsAcceptor>, String> {
    let (cert, key) = if cert.is_some() || key.is_some() {
        (cert, key)
    } else {
        (
            env::var_os("OBL_TLS_CERT").map(PathBuf::from),
            env::var_os("OBL_TLS_KEY").map(PathBuf::from),
        )
    };
    let (cert, key) = match (cert, key) {
        (None, None) => return Ok(None),
        (Some(cert), Some(key)) => (cert, key),
        _ => return Err("证书和私钥必须成对指定（--tls-cert / --tls-key，或 OBL_TLS_CERT / OBL_TLS_KEY）".into()),
    };
    if !shared {
        return Err("原生 HTTPS 仅支持显式只读局域网共享书库模式".into());
    }
    let ip = host.parse::<Ipv4Addr>().map_err(|_| "HTTPS 必须绑定实际局域网 IPv4 地址")?;
    if !ip.is_private() {
        return Err("HTTPS 必须绑定实际局域网私有 IPv4 地址".into());
    }

    let certs = CertificateDer::pem_file_iter(&cert)
        .map_err(|_| "无法读取证书 PEM")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "无法解析证书 PEM")?;
    let leaf = certs.first().ok_or("证书 PEM 为空")?;
    let parsed = rustls::server::ParsedCertificate::try_from(leaf)
        .map_err(|_| "服务器证书无效")?;
    // IP-only sharing deliberately does not support DNS aliases. Require the
    // bind address in the certificate SAN, not merely its common name.
    rustls::client::verify_server_name(&parsed, &ServerName::IpAddress(IpAddr::V4(ip).into()))
        .map_err(|_| format!("服务器证书必须包含绑定 IP {ip} 的 SAN"))?;
    let key = PrivateKeyDer::from_pem_file(&key).map_err(|_| "无法读取或解析私钥 PEM")?;
    let mut config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| "无法配置 TLS 协议")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|_| "服务器证书链或私钥无效，或两者不匹配")?;
    // The shared access guard requires an exact HTTP/1.1 Host header.
    // Do not negotiate HTTP/2, whose authority is represented differently.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Some(TlsAcceptor::from(Arc::new(config))))
}

/// Serve the existing router over real TLS, retaining the socket peer address
/// as ConnectInfo exactly as the ordinary axum::serve path does. No proxy or
/// forwarding header participates in connection authorization.
pub(crate) async fn serve(listener: TcpListener, router: Router, acceptor: TlsAcceptor) -> io::Result<()> {
    // Bound simultaneous handshakes/connections on low-memory LAN devices.
    let connections = Arc::new(Semaphore::new(64));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(connected) => connected,
            Err(error) => {
                tracing::warn!("TLS accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(permit) = connections.clone().try_acquire_owned() else { continue };
        let acceptor = acceptor.clone();
        let service = TowerToHyperService::new(router.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let stream = match timeout(Duration::from_secs(10), acceptor.accept(stream)).await {
                Ok(Ok(stream)) => stream,
                _ => return,
            };
            let service = service_fn(move |mut request: hyper::Request<Incoming>| {
                request.extensions_mut().insert(ConnectInfo(peer));
                service.call(request)
            });
            let connection = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15))
                .serve_connection(TokioIo::new(stream), service);
            if let Err(error) = connection.await {
                tracing::debug!("TLS HTTP connection ended: {error}");
            }
        });
    }
}
