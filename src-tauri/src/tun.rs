//! System-wide Wintun Layer-3 TUN mode (Windows).

use crate::proxy::ServerCore;
use std::sync::Arc;

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::net::bind_udp_bound;
    use ipstack::{IpStack, IpStackConfig, IpStackStream};
    use std::collections::VecDeque;
    use std::io;
    use std::net::SocketAddr;
    use std::os::windows::process::CommandExt;
    use std::pin::Pin;
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
    use tokio::sync::mpsc;

    const WINTUN_DLL: &[u8] = include_bytes!("../bin/wintun.dll");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ADAPTER_NAME: &str = "DualNet";

    struct WintunDevice {
        rx: mpsc::UnboundedReceiver<Vec<u8>>,
        pending: VecDeque<u8>,
        session: Arc<wintun::Session>,
    }

    impl AsyncRead for WintunDevice {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.pending.is_empty() {
                match self.rx.poll_recv(cx) {
                    Poll::Ready(Some(pkt)) => self.pending.extend(pkt),
                    Poll::Ready(None) => return Poll::Ready(Ok(())),
                    Poll::Pending => return Poll::Pending,
                }
            }
            let take = buf.remaining().min(self.pending.len());
            let mut tmp = vec![0u8; take];
            for b in tmp.iter_mut() {
                *b = self.pending.pop_front().unwrap();
            }
            buf.put_slice(&tmp);
            Poll::Ready(Ok(()))
        }
    }

    impl AsyncWrite for WintunDevice {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            let Ok(len) = u16::try_from(buf.len()) else {
                return Poll::Ready(Err(io::Error::new(io::ErrorKind::InvalidInput, "packet too large")));
            };
            match self.session.allocate_send_packet(len) {
                Ok(mut pkt) => {
                    pkt.bytes_mut().copy_from_slice(buf);
                    self.session.send_packet(pkt);
                    Poll::Ready(Ok(buf.len()))
                }
                Err(e) => Poll::Ready(Err(io::Error::new(io::ErrorKind::Other, format!("{e:?}")))),
            }
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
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
        let _ = run_netsh(&[
            "interface", "ip", "set", "dns",
            &format!("name={ADAPTER_NAME}"),
            "static", "1.1.1.1",
        ]);

        let session = Arc::new(
            adapter
                .start_session(wintun::MAX_RING_CAPACITY)
                .map_err(|e| format!("Failed to start Wintun session: {e}"))?,
        );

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

        let (pkt_tx, pkt_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let rx_sess = session.clone();
        std::thread::spawn(move || {
            while let Ok(pkt) = rx_sess.receive_blocking() {
                if pkt_tx.send(pkt.bytes().to_vec()).is_err() {
                    break;
                }
            }
        });

        let device = WintunDevice {
            rx: pkt_rx,
            pending: VecDeque::new(),
            session: session.clone(),
        };

        let mut cfg = IpStackConfig::default();
        let _ = cfg.mtu(1500);
        cfg.udp_timeout(Duration::from_secs(60));
        let mut ip_stack = IpStack::new(cfg, device);

        core.record_event("info", format!("System-Wide TUN active on {ADAPTER_NAME} (198.18.0.1, if {if_idx})"));

        let tun_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tun_core.shutdown.notified() => break,
                    res = ip_stack.accept() => {
                        let Ok(stream) = res else { break; };
                        let c = tun_core.clone();
                        match stream {
                            IpStackStream::Tcp(tcp) => {
                                let peer = tcp.peer_addr();
                                tokio::spawn(async move {
                                    if let Some((remote, iface)) = c.open_balanced_connection(&[peer]).await {
                                        c.pipe_bidirectional(tcp, remote, iface).await;
                                    }
                                });
                            }
                            IpStackStream::Udp(mut udp) => {
                                let peer = udp.peer_addr();
                                tokio::spawn(async move {
                                    handle_tun_udp(&mut udp, peer, &c).await;
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        Ok(TunHandle {
            session,
            _adapter: adapter,
            if_idx,
        })
    }

    async fn handle_tun_udp(
        udp: &mut ipstack::IpStackUdpStream,
        peer: SocketAddr,
        core: &Arc<ServerCore>,
    ) {
        let Some(iface) = core
            .next_interface_order()
            .into_iter()
            .find(|i| i.bind_addr_for(peer).is_some())
        else {
            return;
        };
        let Some(local_ip) = iface.bind_addr_for(peer) else {
            return;
        };
        let Ok(sock) = bind_udp_bound(local_ip) else {
            iface.failures.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if sock.connect(peer).await.is_err() {
            iface.failures.fetch_add(1, Ordering::Relaxed);
            return;
        }
        iface.active_conns.fetch_add(1, Ordering::Relaxed);
        iface.total_conns.fetch_add(1, Ordering::Relaxed);

        let mut up_buf = vec![0u8; 65535];
        let mut dn_buf = vec![0u8; 65535];
        loop {
            tokio::select! {
                res = tokio::time::timeout(Duration::from_secs(60), udp.read(&mut up_buf)) => {
                    match res {
                        Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                        Ok(Ok(n)) => {
                            if sock.send(&up_buf[..n]).await.is_ok() {
                                iface.tx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                            } else {
                                iface.failures.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                }
                res = sock.recv(&mut dn_buf) => {
                    match res {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if udp.write_all(&dn_buf[..n]).await.is_err() {
                                break;
                            }
                            iface.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                        }
                    }
                }
            }
        }
        iface.active_conns.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;
    pub struct TunHandle;
    pub fn start_tun(_core: Arc<ServerCore>) -> Result<TunHandle, String> {
        Err("System-Wide Wintun TUN mode is currently Windows-only.".into())
    }
}

pub use imp::{start_tun, TunHandle};
