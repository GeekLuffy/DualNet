use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use serde::Serialize;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr, ToSocketAddrs};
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
    pub index: u32,
    pub ip: String,
    pub ipv6: Option<String>,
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

fn is_usable_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    // Skip fe80::/10 link-local
    (seg0 & 0xffc0) != 0xfe80
}

pub fn detect_interfaces() -> Vec<DetectedInterface> {
    let Ok(ifaces) = NetworkInterface::show() else {
        return Vec::new();
    };

    let mut by_name: HashMap<String, DetectedInterface> = HashMap::new();
    for iface in ifaces {
        let lower = iface.name.to_lowercase();
        let mut v4_addr: Option<String> = None;
        let mut v6_addr: Option<String> = None;

        for addr in iface.addr {
            match addr {
                Addr::V4(v4) => {
                    let ip = v4.ip;
                    if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() && v4_addr.is_none() {
                        v4_addr = Some(ip.to_string());
                    }
                }
                Addr::V6(v6) => {
                    if is_usable_ipv6(v6.ip) && v6_addr.is_none() {
                        v6_addr = Some(v6.ip.to_string());
                    }
                }
            }
        }

        if v4_addr.is_none() && v6_addr.is_none() {
            continue;
        }
        let primary_ip = v4_addr.unwrap_or_else(|| v6_addr.clone().unwrap_or_default());
        let is_virtual = VIRTUAL_KEYWORDS.iter().any(|k| lower.contains(k))
            || primary_ip.starts_with("198.18.");

        by_name
            .entry(iface.name.clone())
            .and_modify(|e| {
                if e.ipv6.is_none() {
                    e.ipv6 = v6_addr.clone();
                }
            })
            .or_insert(DetectedInterface {
                name: iface.name.clone(),
                index: iface.index,
                ip: primary_ip,
                ipv6: v6_addr,
                description: iface.name,
                is_virtual,
                recommended: !is_virtual,
            });
    }

    let mut out: Vec<DetectedInterface> = by_name.into_values().collect();
    out.sort_by(|a, b| {
        a.is_virtual
            .cmp(&b.is_virtual)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[cfg(target_os = "windows")]
pub fn bind_unicast_if_for_ip(sock: &Socket, local_ip: IpAddr) {
    use std::os::windows::io::AsRawSocket;
    #[link(name = "ws2_32")]
    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
    }
    if let IpAddr::V4(v4) = local_ip {
        let ip_s = v4.to_string();
        if let Ok(ifaces) = NetworkInterface::show() {
            for iface in ifaces {
                if iface.addr.iter().any(|a| matches!(a, Addr::V4(x) if x.ip.to_string() == ip_s)) {
                    let val = iface.index.to_be();
                    unsafe {
                        setsockopt(
                            sock.as_raw_socket() as usize,
                            0,  // IPPROTO_IP
                            31, // IP_UNICAST_IF
                            &val as *const u32 as *const u8,
                            4,
                        );
                    }
                    break;
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn bind_unicast_if_for_ip(_sock: &Socket, _local_ip: IpAddr) {}

pub fn bind_udp_bound(local_ip: IpAddr) -> std::io::Result<tokio::net::UdpSocket> {
    let domain = if local_ip.is_ipv4() { Domain::IPV4 } else { Domain::IPV6 };
    let sock = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_nonblocking(true)?;
    bind_unicast_if_for_ip(&sock, local_ip);
    sock.bind(&SocketAddr::new(local_ip, 0).into())?;
    tokio::net::UdpSocket::from_std(sock.into())
}

pub async fn connect_bound_tokio(local_ip: IpAddr, remote: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
    let domain = Domain::for_address(remote);
    let sock = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    sock.set_nonblocking(true)?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_keepalive(true);
    bind_unicast_if_for_ip(&sock, local_ip);
    sock.bind(&SocketAddr::new(local_ip, 0).into())?;

    let tokio_sock = tokio::net::TcpSocket::from_std_stream(sock.into());
    tokio::time::timeout(timeout, tokio_sock.connect(remote))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "connect timeout"))?
}

pub async fn test_interface_connectivity(ip_str: String) -> ProbeResult {
    let Ok(local_ip) = ip_str.parse::<IpAddr>() else {
        return ProbeResult {
            ok: false,
            ip: ip_str,
            latency_ms: None,
            jitter_ms: None,
            public_ip: None,
            error: Some("Invalid IP address".into()),
        };
    };

    let target: SocketAddr = match local_ip {
        IpAddr::V4(_) => "1.1.1.1:443".parse().unwrap(),
        IpAddr::V6(_) => "[2606:4700:4700::1111]:443".parse().unwrap(),
    };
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
    if local_ip.is_ipv4() {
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
