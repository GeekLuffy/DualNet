# DualNet

[![CI](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml/badge.svg)](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/GeekLuffy/DualNet?color=10b981)](https://github.com/GeekLuffy/DualNet/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Zero-VPS, 100% free & open-source multi-WAN connection combiner and multi-segment downloader for Windows.**

DualNet bonds multiple local internet connections—such as home Wi-Fi or Ethernet alongside USB-tethered 4G/5G mobile data—into a single faster, fault-tolerant pipeline right on your PC, with **no paid VPN subscription or remote VPS required**.

---

## Why DualNet?

- **Zero-VPS & Private:** All traffic stays local on your own network adapters—no third-party cloud relays or monthly fees.
- **Native Rust + Tokio Core:** Async TCP/UDP socket balancing using `IP_UNICAST_IF` interface binding, `TCP_NODELAY`, `SO_KEEPALIVE`, and zero-subprocess adapter discovery (`network-interface`).
- **3 Routing Modes on One Interface:**
  - **`APP PROXY`** — Local `127.0.0.1:1080` SOCKS5 (TCP + UDP) & HTTP/HTTPS proxy for browsers, qBittorrent, FDM, `aria2c`, and `yt-dlp`.
  - **`SYSTEM`** — Automatically configures Windows System Proxy for Chrome, Edge, and Windows HTTP apps (safely reverted on stop/exit).
  - **`ALL APPS (TUN)`** — System-wide Wintun Layer-3 virtual adapter (auto-prompts Windows UAC) to route all PC apps including Telegram, Steam, and desktop clients.

---

## Key Features

### Smart Routing Strategies
Switch strategies live from the **Connections** sidebar:
- **Combine:** Weighted round-robin (`1x–5x` Share) across all enabled connections for maximum aggregate speed.
- **Sticky:** Consistently maps each destination host to the same connection—prevents session logouts on banking, auth, and login portals.
- **Low Ping:** Prefers the connection with the lowest measured RTT latency from live health checks—ideal for voice/video calls and gaming.
- **Backup:** Uses your highest-share primary connection exclusively and only fails over to secondary links if the primary drops or hits its data cap.

### Multi-Segment Turbo Downloader (`Downloads`)
- **Work-Stealing HTTP Range Splitter:** Paste or drop any direct `http(s)://` file link (`.zip`, `.mkv`, `.iso`, `.exe`, etc.) to split it across Wi-Fi + 5G + Ethernet simultaneously.
- **True Pause & Resume:** Pause active downloads without losing progress; remaining byte ranges are preserved and resumed cleanly across currently enabled connections.
- **Built-in Productivity:** `Enter`-to-download, optional **Clip Watch** for copied archive/installer URLs, custom save folder (`Browse...`), `Retry`, `Remove`, and `Clear Finished`.

### Live Connections Inspector & Bypass/Pinning Rules (`Live & Rules`)
- **Live Active Connections:** Real-time view of open sockets and tunnels (`Destination`, assigned `Connection`, `↓ RX / ↑ TX`, and age).
- **Custom Routing Rules:** Match wildcard domains or IPs (e.g., `*.bank.com`, `192.168.*`, `zoom.us`) to **Pin to Connection**, force **Primary Only (No Split)**, or **Block**.

### Auto-Failover & Flagship Telemetry
- **Auto-Failover Health Loop:** Probes enabled connections every 10 seconds; failed links automatically drop to `0x` (`FAILOVER`) and restore their configured weight once healthy.
- **Per-Link Data Caps & Cooldown:** Set a GB cap per connection (`0 = unlimited`) and automatically back off flaky adapters.
- **Dark & Light Themes:** High-contrast Dark and Light themes featuring an animated **Capacity Split** bar, live routing pipeline, per-card **sparklines**, RTT latency pills, 5-second **Combined Speed Test**, CSV telemetry export, and system tray + launch-on-boot support.

---

## Quick Start

1. Download the latest installer from [**GitHub Releases**](https://github.com/GeekLuffy/DualNet/releases/latest):
   - **`DualNet_<ver>_x64-setup.exe`** — Recommended Windows installer
   - **`DualNet_<ver>_x64_en-US.msi`** — MSI installer
   - **`DualNet.exe`** — Portable standalone executable
2. Connect two independent internet links (for example, Wi-Fi/Ethernet + phone via **USB Tethering** or Hotspot).
3. Switch both connections **ON** in DualNet, pick **`ALL APPS (TUN)`** (for all apps) or **`SYSTEM`** (for browsers), and click **Start Engine**.
4. To accelerate a single large file download across all connections, paste its direct URL into the **Downloads** tab.

---

## Client Presets (`APP PROXY` Mode)

- **qBittorrent:** *Options → Connection → Proxy Server* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`, check *Use proxy for peer connections* (*TCP* peer protocol recommended).
- **Free Download Manager (FDM):** *Preferences → Proxy* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`.
- **FoxyProxy:** *Add Proxy* → Type: `SOCKS5` (or `HTTP`), Hostname: `127.0.0.1`, Port: `1080`, No Auth.
- **aria2c:**
  ```bash
  aria2c -x 16 -s 16 --all-proxy=http://127.0.0.1:1080 "https://example.com/file.iso"
  ```
- **yt-dlp (YouTube & streaming sites):**
  ```bash
  yt-dlp --proxy socks5://127.0.0.1:1080 "https://www.youtube.com/watch?v=..."
  ```
- **curl:**
  ```bash
  curl --socks5 127.0.0.1:1080 https://example.com
  ```

---

## Building from Source

Prerequisites: [Rust](https://www.rust-lang.org/tools/install) (MSVC toolchain on Windows; WebKit2GTK on Linux), [Tauri CLI](https://v2.tauri.app/start/prerequisites/), and WebView2 (pre-installed on Windows 10/11).

```bash
# Run unit & integration tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build release binary
cargo build --release --manifest-path src-tauri/Cargo.toml

# Build Windows NSIS / MSI installers
cd src-tauri && cargo tauri build
```

---

## Repository Structure

```text
DualNet/
├── src-tauri/          # Rust + Tokio proxy engine, Wintun TUN, HTTP Range downloader & Tauri host
├── ui/                 # Frameless multi-page Dark/Light desktop UI
├── legacy-python/      # Original zero-dependency Python CLI/Web prototype
└── .github/workflows/  # Cross-platform CI for Rust & Python tests
```

---

## Contributing

Contributions, bug reports, and feature ideas are welcome! Feel free to open an [issue](https://github.com/GeekLuffy/DualNet/issues) or submit a pull request.

## License

Released under the [MIT License](LICENSE).
