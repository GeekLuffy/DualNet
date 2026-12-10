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
        if lower == "dualnet" || primary_ip.starts_with("198.18.") {
            continue;
        }
        let is_virtual = VIRTUAL_KEYWORDS.iter().any(|k| lower.contains(k));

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
static IFACE_IDX_CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<IpAddr, u32>>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
fn refresh_iface_idx_cache() -> HashMap<IpAddr, u32> {
    let mut map = HashMap::new();
    if let Ok(ifaces) = NetworkInterface::show() {
        for iface in ifaces {
            for addr in iface.addr {
                map.insert(addr.ip(), iface.index);
            }
        }
    }
    let lock = IFACE_IDX_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    *lock.lock().unwrap() = map.clone();
    map
}

#[cfg(target_os = "windows")]
pub fn bind_unicast_if_for_ip(sock: &Socket, local_ip: IpAddr) {
    use std::os::windows::io::AsRawSocket;
    #[link(name = "ws2_32")]
    extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
    }
    let cached = IFACE_IDX_CACHE
        .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .get(&local_ip)
        .copied();
    let if_idx = cached.or_else(|| refresh_iface_idx_cache().get(&local_ip).copied());
    let Some(idx) = if_idx else {
        return;
    };
    match local_ip {
        IpAddr::V4(_) => {
            let val = idx.to_be();
            unsafe {
                setsockopt(
                    sock.as_raw_socket() as usize,
                    0,  // IPPROTO_IP
                    31, // IP_UNICAST_IF (network byte order)
                    &val as *const u32 as *const u8,
                    4,
                );
            }
        }
        IpAddr::V6(_) => {
            let val = idx;
            unsafe {
                setsockopt(
                    sock.as_raw_socket() as usize,
                    41, // IPPROTO_IPV6
                    31, // IPV6_UNICAST_IF (host byte order)
                    &val as *const u32 as *const u8,
                    4,
                );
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

#[derive(Debug, Clone, Serialize)]
pub struct LinkSpeedSample {
    pub label: String,
    pub ip: String,
    pub mbps: f64,
    pub mb_downloaded: f64,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeedTestResult {
    pub total_mbps: f64,
    pub duration_sec: f64,
    pub links: Vec<LinkSpeedSample>,
}

pub async fn run_combined_speed_test(interfaces: Vec<(String, String)>) -> SpeedTestResult {
    let t_start = Instant::now();
    let target_opt = tokio::task::spawn_blocking(|| {
        ("speed.cloudflare.com", 80)
            .to_socket_addrs()
            .ok()?
            .find(|a| a.is_ipv4())
    })
    .await
    .ok()
    .flatten();

    let Some(target) = target_opt else {
        let links = interfaces
            .into_iter()
            .map(|(label, ip)| LinkSpeedSample {
                label,
                ip,
                mbps: 0.0,
                mb_downloaded: 0.0,
                ok: false,
                error: Some("DNS lookup failed for speed.cloudflare.com".into()),
            })
            .collect();
        return SpeedTestResult {
            total_mbps: 0.0,
            duration_sec: 0.0,
            links,
        };
    };

    let mut handles = Vec::with_capacity(interfaces.len());
    for (label, ip_str) in interfaces {
        handles.push(tokio::spawn(async move {
            let Ok(local_ip) = ip_str.parse::<IpAddr>() else {
                return LinkSpeedSample {
                    label,
                    ip: ip_str,
                    mbps: 0.0,
                    mb_downloaded: 0.0,
                    ok: false,
                    error: Some("Invalid IP".into()),
                };
            };
            let t0 = Instant::now();
            let Ok(mut stream) = connect_bound_tokio(local_ip, target, Duration::from_secs(3)).await else {
                return LinkSpeedSample {
                    label,
                    ip: ip_str,
                    mbps: 0.0,
                    mb_downloaded: 0.0,
                    ok: false,
                    error: Some("Connect failed".into()),
                };
            };
            let req = b"GET /__down?bytes=30000000 HTTP/1.1\r\nHost: speed.cloudflare.com\r\nConnection: close\r\n\r\n";
            if stream.write_all(req).await.is_err() {
                return LinkSpeedSample {
                    label,
                    ip: ip_str,
                    mbps: 0.0,
                    mb_downloaded: 0.0,
                    ok: false,
                    error: Some("Write failed".into()),
                };
            }
            let mut total_bytes: u64 = 0;
            let mut buf = vec![0u8; 131_072];
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem.is_zero() {
                    break;
                }
                match tokio::time::timeout(rem, stream.read(&mut buf)).await {
                    Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                    Ok(Ok(n)) => total_bytes += n as u64,
                }
            }
            let secs = t0.elapsed().as_secs_f64().max(0.1);
            let mbps = ((total_bytes as f64 * 8.0) / (secs * 1_000_000.0) * 100.0).round() / 100.0;
            let mb = (total_bytes as f64 / 1_048_576.0 * 100.0).round() / 100.0;
            LinkSpeedSample {
                label,
                ip: ip_str,
                mbps,
                mb_downloaded: mb,
                ok: total_bytes > 0,
                error: if total_bytes == 0 { Some("No data received".into()) } else { None },
            }
        }));
    }

    let mut links = Vec::new();
    for h in handles {
        if let Ok(sample) = h.await {
            links.push(sample);
        }
    }
    let total_mbps = (links.iter().map(|l| l.mbps).sum::<f64>() * 100.0).round() / 100.0;
    let duration_sec = (t_start.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    SpeedTestResult {
        total_mbps,
        duration_sec,
        links,
    }
}

#[cfg(target_os = "windows")]
mod proc_lookup {
    #[repr(C)]
    struct MibTcpRowOwnerPid {
        state: u32,
        local_addr: u32,
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        owning_pid: u32,
    }

    #[repr(C)]
    struct MibUdpRowOwnerPid {
        local_addr: u32,
        local_port: u32,
        owning_pid: u32,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(
            p_tcp_table: *mut u8,
            pdw_size: *mut u32,
            b_order: i32,
            ul_af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
        fn GetExtendedUdpTable(
            p_udp_table: *mut u8,
            pdw_size: *mut u32,
            b_order: i32,
            ul_af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(desired_access: u32, inherit: i32, pid: u32) -> isize;
        fn QueryFullProcessImageNameW(
            process: isize,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }

    fn pid_to_exe_name(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle == 0 {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
        unsafe { CloseHandle(handle) };
        if ok == 0 || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().map(|s| s.to_ascii_lowercase())
    }

    pub fn lookup_tcp(local_port: u16) -> Option<String> {
        const AF_INET: u32 = 2;
        const TCP_TABLE_OWNER_PID_ALL: u32 = 5;
        let mut size: u32 = 0;
        unsafe { GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) };
        if size < 4 {
            return None;
        }
        let mut buf = vec![0u8; size as usize + 64];
        size = buf.len() as u32;
        let rc = unsafe { GetExtendedTcpTable(buf.as_mut_ptr(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) };
        if rc != 0 {
            return None;
        }
        let count = u32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
        let row_sz = std::mem::size_of::<MibTcpRowOwnerPid>();
        for i in 0..count {
            let off = 4 + i * row_sz;
            if off + row_sz > buf.len() {
                break;
            }
            let row = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const MibTcpRowOwnerPid) };
            let port = u16::from_be(row.local_port as u16);
            if port == local_port {
                return pid_to_exe_name(row.owning_pid);
            }
        }
        None
    }

    pub fn lookup_udp(local_port: u16) -> Option<String> {
        const AF_INET: u32 = 2;
        const UDP_TABLE_OWNER_PID: u32 = 1;
        let mut size: u32 = 0;
        unsafe { GetExtendedUdpTable(std::ptr::null_mut(), &mut size, 0, AF_INET, UDP_TABLE_OWNER_PID, 0) };
        if size < 4 {
            return None;
        }
        let mut buf = vec![0u8; size as usize + 64];
        size = buf.len() as u32;
        let rc = unsafe { GetExtendedUdpTable(buf.as_mut_ptr(), &mut size, 0, AF_INET, UDP_TABLE_OWNER_PID, 0) };
        if rc != 0 {
            return None;
        }
        let count = u32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
        let row_sz = std::mem::size_of::<MibUdpRowOwnerPid>();
        for i in 0..count {
            let off = 4 + i * row_sz;
            if off + row_sz > buf.len() {
                break;
            }
            let row = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const MibUdpRowOwnerPid) };
            let port = u16::from_be(row.local_port as u16);
            if port == local_port {
                return pid_to_exe_name(row.owning_pid);
            }
        }
        None
    }
}

#[cfg(target_os = "windows")]
pub use proc_lookup::{lookup_tcp as lookup_process_for_tcp_port, lookup_udp as lookup_process_for_udp_port};

#[cfg(not(target_os = "windows"))]
pub fn lookup_process_for_tcp_port(_local_port: u16) -> Option<String> {
    None
}

#[cfg(not(target_os = "windows"))]
pub fn lookup_process_for_udp_port(_local_port: u16) -> Option<String> {
    None
}
