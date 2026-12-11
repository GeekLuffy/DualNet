//! System-wide Wintun Layer-3 TUN mode (Windows).

use crate::proxy::ServerCore;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

pub(crate) fn should_bypass_tun(addr: SocketAddr) -> bool {
    let ip = addr.ip();
    if ip.is_loopback() || ip.is_multicast() || ip.is_unspecified() {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            v4.is_broadcast()
                || v4.is_link_local()
                || v4.is_private()
                || (v4.octets()[0] == 198 && (v4.octets()[1] & 0xfe) == 18)
        }
        IpAddr::V6(v6) => {
            let s0 = v6.segments()[0];
            (s0 & 0xffc0) == 0xfe80 || (s0 & 0xfe00) == 0xfc00
        }
    }
}

fn read_dns_name(pkt: &[u8], mut off: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end_off = None;
    let mut jumps = 0;
    while off < pkt.len() {
        let len = pkt[off];
        if len == 0 {
            if end_off.is_none() {
                end_off = Some(off + 1);
            }
            return Some((labels.join("."), end_off.unwrap()));
        }
        if (len & 0xC0) == 0xC0 {
            if off + 1 >= pkt.len() || jumps >= 16 {
                return None;
            }
            if end_off.is_none() {
                end_off = Some(off + 2);
            }
            let ptr = (((len & 0x3F) as usize) << 8) | (pkt[off + 1] as usize);
            off = ptr;
            jumps += 1;
            continue;
        }
        let l = len as usize;
        off += 1;
        if off + l > pkt.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&pkt[off..off + l]).into_owned());
        off += l;
    }
    None
}

