# DualNet

[![CI](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml/badge.svg)](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A lightweight, native **Tauri + Rust** desktop application that combines multiple internet connections (such as home Wi-Fi or Ethernet alongside USB-tethered 4G/5G mobile data) through a local **SOCKS5 (TCP + UDP) & HTTP/HTTPS** load-balancing proxy—with no paid VPN subscription or remote VPS required.

## Features

- **Native Rust + Tokio Core:** Built with `tokio` async sockets (`TCP_NODELAY`, `SO_KEEPALIVE`, 256 KB pipe buffers, 120s idle reaper) and native OS interface discovery (`network-interface`), eliminating background shell polling.
- **SOCKS5 & HTTP/HTTPS on One Port:** Supports SOCKS5 `TCP CONNECT`, SOCKS5 `UDP ASSOCIATE` (DHT, `udp://` trackers, uTP), HTTP `CONNECT` tunnels, and plain HTTP forwarding on `127.0.0.1:1080`.
- **Three Routing Modes (`PROXY` | `SYS PROXY` | `TUN`):** Run as a local `127.0.0.1:1080` proxy, auto-configure Windows System Proxy (safely reverted on stop/exit), or enable System-Wide Wintun `TUN` mode (auto-prompts Windows UAC elevation).
- **Live Routing Pipeline & 5s Speed Test:** Frameless OLED desktop cockpit featuring an animated multi-WAN routing pipeline, HiDPI Rx/Tx throughput charts with crosshair inspection, a 5-second parallel **Combined Speed Test**, 3-sample TCP RTT + jitter probing, and CSV telemetry export.
- **Per-Adapter Data Caps & Failure Cooldown:** Set a GB cap per uplink (auto-disables the interface when reached), toggle adapters or adjust weights (`1x–5x`) live without restarting, and automatically back off flaky links.
- **System Tray & Config Persistence:** Minimizes to the system tray on close and saves port, adapter selection, weights, and caps automatically.

## Quick Start

1. Download the latest `DualNet.exe` from [GitHub Releases](https://github.com/GeekLuffy/DualNet/releases), or build from source (see below).
2. Connect two independent internet uplinks (for example, home Wi-Fi/Ethernet and a phone via USB tethering). Disconnect any conflicting VPN clients.
3. Enable the physical uplinks you want to combine, optionally set weights or GB data caps, and click **Start Engine**.
4. Configure your download client or browser to use `127.0.0.1:1080`.

## Client Presets

- **qBittorrent:** *Options → Connection → Proxy Server* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`, check *Use proxy for peer connections* (set *Peer connection protocol* to `TCP` if your ISP throttles uTP).
- **Free Download Manager (FDM):** *Preferences → Proxy* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`.
- **FoxyProxy:** *Add Proxy* → Type: `SOCKS5` (or `HTTP`), Hostname: `127.0.0.1`, Port: `1080`.
- **aria2c:**
  ```bash
  aria2c -x 16 -s 16 --all-proxy=http://127.0.0.1:1080 "https://example.com/file.iso"
  ```
- **yt-dlp:**
  ```bash
  yt-dlp --proxy socks5://127.0.0.1:1080 "https://example.com/video"
  ```
- **curl:**
  ```bash
  curl --socks5 127.0.0.1:1080 https://example.com
  curl -x http://127.0.0.1:1080 https://example.com
  ```

## Building from Source

Prerequisites: [Rust](https://www.rust-lang.org/tools/install) (MSVC toolchain on Windows; WebKit2GTK on Linux) and WebView2 (pre-installed on Windows 11).

```bash
# Run tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build release binary
cargo build --release --manifest-path src-tauri/Cargo.toml
```

The compiled executable is output to `src-tauri/target/release/dualnet.exe`.

## Repository Layout

- `src-tauri/` — Rust + Tokio multi-WAN proxy engine, native interface prober, system tray, and Tauri v2 desktop host
- `ui/` — Frameless OLED telemetry frontend
- `legacy-python/` — Original zero-dependency Python CLI/Web implementation (for headless Linux servers or environments without Rust)
- `.github/workflows/` — Cross-platform CI for Rust and legacy Python tests

## License

[MIT](LICENSE)
