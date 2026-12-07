use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use serde::Serialize;
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const VIRTUAL_KEYWORDS: &[&str] = &[
    "loopback",
    "net-merge",
    "nordlynx",
    "wintun",
    "wireguard",
    "vethernet",
    "wsl",
    "vmware",
    "virtualbox",
    "hyper-v",
    "tap-",
    "tun",
];

#[derive(Debug, Clone, Serialize)]
pub struct DetectedInterface {
    pub name: String,
    pub ip: String,
    pub description: String,
    pub is_virtual: bool,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeResult {
    pub ok: bool,
    pub ip: String,
    pub latency_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub public_ip: Option<String>,
    pub error: Option<String>,
}

pub fn detect_interfaces() -> Vec<DetectedInterface> {
    let Ok(ifaces) = NetworkInterface::show() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for iface in ifaces {
        for addr in iface.addr {
            if let Addr::V4(v4) = addr {
                let ip = v4.ip;
                if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
                    continue;
                }
                let ip_str = ip.to_string();
                let lower = iface.name.to_lowercase();
                let is_virtual = VIRTUAL_KEYWORDS.iter().any(|k| lower.contains(k))
                    || ip_str.starts_with("198.18.");
                out.push(DetectedInterface {
                    name: iface.name.clone(),
                    ip: ip_str,
                    description: iface.name.clone(),
                    is_virtual,
                    recommended: !is_virtual,
                });
            }
        }
    }

    out.sort_by(|a, b| {
        a.is_virtual
            .cmp(&b.is_virtual)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub async fn connect_bound_tokio(local_ip: Ipv4Addr, remote: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    sock.set_nonblocking(true)?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_keepalive(true);
    sock.bind(&SocketAddr::new(IpAddr::V4(local_ip), 0).into())?;

    let tokio_sock = tokio::net::TcpSocket::from_std_stream(sock.into());
    tokio::time::timeout(timeout, tokio_sock.connect(remote))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "connect timeout"))?
}

pub async fn test_interface_connectivity(ip_str: String) -> ProbeResult {
    let Ok(local_ip) = ip_str.parse::<Ipv4Addr>() else {
        return ProbeResult {
            ok: false,
            ip: ip_str,
            latency_ms: None,
            jitter_ms: None,
            public_ip: None,
            error: Some("Invalid IPv4 address".into()),
        };
    };

    let target: SocketAddr = "1.1.1.1:443".parse().unwrap();
    let mut rtts = Vec::new();
    let mut last_err = None;

    for _ in 0..3 {
        let t0 = Instant::now();
        match connect_bound_tokio(local_ip, target, Duration::from_secs(3)).await {
            Ok(_) => rtts.push(t0.elapsed().as_secs_f64() * 1000.0),
            Err(e) => last_err = Some(e.to_string()),
        }
    }

    if rtts.is_empty() {
        return ProbeResult {
            ok: false,
            ip: ip_str,
            latency_ms: None,
            jitter_ms: None,
            public_ip: None,
            error: last_err,
        };
    }

    let latency_ms = (rtts.iter().sum::<f64>() / rtts.len() as f64 * 10.0).round() / 10.0;
    let jitter_ms = if rtts.len() >= 2 {
        let diffs: f64 = rtts.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        (diffs / (rtts.len() - 1) as f64 * 10.0).round() / 10.0
    } else {
        0.0
    };

    let mut public_ip = None;
    if let Ok(addrs) = tokio::task::spawn_blocking(|| ("api.ipify.org", 80).to_socket_addrs()).await {
        if let Ok(mut iter) = addrs {
            if let Some(ipify_addr) = iter.find(|a| a.is_ipv4()) {
                if let Ok(mut stream) = connect_bound_tokio(local_ip, ipify_addr, Duration::from_secs(3)).await {
                    let req = b"GET / HTTP/1.1\r\nHost: api.ipify.org\r\nConnection: close\r\n\r\n";
                    if stream.write_all(req).await.is_ok() {
                        let mut buf = Vec::new();
                        let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut buf)).await;
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let body = String::from_utf8_lossy(&buf[pos + 4..]).trim().to_string();
                            if !body.is_empty() && body.len() <= 45 {
                                public_ip = Some(body);
                            }
                        }
                    }
                }
            }
        }
    }

    ProbeResult {
        ok: true,
        ip: ip_str,
        latency_ms: Some(latency_ms),
        jitter_ms: Some(jitter_ms),
        public_ip,
        error: None,
    }
}