pub(crate) fn parse_dns_response_ips(pkt: &[u8]) -> Option<(String, Vec<IpAddr>)> {
    if pkt.len() < 12 || (pkt[2] & 0x80) == 0 {
        return None;
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]);
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]);
    if qdcount == 0 || ancount == 0 {
        return None;
    }
    let (qname, mut off) = read_dns_name(pkt, 12)?;
    if off + 4 > pkt.len() {
        return None;
    }
    off += 4; // QTYPE + QCLASS
    for _ in 1..qdcount {
        let (_, next_off) = read_dns_name(pkt, off)?;
        if next_off + 4 > pkt.len() {
            return None;
        }
        off = next_off + 4;
    }

    let mut ips = Vec::new();
    for _ in 0..ancount {
        if off >= pkt.len() {
            break;
        }
        let (_, next_off) = read_dns_name(pkt, off)?;
        off = next_off;
        if off + 10 > pkt.len() {
            break;
        }
        let rtype = u16::from_be_bytes([pkt[off], pkt[off + 1]]);
        let rdlen = u16::from_be_bytes([pkt[off + 8], pkt[off + 9]]) as usize;
        off += 10;
        if off + rdlen > pkt.len() {
            break;
        }
        if rtype == 1 && rdlen == 4 {
            ips.push(IpAddr::V4(Ipv4Addr::new(
                pkt[off],
                pkt[off + 1],
                pkt[off + 2],
                pkt[off + 3],
            )));
        } else if rtype == 28 && rdlen == 16 {
            let b: [u8; 16] = pkt[off..off + 16].try_into().ok()?;
            ips.push(IpAddr::V6(Ipv6Addr::from(b)));
        }
        off += rdlen;
    }
    if qname.is_empty() || ips.is_empty() {
        None
    } else {
        Some((qname, ips))
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::net::bind_udp_bound;
    use futures_util::{SinkExt, StreamExt};
    use netstack_smoltcp::StackBuilder;
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::net::SocketAddr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::sync::mpsc;

    const WINTUN_DLL: &[u8] = include_bytes!("../bin/wintun.dll");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ADAPTER_NAME: &str = "DualNet";

    pub fn is_elevated() -> bool {
        #[link(name = "advapi32")]
        extern "system" {
            fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32;
            fn GetTokenInformation(
                token: isize,
                class: u32,
                info: *mut u32,
                len: u32,
                ret_len: *mut u32,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn CloseHandle(h: isize) -> i32;
        }
        let mut token: isize = 0;
        if unsafe { OpenProcessToken(GetCurrentProcess(), 0x0008, &mut token) } == 0 {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut ret_len: u32 = 0;
        let ok = unsafe { GetTokenInformation(token, 20, &mut elevated, 4, &mut ret_len) };
        unsafe { CloseHandle(token) };
        ok != 0 && elevated != 0
    }

    pub fn relaunch_as_admin(args: &str) -> Result<(), String> {
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let to_wide = |s: &OsStr| -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() };
        let op = to_wide(OsStr::new("runas"));
        let file = to_wide(exe.as_os_str());
        let params = to_wide(OsStr::new(args));
        let rc = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 1) };
        if rc > 32 {
            Ok(())
        } else {
            Err("Administrator UAC prompt was cancelled.".into())
        }
    }

    fn run_netsh(args: &[&str]) -> Result<(), String> {
        let out = Command::new("netsh")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("netsh failed: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Err(if err.is_empty() { stdout } else { err });
        }
        Ok(())
    }

    fn cleanup_routes(if_idx: u32) {
        let idx_s = if_idx.to_string();
        let _ = Command::new("route")
            .args(["delete", "0.0.0.0", "mask", "128.0.0.0", "if", &idx_s])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = Command::new("route")
            .args(["delete", "128.0.0.0", "mask", "128.0.0.0", "if", &idx_s])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = run_netsh(&["interface", "ipv6", "delete", "route", "::/1", &idx_s]);
        let _ = run_netsh(&["interface", "ipv6", "delete", "route", "8000::/1", &idx_s]);
    }

    pub struct TunHandle {
        session: Arc<wintun::Session>,
        _adapter: Arc<wintun::Adapter>,
        if_idx: u32,
    }

    impl Drop for TunHandle {
        fn drop(&mut self) {
            cleanup_routes(self.if_idx);
            let _ = self.session.shutdown();
        }
    }

    pub fn cleanup_orphan_routes() {
        if !is_elevated() {
            return;
        }
        let dll_path = std::env::temp_dir().join("dualnet_wintun.dll");
        if !dll_path.exists() {
            return;
        }
        if let Ok(wintun) = unsafe { wintun::load_from_path(&dll_path) } {
            if let Ok(adapter) = wintun::Adapter::open(&wintun, ADAPTER_NAME) {
                if let Ok(if_idx) = adapter.get_adapter_index() {
                    cleanup_routes(if_idx);
                }
            }
        }
    }

    pub fn start_tun(core: Arc<ServerCore>) -> Result<TunHandle, String> {
        let dll_path = std::env::temp_dir().join("dualnet_wintun.dll");
        let need_write = std::fs::metadata(&dll_path)
            .map(|m| m.len() != WINTUN_DLL.len() as u64)
            .unwrap_or(true);
        if need_write {
            std::fs::write(&dll_path, WINTUN_DLL)
                .map_err(|e| format!("Failed to write wintun.dll: {e}"))?;
        }

        let wintun = unsafe { wintun::load_from_path(&dll_path) }
            .map_err(|e| format!("Failed to load wintun.dll: {e}"))?;

        let adapter = wintun::Adapter::open(&wintun, ADAPTER_NAME)
            .or_else(|_| wintun::Adapter::create(&wintun, ADAPTER_NAME, "DualNet TUN", None))
            .map_err(|_| {
                "System-Wide TUN mode requires Administrator privileges. Run DualNet as Administrator or use Proxy mode.".to_string()
            })?;

        let if_idx = adapter
            .get_adapter_index()
            .map_err(|e| format!("Failed to get Wintun adapter index: {e}"))?;

        run_netsh(&[
            "interface", "ip", "set", "address",
            &format!("name={ADAPTER_NAME}"),
            "static", "198.18.0.1", "255.255.255.0",
        ])?;
        let dns_list = core.dns_servers.lock().unwrap().clone();
        let primary_dns = dns_list.first().map(String::as_str).unwrap_or("1.1.1.1");
        let _ = run_netsh(&[
            "interface", "ip", "set", "dns",
            &format!("name={ADAPTER_NAME}"),
            "static", primary_dns,
        ]);
        if let Some(sec_dns) = dns_list.get(1) {
            let _ = run_netsh(&[
                "interface", "ip", "add", "dns",
                &format!("name={ADAPTER_NAME}"),
                sec_dns, "index=2",
            ]);
        }

        const TUN_RING_BYTES: u32 = 0x0040_0000; // 4 MB ring (saves 60 MB vs MAX_RING_CAPACITY)
        let mut session_res = adapter.start_session(TUN_RING_BYTES);
        for _ in 0..4 {
            if session_res.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
            session_res = adapter.start_session(TUN_RING_BYTES);
        }
        let session = Arc::new(match session_res {
            Ok(s) => s,
            Err(_) => {
                drop(adapter);
                return Err("Failed to start Wintun session (previous session still closing, or another DualNet instance is running in tray).".into());
            }
        });

        // Add split default routes (0.0.0.0/1 and 128.0.0.0/1) via the DualNet adapter
        let idx_s = if_idx.to_string();
        cleanup_routes(if_idx);
        let r1 = Command::new("route")
            .args(["add", "0.0.0.0", "mask", "128.0.0.0", "198.18.0.2", "metric", "5", "if", &idx_s])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let r2 = Command::new("route")
            .args(["add", "128.0.0.0", "mask", "128.0.0.0", "198.18.0.2", "metric", "5", "if", &idx_s])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if r1.map(|o| !o.status.success()).unwrap_or(true)
            || r2.map(|o| !o.status.success()).unwrap_or(true)
        {
            cleanup_routes(if_idx);
            let _ = session.shutdown();
            return Err("Failed to configure system routes (Administrator required).".into());
        }

        // IPv6 TUN leak guard: capture ::/1 and 8000::/1 when any system adapter has IPv6
        let guard_ipv6 = core.has_ipv6_uplink()
            || crate::net::detect_interfaces().iter().any(|i| i.ipv6.is_some());
        if guard_ipv6 {
            let _ = run_netsh(&[
                "interface", "ipv6", "set", "address",
                &format!("interface={idx_s}"),
                "fd00:198:18::1/64",
            ]);
            let _ = run_netsh(&[
                "interface", "ipv6", "add", "route",
                "::/1", &idx_s, "fd00:198:18::2", "metric=5",
            ]);
            let _ = run_netsh(&[
                "interface", "ipv6", "add", "route",
                "8000::/1", &idx_s, "fd00:198:18::2", "metric=5",
            ]);
        }

        let (pkt_tx, mut pkt_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let rx_sess = session.clone();
        std::thread::spawn(move || {
            while let Ok(pkt) = rx_sess.receive_blocking() {
                if pkt_tx.send(pkt.bytes().to_vec()).is_err() {
                    break;
                }
            }
        });

        let (stack, runner, udp_socket, tcp_listener) = StackBuilder::default()
            .enable_tcp(true)
            .enable_udp(true)
            .mtu(1500)
            .tcp_recv_buffer_size(512 * 1024)
            .tcp_send_buffer_size(512 * 1024)
            .build()
            .map_err(|e| format!("Failed to build smoltcp stack: {e}"))?;

        let (mut stack_sink, mut stack_stream) = stack.split();

        if let Some(runner) = runner {
            let r_core = core.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = r_core.shutdown.notified() => {}
                    res = runner => {
                        if let Err(e) = res {
                            r_core.record_event("warn", format!("TUN TCP runner error: {e}"));
                        }
                    }
                }
            });
        }

        // Wintun -> smoltcp stack
        let in_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = in_core.shutdown.notified() => break,
                    pkt = pkt_rx.recv() => {
                        let Some(pkt) = pkt else { break; };
                        if stack_sink.send(pkt).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        // smoltcp stack -> Wintun
        let out_core = core.clone();
        let tx_sess = session.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = out_core.shutdown.notified() => break,
                    item = stack_stream.next() => {
                        let Some(Ok(pkt)) = item else { break; };
                        let Ok(len) = u16::try_from(pkt.len()) else { continue; };
                        if let Ok(mut wp) = tx_sess.allocate_send_packet(len) {
                            wp.bytes_mut().copy_from_slice(&pkt);
                            tx_sess.send_packet(wp);
                        }
                    }
                }
            }
        });

        core.record_event("info", format!("System-Wide TUN (smoltcp 512KB window) active on {ADAPTER_NAME} (198.18.0.1, if {if_idx})"));

        if let Some(mut tcp_listener) = tcp_listener {
            let tcp_core = core.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = tcp_core.shutdown.notified() => break,
                        stream = tcp_listener.next() => {
                            let Some((tcp, local_addr, peer)) = stream else { break; };
                            if should_bypass_tun(peer) || (peer.is_ipv6() && !tcp_core.has_ipv6_uplink()) {
                                continue;
                            }
                            let src_port = local_addr.port();
                            let c = tcp_core.clone();
                            tokio::spawn(async move {
                                let app_name = crate::net::lookup_process_for_tcp_port(src_port);
                                let domain = c.lookup_dns_host(&peer.ip());
                                let rule_key = domain
                                    .as_deref()
                                    .map(|d| d.to_string())
                                    .unwrap_or_else(|| peer.ip().to_string());
                                let host_disp = domain.unwrap_or_else(|| peer.ip().to_string());
                                let live_host = crate::proxy::format_live_host(
                                    app_name.as_deref(),
                                    &host_disp,
                                    peer.port(),
                                );
                                if let Some((remote, iface)) = c
                                    .open_balanced_connection_with_app(&[peer], Some(&rule_key), app_name.as_deref())
                                    .await
                                {
                                    c.pipe_bidirectional_for(tcp, remote, iface, &live_host).await;
                                }
                            });
                        }
                    }
                }
            });
        }

        if let Some(udp_socket) = udp_socket {
            let (mut udp_rx, mut udp_tx) = udp_socket.split();
            let (udp_out_tx, mut udp_out_rx) = mpsc::channel::<(Vec<u8>, SocketAddr, SocketAddr)>(1024);
            let out_u_core = core.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = out_u_core.shutdown.notified() => break,
                        msg = udp_out_rx.recv() => {
                            let Some(msg) = msg else { break; };
                            if udp_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });

            let udp_core = core.clone();
            tokio::spawn(async move {
                let mut sessions: HashMap<(SocketAddr, SocketAddr), mpsc::Sender<Vec<u8>>> = HashMap::new();
                let (closed_tx, mut closed_rx) = mpsc::unbounded_channel::<(SocketAddr, SocketAddr)>();
                loop {
                    tokio::select! {
                        _ = udp_core.shutdown.notified() => break,
                        Some(key) = closed_rx.recv() => {
                            sessions.remove(&key);
                        }
                        pkt = udp_rx.next() => {
                            let Some((data, local, peer)) = pkt else { break; };
                            if should_bypass_tun(peer) || (peer.is_ipv6() && !udp_core.has_ipv6_uplink()) {
                                continue;
                            }
                            let key = (local, peer);
                            if let Some(tx) = sessions.get(&key) {
                                if tx.try_send(data.clone()).is_ok() {
                                    continue;
                                }
                                sessions.remove(&key);
                            }
                            let (sess_tx, sess_rx) = mpsc::channel::<Vec<u8>>(128);
                            sessions.insert(key, sess_tx);
                            let c = udp_core.clone();
                            let out_tx = udp_out_tx.clone();
                            let cl_tx = closed_tx.clone();
                            tokio::spawn(async move {
                                handle_tun_udp_session(local, peer, data, sess_rx, out_tx, cl_tx, &c).await;
                            });
                        }
                    }
                }
            });
        }

        Ok(TunHandle {
            session,
            _adapter: adapter,
            if_idx,
        })
    }

    async fn handle_tun_udp_session(
        local: SocketAddr,
        peer: SocketAddr,
        first_pkt: Vec<u8>,
        mut rx: mpsc::Receiver<Vec<u8>>,
        udp_out_tx: mpsc::Sender<(Vec<u8>, SocketAddr, SocketAddr)>,
        closed_tx: mpsc::UnboundedSender<(SocketAddr, SocketAddr)>,
        core: &Arc<ServerCore>,
    ) {
        let app_name = crate::net::lookup_process_for_udp_port(local.port());
        let domain = core.lookup_dns_host(&peer.ip());
        let rule_key = domain
            .as_deref()
            .map(|d| d.to_string())
            .unwrap_or_else(|| peer.ip().to_string());
        let host_disp = domain.unwrap_or_else(|| peer.ip().to_string());
        let live_host = format!(
            "udp:{}",
            crate::proxy::format_live_host(app_name.as_deref(), &host_disp, peer.port())
        );

        let mut order = core.next_interface_order_for(Some(&rule_key));
        if let Some(rule) = core.find_matching_rule(&[app_name.as_deref().unwrap_or(""), &rule_key]) {
            if !core.apply_rule_order(&mut order, rule) {
                let _ = closed_tx.send((local, peer));
                return;
            }
        }
        let Some(iface) = order
            .into_iter()
            .find(|i| i.bind_addr_for(peer).is_some())
        else {
            let _ = closed_tx.send((local, peer));
            return;
        };
        let Some(local_ip) = iface.bind_addr_for(peer) else {
            let _ = closed_tx.send((local, peer));
            return;
        };
        let Ok(sock) = bind_udp_bound(local_ip) else {
            iface.failures.fetch_add(1, Ordering::Relaxed);
            let _ = closed_tx.send((local, peer));
            return;
        };
        if sock.connect(peer).await.is_err() {
            iface.failures.fetch_add(1, Ordering::Relaxed);
            let _ = closed_tx.send((local, peer));
            return;
        }
        iface.active_conns.fetch_add(1, Ordering::Relaxed);
        iface.total_conns.fetch_add(1, Ordering::Relaxed);
        let (conn_id, conn_rx, conn_tx) = core.insert_live_conn(&live_host, &iface.label);

        if sock.send(&first_pkt).await.is_ok() {
            let n = first_pkt.len() as u64;
            iface.tx_bytes.fetch_add(n, Ordering::Relaxed);
            conn_tx.fetch_add(n, Ordering::Relaxed);
        } else {
            iface.failures.fetch_add(1, Ordering::Relaxed);
            core.remove_live_conn(conn_id);
            iface.active_conns.fetch_sub(1, Ordering::Relaxed);
            let _ = closed_tx.send((local, peer));
            return;
        }

        let mut dn_buf = vec![0u8; 16_384];
        loop {
            tokio::select! {
                _ = core.reset_notify.notified() => break,
                _ = core.shutdown.notified() => break,
                res = tokio::time::timeout(Duration::from_secs(60), rx.recv()) => {
                    match res {
                        Ok(Some(pkt)) => {
                            if sock.send(&pkt).await.is_ok() {
                                let n = pkt.len() as u64;
                                iface.tx_bytes.fetch_add(n, Ordering::Relaxed);
                                conn_tx.fetch_add(n, Ordering::Relaxed);
                            } else {
                                iface.failures.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                res = sock.recv(&mut dn_buf) => {
                    match res {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if peer.port() == 53 {
                                if let Some((qname, ips)) = parse_dns_response_ips(&dn_buf[..n]) {
                                    core.record_dns_mappings(&qname, &ips);
                                }
                            }
                            if udp_out_tx.send((dn_buf[..n].to_vec(), peer, local)).await.is_err() {
                                break;
                            }
                            iface.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                            conn_rx.fetch_add(n as u64, Ordering::Relaxed);
                        }
                    }
                }
            }
        }
        core.remove_live_conn(conn_id);
        iface.active_conns.fetch_sub(1, Ordering::Relaxed);
        let _ = closed_tx.send((local, peer));
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;
    pub struct TunHandle;
    pub fn is_elevated() -> bool { false }
    pub fn relaunch_as_admin(_args: &str) -> Result<(), String> {
        Err("UAC elevation is Windows-only.".into())
    }
    pub fn cleanup_orphan_routes() {}
    pub fn start_tun(_core: Arc<ServerCore>) -> Result<TunHandle, String> {
        Err("System-Wide Wintun TUN mode is currently Windows-only.".into())
    }
}

pub use imp::{cleanup_orphan_routes, is_elevated, relaunch_as_admin, start_tun, TunHandle};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_bypass_tun_handles_rfc1918_and_public() {
        assert!(should_bypass_tun("192.168.1.1:80".parse().unwrap()));
        assert!(should_bypass_tun("10.0.0.5:445".parse().unwrap()));
        assert!(should_bypass_tun("172.16.4.2:8080".parse().unwrap()));
        assert!(should_bypass_tun("127.0.0.1:1080".parse().unwrap()));
        assert!(should_bypass_tun("198.18.0.1:53".parse().unwrap()));
        assert!(should_bypass_tun("[fd00:198:18::1]:53".parse().unwrap()));
        assert!(!should_bypass_tun("1.1.1.1:443".parse().unwrap()));
        assert!(!should_bypass_tun("[2606:4700:4700::1111]:443".parse().unwrap()));
    }

    #[test]
    fn parse_dns_response_ips_extracts_a_record() {
        // Minimal DNS response for "example.com" -> A 93.184.216.34
        let pkt: Vec<u8> = vec![
            0x12, 0x34, // ID
            0x81, 0x80, // Flags: response
            0x00, 0x01, // QDCOUNT = 1
            0x00, 0x01, // ANCOUNT = 1
            0x00, 0x00, 0x00, 0x00,
            7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 3, b'c', b'o', b'm', 0,
            0x00, 0x01, 0x00, 0x01, // QTYPE A, QCLASS IN
            0xC0, 0x0C, // Pointer to QNAME
            0x00, 0x01, 0x00, 0x01, // TYPE A, CLASS IN
            0x00, 0x00, 0x00, 0x3C, // TTL 60
            0x00, 0x04, // RDLEN 4
            93, 184, 216, 34, // RDATA
        ];
        let (name, ips) = parse_dns_response_ips(&pkt).expect("valid dns");
        assert_eq!(name, "example.com");
        assert_eq!(ips, vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]);
    }

    #[test]
    fn parse_dns_response_ips_handles_aaaa_and_malformed() {
        assert!(should_bypass_tun("[fe80::1]:5353".parse().unwrap()));
        assert!(parse_dns_response_ips(&[0u8; 4]).is_none());
        // Query packet (QR = 0) should return None
        let mut query = vec![0u8; 24];
        query[5] = 1;
        assert!(parse_dns_response_ips(&query).is_none());

        // Minimal AAAA response for "v6.test" -> 2606:4700:4700::1111
        let mut pkt = vec![
            0xab, 0xcd, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            2, b'v', b'6', 4, b't', b'e', b's', b't', 0,
            0x00, 0x1c, 0x00, 0x01,
            0xC0, 0x0C, 0x00, 0x1C, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3C, 0x00, 0x10,
        ];
        pkt.extend_from_slice(&"2606:4700:4700::1111".parse::<Ipv6Addr>().unwrap().octets());
        let (name, ips) = parse_dns_response_ips(&pkt).expect("valid aaaa");
        assert_eq!(name, "v6.test");
        assert_eq!(ips, vec![IpAddr::V6("2606:4700:4700::1111".parse().unwrap())]);
    }
}
