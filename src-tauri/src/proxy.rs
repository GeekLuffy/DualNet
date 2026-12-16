use crate::net::{bind_udp_bound, connect_bound_tokio, detect_interfaces};
use crate::sysproxy::{enable_system_proxy, is_system_proxy_active, restore_system_proxy};
use crate::tun::{start_tun, TunHandle};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Notify;

const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_UDP_PEERS: usize = 2048;
const MAX_EVENTS: usize = 60;
const MAX_TELEMETRY_ROWS: usize = 3600;

#[derive(Debug, Clone, Deserialize)]
pub struct InterfaceConfigInput {
    pub ip: String,
    pub ipv6: Option<String>,
    pub name: Option<String>,
    pub label: Option<String>,
    pub weight: Option<u32>,
    pub max_gb: Option<f64>,
    pub cap_bytes: Option<u64>,
    #[serde(default)]
    pub prior_cap_bytes: Option<u64>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineEvent {
    pub ts: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoutingRule {
    pub pattern: String,
    pub action: String, // "pin" | "primary" | "block"
    #[serde(default)]
    pub target_iface: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveConnSnapshot {
    pub id: u64,
    pub host: String,
    pub iface: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub age_sec: u64,
}

pub fn matches_rule_pattern(pattern: &str, host: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let h = host.trim().to_ascii_lowercase();
    if p.is_empty() || h.is_empty() {
        return false;
    }
    if let Some(suf) = p.strip_prefix("*.") {
        return h == suf || h.ends_with(&format!(".{suf}"));
    }
    if let Some(pref) = p.strip_suffix(".*") {
        return h.starts_with(&format!("{pref}."));
    }
    if p.starts_with('*') && p.ends_with('*') && p.len() >= 2 {
        return h.contains(&p[1..p.len() - 1]);
    }
    if let Some(suf) = p.strip_prefix('*') {
        return h.ends_with(suf);
    }
    if let Some(pref) = p.strip_suffix('*') {
        return h.starts_with(pref);
    }
    h == p
}

#[derive(Debug, Clone, Serialize)]
pub struct InterfaceSnapshot {
    pub ip: String,
    pub ipv6: Option<String>,
    pub name: String,
    pub label: String,
    pub enabled: bool,
    pub online: bool,
    pub failover: bool,
    pub latency_ms: Option<u64>,
    pub weight: u32,
    pub cap_bytes: u64,
    pub cap_used_bytes: u64,
    pub cap_reached: bool,
    pub cooldown_sec: f64,
    pub rx_mbps: f64,
    pub tx_mbps: f64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub active_conns: u64,
    pub total_conns: u64,
    pub failures: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProxyStatus {
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub auto_weight: bool,
    pub strategy: String,
    pub tun_mode: bool,
    pub sys_proxy: bool,
    pub uptime_sec: u64,
    pub total_rx_mbps: f64,
    pub total_tx_mbps: f64,
    pub total_rx_mbs: f64,
    pub total_active_conns: u64,
    pub interfaces: Vec<InterfaceSnapshot>,
    pub events: Vec<EngineEvent>,
    pub active_conns: Vec<ActiveConnSnapshot>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
struct TelemetryRow {
    timestamp: String,
    label: String,
    ip: String,
    rx_mbps: f64,
    tx_mbps: f64,
    rx_bytes: u64,
    tx_bytes: u64,
    active_conns: u64,
    failures: u64,
    total_rx_mbps: f64,
    total_tx_mbps: f64,
}

pub struct InterfaceState {
    pub name: String,
    pub label: String,
    pub ip: Mutex<String>,
    pub ipv6: Mutex<Option<String>>,
    pub weight: AtomicU32,
    pub cap_bytes: AtomicU64,
    pub prior_cap_bytes: AtomicU64,
    pub cap_reset_offset: AtomicU64,
    pub flushed_bytes: AtomicU64,
    pub enabled: AtomicBool,
    pub online: AtomicBool,
    pub health_failed: AtomicBool,
    pub saved_weight: AtomicU32,
    pub rx_bytes: AtomicU64,
    pub tx_bytes: AtomicU64,
    pub last_rx_bytes: AtomicU64,
    pub last_tx_bytes: AtomicU64,
    pub active_conns: AtomicU64,
    pub total_conns: AtomicU64,
    pub failures: AtomicU64,
    pub consecutive_failures: AtomicU32,
    pub cooldown_until_ms: AtomicU64,
    pub latency_ms: AtomicU64,
    cap_logged: AtomicBool,
}

impl InterfaceState {
    fn from_input(cfg: &InterfaceConfigInput) -> Self {
        let name = cfg
            .name
            .clone()
            .or_else(|| cfg.label.clone())
            .unwrap_or_else(|| cfg.ip.clone());
        let label = cfg.label.clone().unwrap_or_else(|| name.clone());
        let cap_bytes = if let Some(c) = cfg.cap_bytes {
            c
        } else if let Some(gb) = cfg.max_gb {
            if gb > 0.0 {
                (gb * 1024.0 * 1024.0 * 1024.0) as u64
            } else {
                0
            }
        } else {
            0
        };
        Self {
            name,
            label,
            ip: Mutex::new(cfg.ip.clone()),
            ipv6: Mutex::new(cfg.ipv6.clone()),
            weight: AtomicU32::new(cfg.weight.unwrap_or(1).clamp(1, 5)),
            cap_bytes: AtomicU64::new(cap_bytes),
            prior_cap_bytes: AtomicU64::new(cfg.prior_cap_bytes.unwrap_or(0)),
            cap_reset_offset: AtomicU64::new(0),
            flushed_bytes: AtomicU64::new(0),
            enabled: AtomicBool::new(cfg.enabled.unwrap_or(true)),
            online: AtomicBool::new(true),
            health_failed: AtomicBool::new(false),
            saved_weight: AtomicU32::new(cfg.weight.unwrap_or(1).clamp(1, 5)),
            rx_bytes: AtomicU64::new(0),
            tx_bytes: AtomicU64::new(0),
            last_rx_bytes: AtomicU64::new(0),
            last_tx_bytes: AtomicU64::new(0),
            active_conns: AtomicU64::new(0),
            total_conns: AtomicU64::new(0),
            failures: AtomicU64::new(0),
            consecutive_failures: AtomicU32::new(0),
            cooldown_until_ms: AtomicU64::new(0),
            latency_ms: AtomicU64::new(u64::MAX),
            cap_logged: AtomicBool::new(false),
        }
    }

    pub(crate) fn cap_used_bytes(&self) -> u64 {
        let session = self.rx_bytes.load(Ordering::Relaxed) + self.tx_bytes.load(Ordering::Relaxed);
        self.prior_cap_bytes
            .load(Ordering::Relaxed)
            .saturating_add(session)
            .saturating_sub(self.cap_reset_offset.load(Ordering::Relaxed))
    }

    fn cap_reached(&self) -> bool {
        let cap = self.cap_bytes.load(Ordering::Relaxed);
        if cap == 0 {
            return false;
        }
        self.cap_used_bytes() >= cap
    }

    fn is_available(&self) -> bool {
        if !self.enabled.load(Ordering::Relaxed)
            || !self.online.load(Ordering::Relaxed)
            || self.health_failed.load(Ordering::Relaxed)
        {
            return false;
        }
        if self.ip.lock().unwrap().is_empty() {
            return false;
        }
        !self.cap_reached()
    }

    fn current_ip(&self) -> Option<IpAddr> {
        self.ip.lock().unwrap().parse::<IpAddr>().ok()
    }

    fn current_ipv6(&self) -> Option<IpAddr> {
        self.ipv6
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|s| s.parse::<IpAddr>().ok())
            .or_else(|| self.current_ip().filter(|ip| ip.is_ipv6()))
    }

    pub(crate) fn bind_addr_for(&self, target: SocketAddr) -> Option<IpAddr> {
        match target {
            SocketAddr::V4(_) => self.current_ip().filter(|ip| ip.is_ipv4()),
            SocketAddr::V6(_) => self.current_ipv6().filter(|ip| ip.is_ipv6()),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

async fn probe_uplink_health(ip_str: &str) -> Option<u64> {
    let Ok(ip) = ip_str.parse::<IpAddr>() else {
        return None;
    };
    if !ip.is_ipv4() {
        return Some(1);
    }
    for target in ["1.1.1.1:443", "8.8.8.8:443"] {
        if let Ok(addr) = target.parse::<SocketAddr>() {
            let t0 = Instant::now();
            if crate::net::connect_bound_tokio(ip, addr, Duration::from_millis(1500))
                .await
                .is_ok()
            {
                return Some(t0.elapsed().as_millis().max(1) as u64);
            }
        }
    }
    None
}

fn fnv1a_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn format_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86400;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

pub struct LiveConnEntry {
    pub host: String,
    pub iface: String,
    pub rx_bytes: Arc<AtomicU64>,
    pub tx_bytes: Arc<AtomicU64>,
    pub started_at: Instant,
}

pub struct ServerCore {
    pub interfaces: Mutex<Vec<Arc<InterfaceState>>>,
    rr_pool: Mutex<Vec<usize>>,
    rr_cursor: AtomicUsize,
    pub auto_weight: AtomicBool,
    pub strategy: Mutex<String>,
    pub rules: Mutex<Vec<RoutingRule>>,
    pub dns_servers: Mutex<Vec<String>>,
    next_conn_id: AtomicU64,
    pub live_conns: Mutex<HashMap<u64, LiveConnEntry>>,
    pub dns_hosts: Mutex<HashMap<IpAddr, String>>,
    pub events: Mutex<VecDeque<EngineEvent>>,
    pub udp_rebind: Notify,
    pub reset_notify: Notify,
    pub shutdown: Notify,
}

pub fn parse_dns_servers(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = raw
        .split([',', ';', ' '])
        .map(str::trim)
        .filter(|s| s.parse::<Ipv4Addr>().is_ok())
        .map(str::to_string)
        .collect();
    out.truncate(2);
    if out.is_empty() {
        vec!["1.1.1.1".into(), "8.8.8.8".into()]
    } else {
        out
    }
}

pub(crate) fn format_live_host(app: Option<&str>, host: &str, port: u16) -> String {
    match app {
        Some(a) if !a.is_empty() => format!("{a} · {host}:{port}"),
        _ => format!("{host}:{port}"),
    }
}

impl ServerCore {
    pub fn new(configs: &[InterfaceConfigInput], auto_weight: bool) -> Arc<Self> {
        let ifaces: Vec<Arc<InterfaceState>> = configs
            .iter()
            .map(|c| Arc::new(InterfaceState::from_input(c)))
            .collect();
        let core = Arc::new(Self {
            interfaces: Mutex::new(ifaces),
            rr_pool: Mutex::new(Vec::new()),
            rr_cursor: AtomicUsize::new(0),
            auto_weight: AtomicBool::new(auto_weight),
            strategy: Mutex::new("combine".into()),
            rules: Mutex::new(Vec::new()),
            dns_servers: Mutex::new(vec!["1.1.1.1".into(), "8.8.8.8".into()]),
            next_conn_id: AtomicU64::new(1),
            live_conns: Mutex::new(HashMap::new()),
            dns_hosts: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::with_capacity(MAX_EVENTS)),
            udp_rebind: Notify::new(),
            reset_notify: Notify::new(),
            shutdown: Notify::new(),
        });
        core.rebuild_rr_pool();
        core
    }

    pub fn has_ipv6_uplink(&self) -> bool {
        let ifaces = self.interfaces.lock().unwrap();
        ifaces
            .iter()
            .any(|i| i.is_available() && i.ipv6.lock().unwrap().is_some())
    }

    pub fn record_dns_mappings(&self, domain: &str, ips: &[IpAddr]) {
        if domain.is_empty() || ips.is_empty() {
            return;
        }
        let mut cache = self.dns_hosts.lock().unwrap();
        if cache.len() >= 2048 {
            cache.clear();
        }
        let clean = domain.trim_end_matches('.').to_lowercase();
        for ip in ips {
            cache.insert(*ip, clean.clone());
        }
    }

    pub fn lookup_dns_host(&self, ip: &IpAddr) -> Option<String> {
        self.dns_hosts.lock().unwrap().get(ip).cloned()
    }

    pub fn insert_live_conn(&self, host: &str, iface: &str) -> (u64, Arc<AtomicU64>, Arc<AtomicU64>) {
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let conn_rx = Arc::new(AtomicU64::new(0));
        let conn_tx = Arc::new(AtomicU64::new(0));
        self.live_conns.lock().unwrap().insert(
            conn_id,
            LiveConnEntry {
                host: host.to_string(),
                iface: iface.to_string(),
                rx_bytes: conn_rx.clone(),
                tx_bytes: conn_tx.clone(),
                started_at: Instant::now(),
            },
        );
        (conn_id, conn_rx, conn_tx)
    }

    pub fn remove_live_conn(&self, conn_id: u64) {
        self.live_conns.lock().unwrap().remove(&conn_id);
    }

    pub fn hotplug_new_interfaces(&self, detected: &[crate::net::DetectedInterface]) -> Vec<String> {
        let mut added = Vec::new();
        {
            let mut ifaces = self.interfaces.lock().unwrap();
            for d in detected {
                if d.is_virtual || d.ip.is_empty() {
                    continue;
                }
                let exists = ifaces.iter().any(|i| {
                    i.name == d.name || *i.ip.lock().unwrap() == d.ip
                });
                if !exists {
                    let cfg = InterfaceConfigInput {
                        name: Some(d.name.clone()),
                        label: Some(d.name.clone()),
                        ip: d.ip.clone(),
                        ipv6: d.ipv6.clone(),
                        weight: Some(1),
                        enabled: Some(true),
                        cap_bytes: Some(0),
                        prior_cap_bytes: None,
                        max_gb: None,
                    };
                    ifaces.push(Arc::new(InterfaceState::from_input(&cfg)));
                    added.push(format!("{} ({})", d.name, d.ip));
                }
            }
        }
        if !added.is_empty() {
            self.rebuild_rr_pool();
            self.udp_rebind.notify_waiters();
            self.reset_notify.notify_waiters();
            for name in &added {
                self.record_event("info", format!("Hotplug detected {name} — added to pool & rebalancing"));
            }
        }
        added
    }

    pub fn record_event(&self, kind: &str, message: impl Into<String>) {
        let mut ev = self.events.lock().unwrap();
        if ev.len() >= MAX_EVENTS {
            ev.pop_front();
        }
        ev.push_back(EngineEvent {
            ts: format_hms(),
            kind: kind.to_string(),
            message: message.into(),
        });
    }

    fn rebuild_rr_pool(&self) {
        let ifaces = self.interfaces.lock().unwrap();
        let mut pool = Vec::new();
        for (idx, iface) in ifaces.iter().enumerate() {
            if iface.enabled.load(Ordering::Relaxed) && !iface.health_failed.load(Ordering::Relaxed) {
                let w = iface.weight.load(Ordering::Relaxed).clamp(1, 5);
                for _ in 0..w {
                    pool.push(idx);
                }
            }
        }
        *self.rr_pool.lock().unwrap() = pool;
    }

    pub fn set_failover(&self, iface: &InterfaceState, failed: bool) -> bool {
        if failed {
            if iface.health_failed.swap(true, Ordering::Relaxed) {
                return false;
            }
            let prev = iface.weight.swap(0, Ordering::Relaxed);
            if prev > 0 {
                iface.saved_weight.store(prev, Ordering::Relaxed);
            }
            self.rebuild_rr_pool();
            true
        } else {
            if !iface.health_failed.swap(false, Ordering::Relaxed) {
                return false;
            }
            let restored = iface.saved_weight.load(Ordering::Relaxed).clamp(1, 5);
            iface.weight.store(restored, Ordering::Relaxed);
            self.rebuild_rr_pool();
            true
        }
    }

    pub fn update_configs(&self, configs: &[InterfaceConfigInput]) {
        {
            let mut ifaces = self.interfaces.lock().unwrap();
            for iface in ifaces.iter() {
                let matched = configs
                    .iter()
                    .find(|c| {
                        c.name.as_deref() == Some(iface.name.as_str())
                            || c.label.as_deref() == Some(iface.label.as_str())
                    })
                    .or_else(|| {
                        let cur_ip = iface.ip.lock().unwrap();
                        configs.iter().find(|c| c.name.is_none() && c.ip == *cur_ip)
                    });
                match matched {
                    None => iface.enabled.store(false, Ordering::Relaxed),
                    Some(cfg) => {
                        iface.enabled.store(cfg.enabled.unwrap_or(true), Ordering::Relaxed);
                        if let Some(w) = cfg.weight {
                            let cw = w.clamp(1, 5);
                            iface.saved_weight.store(cw, Ordering::Relaxed);
                            if !iface.health_failed.load(Ordering::Relaxed) {
                                iface.weight.store(cw, Ordering::Relaxed);
                            }
                        }
                        if let Some(c) = cfg.cap_bytes {
                            iface.cap_bytes.store(c, Ordering::Relaxed);
                        } else if let Some(gb) = cfg.max_gb {
                            let c = if gb > 0.0 {
                                (gb * 1024.0 * 1024.0 * 1024.0) as u64
                            } else {
                                0
                            };
                            iface.cap_bytes.store(c, Ordering::Relaxed);
                        }
                    }
                }
            }
            for cfg in configs {
                if !cfg.enabled.unwrap_or(true) || cfg.ip.is_empty() {
                    continue;
                }
                let exists = ifaces.iter().any(|i| {
                    cfg.name.as_deref() == Some(i.name.as_str())
                        || cfg.ip == *i.ip.lock().unwrap()
                });
                if !exists {
                    ifaces.push(Arc::new(InterfaceState::from_input(cfg)));
                }
            }
        }
        self.rebuild_rr_pool();
        self.udp_rebind.notify_waiters();
    }

    pub fn next_interface_order(&self) -> Vec<Arc<InterfaceState>> {
        self.next_interface_order_for(None)
    }

    pub fn next_interface_order_for(&self, host_key: Option<&str>) -> Vec<Arc<InterfaceState>> {
        let ifaces = self.interfaces.lock().unwrap();
        let available: Vec<Arc<InterfaceState>> =
            ifaces.iter().filter(|i| i.is_available()).cloned().collect();
        if available.is_empty() {
            return Vec::new();
        }
        let now = now_ms();
        let healthy: Vec<Arc<InterfaceState>> = available
            .iter()
            .filter(|i| now >= i.cooldown_until_ms.load(Ordering::Relaxed))
            .cloned()
            .collect();
        let candidates = if healthy.is_empty() { &available } else { &healthy };

        let strat = self.strategy.lock().unwrap().clone();
        let mut ordered = Vec::with_capacity(available.len());

        match strat.as_str() {
            "sticky" => {
                if let Some(key) = host_key.filter(|k| !k.is_empty()) {
                    let idx = (fnv1a_hash(key) as usize) % candidates.len();
                    ordered.push(candidates[idx].clone());
                }
            }
            "lowest_ping" => {
                let mut sorted = candidates.to_vec();
                sorted.sort_by_key(|i| (
                    i.latency_ms.load(Ordering::Relaxed),
                    std::cmp::Reverse(i.weight.load(Ordering::Relaxed)),
                ));
                ordered.extend(sorted);
            }
            "backup" => {
                let mut sorted = candidates.to_vec();
                sorted.sort_by_key(|i| std::cmp::Reverse(i.weight.load(Ordering::Relaxed)));
                ordered.extend(sorted);
            }
            _ => {
                let pool = self.rr_pool.lock().unwrap();
                if !pool.is_empty() {
                    let cursor = self.rr_cursor.fetch_add(1, Ordering::Relaxed);
                    let start_idx = pool[cursor % pool.len()];
                    if let Some(p) = ifaces.get(start_idx) {
                        if candidates.iter().any(|c| Arc::ptr_eq(c, p)) {
                            ordered.push(p.clone());
                        }
                    }
                }
            }
        }

        for c in candidates {
            if !ordered.iter().any(|o| Arc::ptr_eq(o, c)) {
                ordered.push(c.clone());
            }
        }
        for a in &available {
            if !ordered.iter().any(|o| Arc::ptr_eq(o, a)) {
                ordered.push(a.clone());
            }
        }
        ordered
    }

    pub(crate) fn find_matching_rule(&self, keys: &[&str]) -> Option<RoutingRule> {
        let rules = self.rules.lock().unwrap();
        rules
            .iter()
            .find(|r| {
                keys.iter()
                    .any(|k| !k.is_empty() && matches_rule_pattern(&r.pattern, k))
            })
            .cloned()
    }

    pub(crate) fn apply_rule_order(
        &self,
        order: &mut Vec<Arc<InterfaceState>>,
        rule: RoutingRule,
    ) -> bool {
        match rule.action.as_str() {
            "block" => return false,
            "pin" => {
                if let Some(tgt) = rule.target_iface.as_deref() {
                    if let Some(pos) = order.iter().position(|i| i.name == tgt || i.label == tgt) {
                        let pinned = order.remove(pos);
                        order.insert(0, pinned);
                    }
                }
            }
            "primary" => {
                order.sort_by_key(|i| std::cmp::Reverse(i.weight.load(Ordering::Relaxed)));
            }
            _ => {}
        }
        true
    }

    pub(crate) async fn open_balanced_connection_with_app(
        &self,
        targets: &[SocketAddr],
        host_key: Option<&str>,
        app_name: Option<&str>,
    ) -> Option<(TcpStream, Arc<InterfaceState>)> {
        let key = host_key
            .map(str::to_string)
            .or_else(|| targets.first().map(|t| t.ip().to_string()));
        let matched_rule = self.find_matching_rule(&[
            app_name.unwrap_or(""),
            key.as_deref().unwrap_or(""),
        ]);

        let mut order = self.next_interface_order_for(key.as_deref());
        if let Some(rule) = matched_rule {
            if !self.apply_rule_order(&mut order, rule) {
                return None;
            }
        }

        for iface in order {
            let Some((local_ip, remote)) = targets
                .iter()
                .find_map(|&t| iface.bind_addr_for(t).map(|lip| (lip, t)))
            else {
                continue;
            };
            match connect_bound_tokio(local_ip, remote, Duration::from_secs(8)).await {
                Ok(stream) => {
                    iface.consecutive_failures.store(0, Ordering::Relaxed);
                    iface.cooldown_until_ms.store(0, Ordering::Relaxed);
                    iface.active_conns.fetch_add(1, Ordering::Relaxed);
                    iface.total_conns.fetch_add(1, Ordering::Relaxed);
                    return Some((stream, iface));
                }
                Err(_) => {
                    iface.failures.fetch_add(1, Ordering::Relaxed);
                    let cf = iface.consecutive_failures.fetch_add(1, Ordering::Relaxed) + 1;
                    if cf >= 3 {
                        let backoff_secs = (1u64 << (cf - 2).min(4)).min(15);
                        iface
                            .cooldown_until_ms
                            .store(now_ms() + backoff_secs * 1000, Ordering::Relaxed);
                        if cf == 3 {
                            self.record_event("warn", format!("{} entered {}s failure cooldown", iface.label, backoff_secs));
                        }
                    }
                }
            }
        }
        None
    }

    pub(crate) async fn pipe_bidirectional_for<C, R>(&self, mut client: C, mut remote: R, iface: Arc<InterfaceState>, host: &str)
    where
        C: AsyncReadExt + AsyncWriteExt + Unpin,
        R: AsyncReadExt + AsyncWriteExt + Unpin,
    {
        let (conn_id, conn_rx, conn_tx) = self.insert_live_conn(host, &iface.label);

        let (mut cr, mut cw) = tokio::io::split(&mut client);
        let (mut rr, mut rw) = tokio::io::split(&mut remote);

        let core_ref = self;
        let tx_fut = async {
            let mut buf = vec![0u8; 32_768];
            loop {
                let n = tokio::time::timeout(IDLE_TIMEOUT, cr.read(&mut buf)).await.ok()?.ok()?;
                if n == 0 {
                    break;
                }
                iface.tx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                conn_tx.fetch_add(n as u64, Ordering::Relaxed);
                if iface.cap_reached() && !iface.cap_logged.swap(true, Ordering::Relaxed) {
                    core_ref.record_event("warn", format!("{} reached data cap", iface.label));
                }
                rw.write_all(&buf[..n]).await.ok()?;
            }
            let _ = rw.shutdown().await;
            Some(())
        };

        let rx_fut = async {
            let mut buf = vec![0u8; 32_768];
            loop {
                let n = tokio::time::timeout(IDLE_TIMEOUT, rr.read(&mut buf)).await.ok()?.ok()?;
                if n == 0 {
                    break;
                }
                iface.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                conn_rx.fetch_add(n as u64, Ordering::Relaxed);
                if iface.cap_reached() && !iface.cap_logged.swap(true, Ordering::Relaxed) {
                    core_ref.record_event("warn", format!("{} reached data cap", iface.label));
                }
                cw.write_all(&buf[..n]).await.ok()?;
            }
            let _ = cw.shutdown().await;
            Some(())
        };

        tokio::select! {
            _ = self.reset_notify.notified() => {}
            _ = async { tokio::join!(tx_fut, rx_fut); } => {}
        }
        self.remove_live_conn(conn_id);
        iface.active_conns.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn resolve_targets(host: &str, port: u16) -> Vec<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![SocketAddr::new(ip, port)];
    }
    let host_owned = host.to_string();
    tokio::task::spawn_blocking(move || {
        std::net::ToSocketAddrs::to_socket_addrs(&(host_owned.as_str(), port))
            .map(|iter| iter.collect())
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

async fn handle_client(mut client: TcpStream, core: Arc<ServerCore>) {
    let _ = client.set_nodelay(true);
    let app_name = client
        .peer_addr()
        .ok()
        .and_then(|a| crate::net::lookup_process_for_tcp_port(a.port()));
    let mut first = [0u8; 1];
    if tokio::time::timeout(Duration::from_secs(10), client.read_exact(&mut first))
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_none()
    {
        return;
    }

    if first[0] == 0x05 {
        handle_socks5(client, core, app_name).await;
    } else if first[0].is_ascii_alphabetic() {
        handle_http(first[0], client, core, app_name).await;
    }
}

async fn handle_socks5(mut client: TcpStream, core: Arc<ServerCore>, app_name: Option<String>) {
    let mut nmethods = [0u8; 1];
    if client.read_exact(&mut nmethods).await.is_err() {
        return;
    }
    let mut methods = vec![0u8; nmethods[0] as usize];
    if client.read_exact(&mut methods).await.is_err() {
        return;
    }
    if !methods.contains(&0x00) {
        let _ = client.write_all(b"\x05\xff").await;
        return;
    }
    if client.write_all(b"\x05\x00").await.is_err() {
        return;
    }

    let mut req = [0u8; 4];
    if client.read_exact(&mut req).await.is_err() || req[0] != 5 {
        return;
    }
    let (cmd, atyp) = (req[1], req[3]);
    let target_host = match atyp {
        1 => {
            let mut ip = [0u8; 4];
            if client.read_exact(&mut ip).await.is_err() {
                return;
            }
            Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            if client.read_exact(&mut len).await.is_err() {
                return;
            }
            let mut host = vec![0u8; len[0] as usize];
            if client.read_exact(&mut host).await.is_err() {
                return;
            }
            String::from_utf8_lossy(&host).to_string()
        }
        4 => {
            let mut ip6 = [0u8; 16];
            if client.read_exact(&mut ip6).await.is_err() {
                return;
            }
            Ipv6Addr::from(ip6).to_string()
        }
        _ => {
            let _ = client.write_all(b"\x05\x08\x00\x01\x00\x00\x00\x00\x00\x00").await;
            return;
        }
    };

    let mut port_buf = [0u8; 2];
    if client.read_exact(&mut port_buf).await.is_err() {
        return;
    }
    let target_port = u16::from_be_bytes(port_buf);

    if cmd == 3 {
        run_udp_associate(client, core).await;
        return;
    }
    if cmd != 1 {
        let _ = client.write_all(b"\x05\x07\x00\x01\x00\x00\x00\x00\x00\x00").await;
        return;
    }

    let targets = resolve_targets(&target_host, target_port).await;
    if targets.is_empty() {
        let _ = client.write_all(b"\x05\x04\x00\x01\x00\x00\x00\x00\x00\x00").await;
        return;
    }

    let Some((remote, iface)) = core
        .open_balanced_connection_with_app(&targets, Some(&target_host), app_name.as_deref())
        .await
    else {
        let _ = client.write_all(b"\x05\x05\x00\x01\x00\x00\x00\x00\x00\x00").await;
        return;
    };

    if client
        .write_all(b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00")
        .await
        .is_err()
    {
        iface.active_conns.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    let live_host = format_live_host(app_name.as_deref(), &target_host, target_port);
    core.pipe_bidirectional_for(client, remote, iface, &live_host).await;
}

async fn rebind_udp_sockets(
    core: &Arc<ServerCore>,
    client_sock: &Arc<UdpSocket>,
    client_peer: &Arc<Mutex<Option<SocketAddr>>>,
    remote_sockets: &mut HashMap<usize, (Arc<UdpSocket>, Arc<InterfaceState>, String)>,
) {
    let ifaces_snapshot: Vec<Arc<InterfaceState>> = core.interfaces.lock().unwrap().clone();
    for iface in ifaces_snapshot {
        let key = Arc::as_ptr(&iface) as usize;
        if !iface.is_available() {
            remote_sockets.remove(&key);
            continue;
        }
        let Some(ip) = iface.current_ip() else {
            remote_sockets.remove(&key);
            continue;
        };
        let ip_str = ip.to_string();
        let already_bound = remote_sockets
            .get(&key)
            .map(|(_, _, bound_ip)| *bound_ip == ip_str)
            .unwrap_or(false);
        if already_bound {
            continue;
        }
        if let Ok(rs) = bind_udp_bound(ip) {
            let rs = Arc::new(rs);
            let rs_task = rs.clone();
            let cs = client_sock.clone();
            let cp = client_peer.clone();
            let iface_cl = iface.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16_384];
                while let Ok((n, from)) = rs_task.recv_from(&mut buf).await {
                    let caddr_opt = *cp.lock().unwrap();
                    if let Some(caddr) = caddr_opt {
                        let mut pkt = Vec::with_capacity(22 + n);
                        match from {
                            SocketAddr::V4(v4) => {
                                pkt.extend_from_slice(b"\x00\x00\x00\x01");
                                pkt.extend_from_slice(&v4.ip().octets());
                                pkt.extend_from_slice(&v4.port().to_be_bytes());
                            }
                            SocketAddr::V6(v6) => {
                                pkt.extend_from_slice(b"\x00\x00\x00\x04");
                                pkt.extend_from_slice(&v6.ip().octets());
                                pkt.extend_from_slice(&v6.port().to_be_bytes());
                            }
                        }
                        pkt.extend_from_slice(&buf[..n]);
                        let _ = cs.send_to(&pkt, caddr).await;
                        iface_cl.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
                    }
                }
            });
            remote_sockets.insert(key, (rs, iface, ip_str));
        }
    }
}

async fn run_udp_associate(mut ctrl: TcpStream, core: Arc<ServerCore>) {
    let Ok(client_sock) = UdpSocket::bind("127.0.0.1:0").await else {
        return;
    };
    let Ok(local_addr) = client_sock.local_addr() else {
        return;
    };
    let mut reply = Vec::with_capacity(10);
    reply.extend_from_slice(b"\x05\x00\x00\x01");
    reply.extend_from_slice(&Ipv4Addr::LOCALHOST.octets());
    reply.extend_from_slice(&local_addr.port().to_be_bytes());
    if ctrl.write_all(&reply).await.is_err() {
        return;
    }

    let client_sock = Arc::new(client_sock);
    let client_peer: Arc<Mutex<Option<SocketAddr>>> = Arc::new(Mutex::new(None));
    let mut remote_sockets: HashMap<usize, (Arc<UdpSocket>, Arc<InterfaceState>, String)> = HashMap::new();
    let mut peer_map: HashMap<SocketAddr, usize> = HashMap::new();
    let mut peer_order: VecDeque<SocketAddr> = VecDeque::new();

    rebind_udp_sockets(&core, &client_sock, &client_peer, &mut remote_sockets).await;

    let mut ctrl_buf = [0u8; 256];
    let mut udp_buf = vec![0u8; 16_384];
    loop {
        tokio::select! {
            _ = core.udp_rebind.notified() => {
                rebind_udp_sockets(&core, &client_sock, &client_peer, &mut remote_sockets).await;
            }
            res = ctrl.read(&mut ctrl_buf) => {
                match res {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            res = client_sock.recv_from(&mut udp_buf) => {
                let Ok((n, src)) = res else { break; };
                *client_peer.lock().unwrap() = Some(src);
                if n < 10 || udp_buf[2] != 0 { continue; }
                let atyp = udp_buf[3];
                let (dst_ip, off) = match atyp {
                    1 if n >= 10 => (Some(IpAddr::V4(Ipv4Addr::new(udp_buf[4], udp_buf[5], udp_buf[6], udp_buf[7]))), 8),
                    4 if n >= 22 => {
                        let mut oct = [0u8; 16];
                        oct.copy_from_slice(&udp_buf[4..20]);
                        (Some(IpAddr::V6(Ipv6Addr::from(oct))), 20)
                    }
                    3 => {
                        let dlen = udp_buf[4] as usize;
                        if n < 5 + dlen + 2 { continue; }
                        let host = String::from_utf8_lossy(&udp_buf[5..5 + dlen]).to_string();
                        let port = u16::from_be_bytes([udp_buf[5 + dlen], udp_buf[6 + dlen]]);
                        let targets = resolve_targets(&host, port).await;
                        if let Some(addr) = targets.into_iter().next() {
                            let payload = &udp_buf[7 + dlen..n];
                            send_udp_to_peer(addr, payload, &core, &remote_sockets, &mut peer_map, &mut peer_order).await;
                        }
                        continue;
                    }
                    _ => continue,
                };
                if let Some(ip) = dst_ip {
                    let port = u16::from_be_bytes([udp_buf[off], udp_buf[off + 1]]);
                    let payload = &udp_buf[off + 2..n];
                    send_udp_to_peer(SocketAddr::new(ip, port), payload, &core, &remote_sockets, &mut peer_map, &mut peer_order).await;
                }
            }
        }
    }
}

async fn send_udp_to_peer(
    peer: SocketAddr,
    payload: &[u8],
    core: &Arc<ServerCore>,
    remote_sockets: &HashMap<usize, (Arc<UdpSocket>, Arc<InterfaceState>, String)>,
    peer_map: &mut HashMap<SocketAddr, usize>,
    peer_order: &mut VecDeque<SocketAddr>,
) {
    let mut key = peer_map.get(&peer).copied();
    let valid = key
        .and_then(|k| remote_sockets.get(&k))
        .map(|(_, iface, _)| iface.is_available())
        .unwrap_or(false);
    if !valid {
        let candidates = core.next_interface_order();
        let chosen = candidates
            .into_iter()
            .find(|c| remote_sockets.contains_key(&(Arc::as_ptr(c) as usize)));
        let Some(c) = chosen else { return; };
        let k = Arc::as_ptr(&c) as usize;
        if !peer_map.contains_key(&peer) {
            if peer_map.len() >= MAX_UDP_PEERS {
                if let Some(old) = peer_order.pop_front() {
                    peer_map.remove(&old);
                }
            }
            peer_order.push_back(peer);
        }
        peer_map.insert(peer, k);
        key = Some(k);
    }
    if let Some(k) = key {
        if let Some((sock, iface, _)) = remote_sockets.get(&k) {
            if sock.send_to(payload, peer).await.is_ok() {
                iface.tx_bytes.fetch_add(payload.len() as u64, Ordering::Relaxed);
            } else {
                iface.failures.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn parse_host_port(authority: &str, default_port: u16) -> (String, u16) {
    let s = authority.trim();
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((h, tail)) = rest.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(default_port);
            return (h.to_string(), port);
        }
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.to_string(), port);
        }
    }
    (s.to_string(), default_port)
}

const MAX_HTTP_LINE_BYTES: usize = 8192;

async fn read_line_limited<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
    timeout: Duration,
) -> Option<String> {
    let mut buf = Vec::with_capacity(256);
    let res = tokio::time::timeout(timeout, async {
        loop {
            let avail = reader.fill_buf().await.ok()?;
            if avail.is_empty() {
                return if buf.is_empty() { None } else { Some(()) };
            }
            if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                if buf.len() + take > max_bytes {
                    return None;
                }
                buf.extend_from_slice(&avail[..take]);
                reader.consume(take);
                return Some(());
            }
            let len = avail.len();
            if buf.len() + len > max_bytes {
                return None;
            }
            buf.extend_from_slice(avail);
            reader.consume(len);
        }
    })
    .await
    .ok()
    .flatten()?;
    let _ = res;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

async fn handle_http(
    first_byte: u8,
    client: TcpStream,
    core: Arc<ServerCore>,
    app_name: Option<String>,
) {
    let mut reader = BufReader::new(client);
    let Some(line) = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES, Duration::from_secs(10)).await else {
        return;
    };
    let full_line = format!("{}{}", first_byte as char, line);
    let parts: Vec<&str> = full_line.trim().split_whitespace().collect();
    if parts.len() < 3 {
        return;
    }
    let (method, target, version) = (parts[0].to_uppercase(), parts[1].to_string(), parts[2].to_string());

    let mut headers = Vec::new();
    let mut host_header = String::new();
    let mut too_many_headers = true;
    for _ in 0..64 {
        let Some(hline) = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES, Duration::from_secs(10)).await else {
            return;
        };
        let trimmed = hline.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            too_many_headers = false;
            break;
        }
        let low = trimmed.to_lowercase();
        if low.starts_with("host:") {
            host_header = trimmed[5..].trim().to_string();
        }
        if low.starts_with("proxy-connection:") || low.starts_with("proxy-authorization:") {
            continue;
        }
        headers.push(trimmed.to_string());
    }
    if too_many_headers {
        let mut client = reader.into_inner();
        let _ = client.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n").await;
        return;
    }

    let buffered_tail = reader.buffer().to_vec();
    let mut client = reader.into_inner();
    if method == "CONNECT" {
        let (host, port) = parse_host_port(&target, 443);
        let targets = resolve_targets(&host, port).await;
        if targets.is_empty() {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        }
        let Some((mut remote, iface)) = core
            .open_balanced_connection_with_app(&targets, Some(&host), app_name.as_deref())
            .await
        else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        };
        if client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() {
            iface.active_conns.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        if !buffered_tail.is_empty() {
            if remote.write_all(&buffered_tail).await.is_err() {
                iface.active_conns.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            iface.tx_bytes.fetch_add(buffered_tail.len() as u64, Ordering::Relaxed);
        }
        let live_host = format_live_host(app_name.as_deref(), &host, port);
        core.pipe_bidirectional_for(client, remote, iface, &live_host).await;
    } else {
        let (host, port, path_q) = if let Some(rest) = target.strip_prefix("http://") {
            let (auth, pq) = match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            };
            let (h, p) = parse_host_port(auth, 80);
            (h, p, pq.to_string())
        } else if !host_header.is_empty() {
            let (h, p) = parse_host_port(&host_header, 80);
            (h, p, target.clone())
        } else {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n").await;
            return;
        };

        let targets = resolve_targets(&host, port).await;
        if targets.is_empty() {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        }
        let Some((mut remote, iface)) = core
            .open_balanced_connection_with_app(&targets, Some(&host), app_name.as_deref())
            .await
        else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        };
        let req_out = format!("{method} {path_q} {version}\r\n{}\r\n\r\n", headers.join("\r\n"));
        if remote.write_all(req_out.as_bytes()).await.is_err() {
            iface.active_conns.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        iface.tx_bytes.fetch_add(req_out.len() as u64, Ordering::Relaxed);
        if !buffered_tail.is_empty() {
            if remote.write_all(&buffered_tail).await.is_err() {
                iface.active_conns.fetch_sub(1, Ordering::Relaxed);
                return;
            }
            iface.tx_bytes.fetch_add(buffered_tail.len() as u64, Ordering::Relaxed);
        }
        let live_host = format_live_host(app_name.as_deref(), &host, port);
        core.pipe_bidirectional_for(client, remote, iface, &live_host).await;
    }
}

pub struct ProxyController {
    core: Mutex<Option<Arc<ServerCore>>>,
    tun_handle: Mutex<Option<TunHandle>>,
    tun_mode: AtomicBool,
    running: AtomicBool,
    strategy: Mutex<String>,
    rules: Mutex<Vec<RoutingRule>>,
    dns_servers: Mutex<Vec<String>>,
    port: Mutex<u16>,
    started_at: Mutex<Option<Instant>>,
    last_sample: Mutex<Instant>,
    last_error: Mutex<Option<String>>,
    telemetry: Mutex<VecDeque<TelemetryRow>>,
}

impl ProxyController {
    pub fn new() -> Self {
        Self {
            core: Mutex::new(None),
            tun_handle: Mutex::new(None),
            tun_mode: AtomicBool::new(false),
            running: AtomicBool::new(false),
            strategy: Mutex::new("combine".into()),
            rules: Mutex::new(Vec::new()),
            dns_servers: Mutex::new(vec!["1.1.1.1".into(), "8.8.8.8".into()]),
            port: Mutex::new(1080),
            started_at: Mutex::new(None),
            last_sample: Mutex::new(Instant::now()),
            last_error: Mutex::new(None),
            telemetry: Mutex::new(VecDeque::with_capacity(MAX_TELEMETRY_ROWS)),
        }
    }

    pub async fn start(
        &self,
        configs: Vec<InterfaceConfigInput>,
        port: u16,
        auto_weight: bool,
        tun_mode: bool,
        sys_proxy: bool,
    ) -> Result<u16, String> {
        self.stop();
        if configs.is_empty() {
            return Err("Select at least one network interface.".into());
        }

        let bind_addr = format!("127.0.0.1:{port}");
        let listener = TcpListener::bind(&bind_addr)
            .await
            .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);

        let core = ServerCore::new(&configs, auto_weight);
        *core.strategy.lock().unwrap() = self.strategy.lock().unwrap().clone();
        *core.rules.lock().unwrap() = self.rules.lock().unwrap().clone();
        *core.dns_servers.lock().unwrap() = self.dns_servers.lock().unwrap().clone();
        if tun_mode {
            match start_tun(core.clone()) {
                Ok(handle) => {
                    *self.tun_handle.lock().unwrap() = Some(handle);
                }
                Err(err) => {
                    return Err(err);
                }
            }
        } else if sys_proxy {
            enable_system_proxy(actual_port)?;
            core.record_event("info", format!("Windows System Proxy set to 127.0.0.1:{actual_port}"));
        }

        self.tun_mode.store(tun_mode, Ordering::SeqCst);
        core.record_event(
            "info",
            format!(
                "Engine started ({}) on 127.0.0.1:{actual_port} ({} uplinks)",
                if tun_mode { "SYSTEM TUN" } else { "PROXY" },
                configs.len()
            ),
        );

        *self.core.lock().unwrap() = Some(core.clone());
        *self.port.lock().unwrap() = actual_port;
        *self.started_at.lock().unwrap() = Some(Instant::now());
        *self.last_sample.lock().unwrap() = Instant::now();
        *self.last_error.lock().unwrap() = None;
        self.telemetry.lock().unwrap().clear();
        self.running.store(true, Ordering::SeqCst);

        // Hot-plug watcher using native network-interface crate (zero subprocesses)
        let watcher_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = watcher_core.shutdown.notified() => break,
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                }
                let detected = detect_interfaces();
                let ifaces = watcher_core.interfaces.lock().unwrap();
                for iface in ifaces.iter() {
                    let cur_ip = iface.ip.lock().unwrap().clone();
                    let cur_v6 = iface.ipv6.lock().unwrap().clone();
                    let found = detected
                        .iter()
                        .find(|d| d.name == iface.name)
                        .or_else(|| detected.iter().find(|d| d.ip == cur_ip));
                    match found {
                        None => {
                            if iface.online.swap(false, Ordering::Relaxed) {
                                watcher_core.record_event("warn", format!("{} unplugged or offline", iface.label));
                                watcher_core.udp_rebind.notify_waiters();
                            }
                        }
                        Some(m) => {
                            let was_offline = !iface.online.swap(true, Ordering::Relaxed);
                            let ip_changed = cur_ip != m.ip || cur_v6 != m.ipv6;
                            if was_offline || ip_changed {
                                *iface.ip.lock().unwrap() = m.ip.clone();
                                *iface.ipv6.lock().unwrap() = m.ipv6.clone();
                                iface.consecutive_failures.store(0, Ordering::Relaxed);
                                iface.cooldown_until_ms.store(0, Ordering::Relaxed);
                                watcher_core.record_event("info", format!("{} online at {}", iface.label, m.ip));
                                watcher_core.udp_rebind.notify_waiters();
                            }
                        }
                    }
                }
            }
        });

        // Auto-failover health check loop (probes enabled uplinks every 10s)
        let health_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = health_core.shutdown.notified() => break,
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                }
                let snapshot: Vec<Arc<InterfaceState>> = health_core.interfaces.lock().unwrap().clone();
                for iface in snapshot {
                    if !iface.enabled.load(Ordering::Relaxed) || !iface.online.load(Ordering::Relaxed) {
                        continue;
                    }
                    let ip_str = iface.ip.lock().unwrap().clone();
                    let rtt = probe_uplink_health(&ip_str).await;
                    if let Some(ms) = rtt {
                        iface.latency_ms.store(ms, Ordering::Relaxed);
                        if health_core.set_failover(&iface, false) {
                            let w = iface.weight.load(Ordering::Relaxed);
                            health_core.record_event(
                                "info",
                                format!("{} health recovered — restored weight {w}", iface.label),
                            );
                        }
                    } else {
                        iface.latency_ms.store(u64::MAX, Ordering::Relaxed);
                        if health_core.set_failover(&iface, true) {
                            health_core.record_event(
                                "warn",
                                format!("{} health check failed — auto-failover active (weight -> 0)", iface.label),
                            );
                        }
                    }
                }
            }
        });

        // Hotplug watcher (auto-detect newly plugged physical NICs every 5s)
        let hotplug_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = hotplug_core.shutdown.notified() => break,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
                let detected = crate::net::detect_interfaces();
                hotplug_core.hotplug_new_interfaces(&detected);
            }
        });

        // Main accept loop
        let accept_core = core.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = accept_core.shutdown.notified() => break,
                    res = listener.accept() => {
                        if let Ok((stream, _)) = res {
                            let c = accept_core.clone();
                            tokio::spawn(handle_client(stream, c));
                        }
                    }
                }
            }
        });

        Ok(actual_port)
    }

    pub fn stop(&self) {
        restore_system_proxy();
        self.tun_mode.store(false, Ordering::SeqCst);
        if self.running.swap(false, Ordering::SeqCst) {
            if let Some(core) = self.core.lock().unwrap().take() {
                core.shutdown.notify_waiters();
            }
        }
        *self.tun_handle.lock().unwrap() = None;
    }

    pub fn update_config(&self, configs: Vec<InterfaceConfigInput>, auto_weight: Option<bool>) -> bool {
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            if let Some(aw) = auto_weight {
                core.auto_weight.store(aw, Ordering::Relaxed);
            }
            core.update_configs(&configs);
            true
        } else {
            false
        }
    }

    pub fn drain_unflushed_usage(&self) -> Vec<(String, u64)> {
        let core = match self.core.lock().unwrap().as_ref() {
            Some(c) => c.clone(),
            None => return Vec::new(),
        };
        let ifaces = core.interfaces.lock().unwrap();
        let mut out = Vec::new();
        for iface in ifaces.iter() {
            let cur = iface.rx_bytes.load(Ordering::Relaxed) + iface.tx_bytes.load(Ordering::Relaxed);
            let prev = iface.flushed_bytes.swap(cur, Ordering::Relaxed);
            let delta = cur.saturating_sub(prev);
            if delta > 0 {
                out.push((iface.name.clone(), delta));
            }
        }
        out
    }

    pub fn set_prior_cap_bytes(&self, map: &HashMap<String, u64>) {
        let Some(core) = self.core.lock().unwrap().as_ref().cloned() else {
            return;
        };
        let ifaces = core.interfaces.lock().unwrap();
        for iface in ifaces.iter() {
            if let Some(&val) = map.get(&iface.name) {
                iface.prior_cap_bytes.store(val, Ordering::Relaxed);
                iface.cap_reset_offset.store(0, Ordering::Relaxed);
                iface.cap_logged.store(false, Ordering::Relaxed);
            }
        }
    }

    pub fn reset_cap_usage(&self, name: Option<&str>) {
        let Some(core) = self.core.lock().unwrap().as_ref().cloned() else {
            return;
        };
        let ifaces = core.interfaces.lock().unwrap();
        for iface in ifaces.iter() {
            if name.is_none() || name == Some(iface.name.as_str()) {
                let session = iface.rx_bytes.load(Ordering::Relaxed) + iface.tx_bytes.load(Ordering::Relaxed);
                iface.prior_cap_bytes.store(0, Ordering::Relaxed);
                iface.cap_reset_offset.store(session, Ordering::Relaxed);
                iface.cap_logged.store(false, Ordering::Relaxed);
            }
        }
    }

    pub fn set_strategy(&self, s: &str) {
        let norm = match s {
            "sticky" | "lowest_ping" | "backup" => s.to_string(),
            _ => "combine".to_string(),
        };
        *self.strategy.lock().unwrap() = norm.clone();
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            *core.strategy.lock().unwrap() = norm;
        }
    }

    pub fn set_rules(&self, rules: Vec<RoutingRule>) {
        *self.rules.lock().unwrap() = rules.clone();
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            *core.rules.lock().unwrap() = rules;
        }
    }

    pub fn set_dns_servers(&self, raw: &str) {
        let parsed = parse_dns_servers(raw);
        *self.dns_servers.lock().unwrap() = parsed.clone();
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            *core.dns_servers.lock().unwrap() = parsed;
        }
    }

    pub fn clear_events(&self) {
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            core.events.lock().unwrap().clear();
        }
    }

    pub fn reset_connections(&self) {
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            core.reset_notify.notify_waiters();
            core.record_event("info", "Reset active connections — apps reconnecting");
        }
    }

    pub fn record_event(&self, kind: &str, message: impl Into<String>) {
        if let Some(core) = self.core.lock().unwrap().as_ref() {
            core.record_event(kind, message);
        }
    }

    pub fn record_external_rx(&self, ip_str: &str, bytes: u64) {
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        if let Some(core) = self.core.lock().unwrap().clone() {
            let ifaces = core.interfaces.lock().unwrap();
            if let Some(iface) = ifaces.iter().find(|i| *i.ip.lock().unwrap() == ip_str) {
                iface.rx_bytes.fetch_add(bytes, Ordering::Relaxed);
            }
        }
    }

    pub fn get_status(&self) -> ProxyStatus {
        let mut last = self.last_sample.lock().unwrap();
        let dt = last.elapsed().as_secs_f64().max(0.2);
        *last = Instant::now();

        let port = *self.port.lock().unwrap();
        let err = self.last_error.lock().unwrap().clone();
        if !self.running.load(Ordering::SeqCst) {
            return ProxyStatus {
                running: false,
                host: "127.0.0.1".into(),
                port,
                auto_weight: false,
                strategy: self.strategy.lock().unwrap().clone(),
                tun_mode: false,
                sys_proxy: is_system_proxy_active(),
                uptime_sec: 0,
                total_rx_mbps: 0.0,
                total_tx_mbps: 0.0,
                total_rx_mbs: 0.0,
                total_active_conns: 0,
                interfaces: Vec::new(),
                events: Vec::new(),
                active_conns: Vec::new(),
                error: err,
            };
        }

        let core_opt = self.core.lock().unwrap().clone();
        let Some(core) = core_opt else {
            return ProxyStatus {
                running: false,
                host: "127.0.0.1".into(),
                port,
                auto_weight: false,
                strategy: self.strategy.lock().unwrap().clone(),
                tun_mode: false,
                sys_proxy: is_system_proxy_active(),
                uptime_sec: 0,
                total_rx_mbps: 0.0,
                total_tx_mbps: 0.0,
                total_rx_mbs: 0.0,
                total_active_conns: 0,
                interfaces: Vec::new(),
                events: Vec::new(),
                active_conns: Vec::new(),
                error: err,
            };
        };

        let now = now_ms();
        let mut total_rx_mbps = 0.0;
        let mut total_tx_mbps = 0.0;
        let mut total_rx_mbs = 0.0;
        let mut total_active_conns = 0u64;
        let mut list = Vec::new();

        let ifaces_snapshot: Vec<Arc<InterfaceState>> = core.interfaces.lock().unwrap().clone();
    for iface in ifaces_snapshot.iter() {
            let rx = iface.rx_bytes.load(Ordering::Relaxed);
            let tx = iface.tx_bytes.load(Ordering::Relaxed);
            let prev_rx = iface.last_rx_bytes.swap(rx, Ordering::Relaxed);
            let prev_tx = iface.last_tx_bytes.swap(tx, Ordering::Relaxed);
            let drx = rx.saturating_sub(prev_rx) as f64;
            let dtx = tx.saturating_sub(prev_tx) as f64;

            let rx_mbps = ((drx * 8.0) / (dt * 1_000_000.0) * 100.0).round() / 100.0;
            let tx_mbps = ((dtx * 8.0) / (dt * 1_000_000.0) * 100.0).round() / 100.0;
            total_rx_mbps += rx_mbps;
            total_tx_mbps += tx_mbps;
            total_rx_mbs += drx / (dt * 1_048_576.0);
            let ac = iface.active_conns.load(Ordering::Relaxed);
            total_active_conns += ac;

            let cd = iface.cooldown_until_ms.load(Ordering::Relaxed);
            let cooldown_sec = if cd > now {
                ((cd - now) as f64 / 100.0).round() / 10.0
            } else {
                0.0
            };

            list.push(InterfaceSnapshot {
                ip: iface.ip.lock().unwrap().clone(),
                ipv6: iface.ipv6.lock().unwrap().clone(),
                name: iface.name.clone(),
                label: iface.label.clone(),
                enabled: iface.enabled.load(Ordering::Relaxed),
                online: iface.online.load(Ordering::Relaxed),
                failover: iface.health_failed.load(Ordering::Relaxed),
                latency_ms: {
                    let ms = iface.latency_ms.load(Ordering::Relaxed);
                    if ms == u64::MAX { None } else { Some(ms) }
                },
                weight: iface.weight.load(Ordering::Relaxed),
                cap_bytes: iface.cap_bytes.load(Ordering::Relaxed),
                cap_used_bytes: iface.cap_used_bytes(),
                cap_reached: iface.cap_reached(),
                cooldown_sec,
                rx_mbps,
                tx_mbps,
                rx_bytes: rx,
                tx_bytes: tx,
                active_conns: ac,
                total_conns: iface.total_conns.load(Ordering::Relaxed),
                failures: iface.failures.load(Ordering::Relaxed),
            });
        }

        let ts = format_hms();
        let mut telem = self.telemetry.lock().unwrap();
        for item in &list {
            if telem.len() >= MAX_TELEMETRY_ROWS {
                telem.pop_front();
            }
            telem.push_back(TelemetryRow {
                timestamp: ts.clone(),
                label: item.label.clone(),
                ip: item.ip.clone(),
                rx_mbps: item.rx_mbps,
                tx_mbps: item.tx_mbps,
                rx_bytes: item.rx_bytes,
                tx_bytes: item.tx_bytes,
                active_conns: item.active_conns,
                failures: item.failures,
                total_rx_mbps: (total_rx_mbps * 100.0).round() / 100.0,
                total_tx_mbps: (total_tx_mbps * 100.0).round() / 100.0,
            });
        }

        let uptime_sec = self
            .started_at
            .lock()
            .unwrap()
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);

        let auto_weight = core.auto_weight.load(Ordering::Relaxed);
        if auto_weight && (total_rx_mbps + total_tx_mbps) > 0.5 {
            let active_rates: Vec<f64> = list
                .iter()
                .filter(|i| i.enabled && i.online && !i.cap_reached && i.cooldown_sec == 0.0)
                .map(|i| i.rx_mbps + i.tx_mbps)
                .filter(|&r| r > 0.25)
                .collect();
            let max_rate = active_rates.iter().copied().fold(0.0_f64, f64::max);
            if active_rates.len() >= 2 && max_rate > 0.5 {
                let mut changed = false;
                let ifaces_guard = core.interfaces.lock().unwrap();
                for (snap, state) in list.iter_mut().zip(ifaces_guard.iter()) {
                    if !snap.enabled || !snap.online || snap.cap_reached || snap.cooldown_sec > 0.0 {
                        continue;
                    }
                    let rate = snap.rx_mbps + snap.tx_mbps;
                    if rate <= 0.1 {
                        continue;
                    }
                    let ideal = (2.0 + (rate / max_rate) * 3.0).round().clamp(2.0, 5.0) as u32;
                    let cur = state.weight.load(Ordering::Relaxed).clamp(1, 5);
                    let next_w = if ideal > cur { cur + 1 } else if ideal < cur { cur - 1 } else { cur };
                    if next_w != cur {
                        state.weight.store(next_w, Ordering::Relaxed);
                        state.saved_weight.store(next_w, Ordering::Relaxed);
                        snap.weight = next_w;
                        changed = true;
                    }
                }
                drop(ifaces_guard);
                if changed {
                    core.rebuild_rr_pool();
                }
            }
        }

        let events_vec: Vec<EngineEvent> = core.events.lock().unwrap().iter().cloned().collect();
        let mut active_conns_vec: Vec<ActiveConnSnapshot> = core
            .live_conns
            .lock()
            .unwrap()
            .iter()
            .map(|(id, c)| ActiveConnSnapshot {
                id: *id,
                host: c.host.clone(),
                iface: c.iface.clone(),
                rx_bytes: c.rx_bytes.load(Ordering::Relaxed),
                tx_bytes: c.tx_bytes.load(Ordering::Relaxed),
                age_sec: c.started_at.elapsed().as_secs(),
            })
            .collect();
        active_conns_vec.sort_by(|a, b| b.id.cmp(&a.id));
        active_conns_vec.truncate(50);

        let strategy_s = core.strategy.lock().unwrap().clone();
        ProxyStatus {
            running: true,
            host: "127.0.0.1".into(),
            port,
            auto_weight,
            strategy: strategy_s,
            tun_mode: self.tun_mode.load(Ordering::Relaxed),
            sys_proxy: is_system_proxy_active(),
            uptime_sec,
            total_rx_mbps: (total_rx_mbps * 100.0).round() / 100.0,
            total_tx_mbps: (total_tx_mbps * 100.0).round() / 100.0,
            total_rx_mbs: (total_rx_mbs * 100.0).round() / 100.0,
            total_active_conns,
            interfaces: list,
            events: events_vec,
            active_conns: active_conns_vec,
            error: err,
        }
    }

    pub fn export_csv(&self) -> String {
        let mut out = String::from("timestamp,interface,ip,rx_mbps,tx_mbps,rx_bytes,tx_bytes,active_conns,failures,total_rx_mbps,total_tx_mbps\n");
        for r in self.telemetry.lock().unwrap().iter() {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{}\n",
                r.timestamp, r.label, r.ip, r.rx_mbps, r.tx_mbps, r.rx_bytes, r.tx_bytes, r.active_conns, r.failures, r.total_rx_mbps, r.total_tx_mbps
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_tcp_echo() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if s.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        addr
    }

    fn mk_cfg(ip: &str, name: &str, weight: u32, cap_bytes: Option<u64>, enabled: bool) -> InterfaceConfigInput {
        InterfaceConfigInput {
            ip: ip.into(),
            ipv6: None,
            name: Some(name.into()),
            label: None,
            weight: Some(weight),
            max_gb: None,
            cap_bytes,
            prior_cap_bytes: None,
            enabled: Some(enabled),
        }
    }

    #[tokio::test]
    async fn socks5_tcp_and_weighted_rr() {
        let echo = spawn_tcp_echo().await;
        let ctrl = ProxyController::new();
        let port = ctrl
            .start(
                vec![
                    mk_cfg("127.0.0.1", "Primary", 2, None, true),
                    mk_cfg("127.0.0.1", "Secondary", 1, None, true),
                ],
                0,
                false,
                false,
                false,
            )
            .await
            .unwrap();

        for i in 0..3 {
            let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
            s.write_all(b"\x05\x01\x00").await.unwrap();
            let mut resp = [0u8; 2];
            s.read_exact(&mut resp).await.unwrap();
            assert_eq!(&resp, b"\x05\x00");

            let mut req = vec![5, 1, 0, 1];
            req.extend_from_slice(&Ipv4Addr::LOCALHOST.octets());
            req.extend_from_slice(&echo.port().to_be_bytes());
            s.write_all(&req).await.unwrap();
            let mut rep = [0u8; 10];
            s.read_exact(&mut rep).await.unwrap();
            assert_eq!(&rep[..2], b"\x05\x00");

            let msg = format!("msg-{i}");
            s.write_all(msg.as_bytes()).await.unwrap();
            let mut got = vec![0u8; msg.len()];
            s.read_exact(&mut got).await.unwrap();
            assert_eq!(got, msg.as_bytes());
        }

        let st = ctrl.get_status();
        assert_eq!(st.interfaces[0].total_conns, 2);
        assert_eq!(st.interfaces[1].total_conns, 1);
        ctrl.stop();
    }

    #[tokio::test]
    async fn http_connect_tunnel() {
        let echo = spawn_tcp_echo().await;
        let ctrl = ProxyController::new();
        let port = ctrl
            .start(vec![mk_cfg("127.0.0.1", "LinkA", 1, None, true)], 0, false, false, false)
            .await
            .unwrap();

        let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
        let req = format!("CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", echo.port(), echo.port());
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("200 Connection Established"));

        s.write_all(b"tunnel-ok").await.unwrap();
        let mut out = [0u8; 9];
        s.read_exact(&mut out).await.unwrap();
        assert_eq!(&out, b"tunnel-ok");
        ctrl.stop();
    }

    #[tokio::test]
    async fn data_cap_skips_exhausted_interface() {
        let echo = spawn_tcp_echo().await;
        let ctrl = ProxyController::new();
        let port = ctrl
            .start(
                vec![
                    mk_cfg("127.0.0.1", "Capped", 1, Some(8), true),
                    mk_cfg("127.0.0.1", "Backup", 1, Some(0), true),
                ],
                0,
                false,
                false,
                false,
            )
            .await
            .unwrap();

        for _ in 0..3 {
            let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
            let req = format!("CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", echo.port(), echo.port());
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = [0u8; 64];
            let _ = s.read(&mut buf).await.unwrap();
            s.write_all(b"0123456789ab").await.unwrap();
            let mut out = [0u8; 12];
            s.read_exact(&mut out).await.unwrap();
        }

        let st = ctrl.get_status();
        assert!(st.interfaces[0].cap_reached);
        assert_eq!(st.interfaces[0].total_conns, 1);
        assert_eq!(st.interfaces[1].total_conns, 2);
        ctrl.stop();
    }

    #[tokio::test]
    async fn live_toggle_and_csv_export() {
        let ctrl = ProxyController::new();
        let _port = ctrl
            .start(
                vec![
                    mk_cfg("127.0.0.1", "A", 1, None, true),
                    mk_cfg("127.0.0.1", "B", 1, None, true),
                ],
                0,
                false,
                false,
                false,
            )
            .await
            .unwrap();

        ctrl.update_config(
            vec![
                mk_cfg("127.0.0.1", "A", 1, None, false),
                mk_cfg("127.0.0.1", "B", 3, None, true),
            ],
            Some(true),
        );

        let st = ctrl.get_status();
        assert!(!st.interfaces[0].enabled);
        assert_eq!(st.interfaces[1].weight, 3);
        assert!(st.auto_weight);
        let csv = ctrl.export_csv();
        assert!(csv.contains("timestamp,interface,ip,rx_mbps"));
        ctrl.stop();
    }

    #[tokio::test]
    async fn socks5_ipv6_connect() {
        let Ok(listener) = TcpListener::bind("[::1]:0").await else {
            return; // Skip if IPv6 loopback disabled in host
        };
        let echo_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 64];
                    if let Ok(n) = s.read(&mut buf).await {
                        if n > 0 {
                            let _ = s.write_all(&buf[..n]).await;
                        }
                    }
                });
            }
        });

        let ctrl = ProxyController::new();
        let mut cfg = mk_cfg("127.0.0.1", "DualStack", 1, None, true);
        cfg.ipv6 = Some("::1".into());
        let port = ctrl.start(vec![cfg], 0, false, false, false).await.unwrap();

        let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
        s.write_all(b"\x05\x01\x00").await.unwrap();
        let mut resp = [0u8; 2];
        s.read_exact(&mut resp).await.unwrap();
        assert_eq!(&resp, b"\x05\x00");

        let mut req = vec![5, 1, 0, 4];
        req.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        req.extend_from_slice(&echo_port.to_be_bytes());
        s.write_all(&req).await.unwrap();
        let mut rep = [0u8; 10];
        s.read_exact(&mut rep).await.unwrap();
        assert_eq!(&rep[..2], b"\x05\x00");

        s.write_all(b"v6-ok").await.unwrap();
        let mut got = [0u8; 5];
        s.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"v6-ok");
        ctrl.stop();
    }

    #[tokio::test]
    async fn udp_rebind_on_mid_session_update() {
        let udp_echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = udp_echo.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok((n, from)) = udp_echo.recv_from(&mut buf).await {
                let _ = udp_echo.send_to(&buf[..n], from).await;
            }
        });

        let ctrl = ProxyController::new();
        let port = ctrl
            .start(vec![mk_cfg("127.0.0.1", "Primary", 1, None, false)], 0, false, false, false)
            .await
            .unwrap();

        let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
        s.write_all(b"\x05\x01\x00").await.unwrap();
        let mut resp = [0u8; 2];
        s.read_exact(&mut resp).await.unwrap();
        s.write_all(b"\x05\x03\x00\x01\x00\x00\x00\x00\x00\x00").await.unwrap();
        let mut rep = [0u8; 10];
        s.read_exact(&mut rep).await.unwrap();
        let relay_port = u16::from_be_bytes([rep[8], rep[9]]);

        // Enable interface mid-session -> triggers udp_rebind
        ctrl.update_config(vec![mk_cfg("127.0.0.1", "Primary", 1, None, true)], None);
        tokio::time::sleep(Duration::from_millis(40)).await;

        let client_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut pkt = vec![0, 0, 0, 1];
        pkt.extend_from_slice(&Ipv4Addr::LOCALHOST.octets());
        pkt.extend_from_slice(&echo_addr.port().to_be_bytes());
        pkt.extend_from_slice(b"rebind-ok");
        client_udp.send_to(&pkt, format!("127.0.0.1:{relay_port}")).await.unwrap();

        let mut out = [0u8; 64];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), client_udp.recv_from(&mut out))
            .await
            .unwrap()
            .unwrap();
        assert!(out[..n].ends_with(b"rebind-ok"));
        ctrl.stop();
    }

    #[tokio::test]
    async fn auto_failover_drops_and_restores_weight() {
        let core = ServerCore::new(&[mk_cfg("127.0.0.1", "LinkA", 4, None, true)], false);
        let iface = core.interfaces.lock().unwrap()[0].clone();
        assert_eq!(iface.weight.load(Ordering::Relaxed), 4);
        assert!(iface.is_available());

        assert!(core.set_failover(&iface, true));
        assert_eq!(iface.weight.load(Ordering::Relaxed), 0);
        assert!(!iface.is_available());
        assert!(core.rr_pool.lock().unwrap().is_empty());

        assert!(core.set_failover(&iface, false));
        assert_eq!(iface.weight.load(Ordering::Relaxed), 4);
        assert!(iface.is_available());
        assert_eq!(core.rr_pool.lock().unwrap().len(), 4);
    }

    #[test]
    fn routing_strategies_sticky_lowest_ping_backup() {
        let core = ServerCore::new(
            &[
                mk_cfg("127.0.0.1", "SlowPrimary", 5, None, true),
                mk_cfg("127.0.0.2", "FastSecondary", 1, None, true),
            ],
            false,
        );
        {
            let ifaces = core.interfaces.lock().unwrap();
            ifaces[0].latency_ms.store(90, Ordering::Relaxed);
            ifaces[1].latency_ms.store(15, Ordering::Relaxed);
        }

        *core.strategy.lock().unwrap() = "lowest_ping".into();
        let ord = core.next_interface_order_for(Some("example.com"));
        assert_eq!(ord[0].label, "FastSecondary");

        *core.strategy.lock().unwrap() = "backup".into();
        let ord = core.next_interface_order_for(Some("example.com"));
        assert_eq!(ord[0].label, "SlowPrimary");

        *core.strategy.lock().unwrap() = "sticky".into();
        let first = core.next_interface_order_for(Some("bank.example.com"))[0].label.clone();
        for _ in 0..5 {
            assert_eq!(core.next_interface_order_for(Some("bank.example.com"))[0].label, first);
        }
    }

    #[test]
    fn rules_pattern_matching_works() {
        assert!(matches_rule_pattern("*.bank.com", "login.bank.com"));
        assert!(matches_rule_pattern("*.bank.com", "bank.com"));
        assert!(!matches_rule_pattern("*.bank.com", "notbank.com"));
        assert!(matches_rule_pattern("192.168.*", "192.168.1.50"));
        assert!(matches_rule_pattern("zoom.us", "ZOOM.US"));
    }

    #[test]
    fn dns_cache_and_hotplug_new_interfaces() {
        let core = ServerCore::new(&[mk_cfg("127.0.0.1", "Wi-Fi", 2, None, true)], false);
        let ip: IpAddr = "93.184.216.34".parse().unwrap();
        core.record_dns_mappings("Example.COM.", &[ip]);
        assert_eq!(core.lookup_dns_host(&ip).as_deref(), Some("example.com"));

        let added = core.hotplug_new_interfaces(&[
            crate::net::DetectedInterface {
                name: "Wi-Fi".into(),
                index: 1,
                ip: "127.0.0.1".into(),
                ipv6: None,
                description: "Wi-Fi".into(),
                is_virtual: false,
                recommended: true,
            },
            crate::net::DetectedInterface {
                name: "VirtualBox".into(),
                index: 2,
                ip: "192.168.56.1".into(),
                ipv6: None,
                description: "VirtualBox".into(),
                is_virtual: true,
                recommended: false,
            },
            crate::net::DetectedInterface {
                name: "USB 5G".into(),
                index: 3,
                ip: "10.42.0.2".into(),
                ipv6: None,
                description: "USB 5G".into(),
                is_virtual: false,
                recommended: true,
            },
        ]);
        assert_eq!(added, vec!["USB 5G (10.42.0.2)"]);
        assert_eq!(core.interfaces.lock().unwrap().len(), 2);
    }

    #[test]
    fn per_app_rule_matches_exe_names() {
        let core = ServerCore::new(
            &[
                mk_cfg("127.0.0.1", "Wi-Fi", 2, None, true),
                mk_cfg("127.0.0.2", "5G USB", 1, None, true),
            ],
            false,
        );
        *core.rules.lock().unwrap() = vec![
            RoutingRule {
                pattern: "obs64.exe".into(),
                action: "pin".into(),
                target_iface: Some("5G USB".into()),
            },
            RoutingRule {
                pattern: "telemetry_svc.exe".into(),
                action: "block".into(),
                target_iface: None,
            },
        ];

        let r1 = core.find_matching_rule(&["obs64.exe", "live.twitch.tv"]).unwrap();
        let mut ord = core.next_interface_order();
        assert!(core.apply_rule_order(&mut ord, r1));
        assert_eq!(ord[0].label, "5G USB");

        let r2 = core.find_matching_rule(&["telemetry_svc.exe", "example.com"]).unwrap();
        assert!(!core.apply_rule_order(&mut ord, r2));
    }

    #[test]
    fn parse_dns_servers_validates_ipv4_and_falls_back() {
        assert_eq!(
            parse_dns_servers("9.9.9.9, 192.168.1.1, invalid"),
            vec!["9.9.9.9", "192.168.1.1"]
        );
        assert_eq!(parse_dns_servers("not-an-ip"), vec!["1.1.1.1", "8.8.8.8"]);
    }

    #[tokio::test]
    async fn http_proxy_rejects_oversized_request_line() {
        let ctrl = ProxyController::new();
        let port = ctrl
            .start(vec![mk_cfg("127.0.0.1", "Primary", 1, None, true)], 0, false, false, false)
            .await
            .unwrap();
        let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
        let huge = format!("GET http://example.com/{} HTTP/1.1\r\nHost: example.com\r\n\r\n", "a".repeat(12_000));
        let _ = s.write_all(huge.as_bytes()).await;
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).await.unwrap_or(0);
        assert_eq!(n, 0);
        ctrl.stop();
    }
}
