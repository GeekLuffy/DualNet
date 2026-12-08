<div align="center">

<img src="docs/hero.svg?v=3" alt="DualNet — Multi-WAN Connection Combiner" width="100%"/>

<br/><br/>

[![CI](https://img.shields.io/github/actions/workflow/status/GeekLuffy/DualNet/ci.yml?style=for-the-badge&logo=githubactions&logoColor=white&label=CI)](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/GeekLuffy/DualNet?style=for-the-badge&color=10b981&label=Release)](https://github.com/GeekLuffy/DualNet/releases/latest)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-f97316?style=for-the-badge&logo=rust&logoColor=white)](src-tauri)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0ea5e9?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/GeekLuffy/DualNet/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-3b82f6?style=for-the-badge)](LICENSE)

<h3>Combine Wi-Fi, 5G USB Tethering, and Ethernet into one faster, resilient connection — with zero VPS, zero cloud relays, and zero monthly fees.</h3>

<p>
  <a href="https://github.com/GeekLuffy/DualNet/releases/latest"><strong>Download v2.2.0</strong></a>
  &nbsp;·&nbsp;
  <a href="#how-it-works">How It Works</a>
  &nbsp;·&nbsp;
  <a href="#features">Features</a>
  &nbsp;·&nbsp;
  <a href="#quick-start">Quick Start</a>
  &nbsp;·&nbsp;
  <a href="#building-from-source">Build from Source</a>
</p>

</div>

---

## Why DualNet?

| Capability | **DualNet** | Paid Bonding VPNs | Basic Proxy Scripts |
| :--- | :---: | :---: | :---: |
| **100% Free & Open Source (Zero-VPS)** | ✅ | ❌ Monthly subscription | ✅ |
| **System-Wide Wintun TUN Mode + Custom DNS** | ✅ | ✅ | ❌ |
| **Per-App (`.exe`) & Domain Rules + Live Socket Inspector** | ✅ | ✅ | ❌ |
| **Smart Strategies (`Combine` / `Sticky` / `Low Ping` / `Backup`)** | ✅ | ✅ | ❌ |
| **Built-in Multi-Segment Downloader (Pause & Resume)** | ✅ | ❌ | ❌ |
| **5s Adapter Hotplug & Crash Route/Proxy Recovery** | ✅ | ✅ | ❌ |
| **Native Desktop App (~5 MB Installer, Dark & Light UI)** | ✅ | ✅ | ❌ CLI only |

---

## How It Works

<div align="center">
  <img src="docs/pipeline.svg?v=2" alt="DualNet Multi-WAN Architecture" width="100%"/>
</div>

DualNet runs natively in **Rust + Tokio** on your machine and binds outbound sockets directly to each physical adapter via Windows `IP_UNICAST_IF`. You can switch between **3 routing modes** at any time:

- **`ALL APPS (TUN)`** — System-wide Wintun Layer-3 virtual adapter (auto-prompts Windows UAC) with **RFC1918 LAN bypass**, **IPv6 leak guard**, **configurable DNS** (`1.1.1.1`, `8.8.8.8`, `9.9.9.9`, or local router), DNS domain snooping, and automatic startup orphan-route cleanup.
- **`SYSTEM`** — Automatically configures Windows System Proxy for Chrome, Edge, and Windows HTTP apps (safely reverted on stop, exit, or crash recovery).
- **`APP PROXY`** — Local `127.0.0.1:1080` SOCKS5 (TCP + UDP) & HTTP/HTTPS proxy for qBittorrent, FDM, FoxyProxy, `aria2c`, and `yt-dlp`.
- **5-Second Adapter Hotplug:** Plug in 5G USB tethering mid-session and DualNet automatically adds it to the active pool and rebalances sockets.

---

## Features

### Smart Routing Strategies
| Strategy | Best For | Behavior |
| :--- | :--- | :--- |
| **Combine** | Downloads, browsing, torrents | Splits connections across enabled uplinks by Share weight (`1x–5x`). |
| **Sticky** | Banking, auth, login portals | Hashes destination host so the same site always stays on one IP. |
| **Low Ping** | Voice/video calls, gaming | Routes new connections to whichever uplink has the lowest live RTT. |
| **Backup** | Saving mobile 5G data | Uses your highest-share primary link exclusively until it fails or hits its cap. |

### Multi-Segment Turbo Downloader (`Downloads`)
- **Work-Stealing HTTP Range Splitter:** Paste or drop any direct `http(s)://` file link (`.zip`, `.mkv`, `.iso`, `.exe`, etc.) to split it across Wi-Fi + 5G + Ethernet simultaneously.
- **True Pause & Resume + Safe Filenames:** Pause active downloads without losing progress; remaining byte ranges resume cleanly across currently enabled connections, and duplicate filenames auto-rename (`file (1).ext`) instead of overwriting.
- **Built-in Productivity:** `Enter`-to-download, optional **Clip Watch** for copied archive/installer URLs, custom save folder (`Browse...`), `Retry`, `Remove`, and `Clear Finished`.

### Live Connections Inspector & Per-App / Domain Rules (`Live & Rules`)
- **Live Active Connections:** Real-time socket & TUN TCP/UDP feed (`app.exe · host:port`, assigned uplink, `↓ RX / ↑ TX`, age) with instant search filter and **Reset Connections** to force stale sockets onto newly plugged links.
- **Per-App (`.exe`) & Wildcard Rules:** Match Windows executables (`obs64.exe`, `chrome.exe`, `discord.exe`) or wildcard domains/IPs (`*.bank.com`, `192.168.*`) to **Pin to Connection**, force **Primary Only (No Split)**, or **Block** — via 1-click buttons right on live sockets or preset chips.

### Auto-Failover, In-App Updater & Flagship Telemetry
- **Auto-Failover Health Loop:** Probes enabled connections every 10 seconds; failed links automatically drop to `0x` (`FAILOVER`) and restore their configured weight once healthy.
- **Dark & Light Themes + In-App Update Checker:** Crisp Dark and Light themes featuring an animated **Capacity Split** bar, live routing pipeline, per-card **sparklines**, RTT latency pills, 5-second **Combined Speed Test**, CSV export, tray + launch-on-boot, and automatic GitHub Release update checks in **Settings**.

---

## Quick Start

1. Download the latest release from [**GitHub Releases**](https://github.com/GeekLuffy/DualNet/releases/latest):
   - **`DualNet_2.2.0_x64-setup.exe`** — Recommended Windows installer (NSIS)
   - **`DualNet_2.2.0_x64_en-US.msi`** — Windows MSI installer
   - **`DualNet.exe`** — Portable standalone executable
   - **`SHA256SUMS.txt`** — Verify file integrity (`certutil -hashfile DualNet.exe SHA256`)

> **Windows SmartScreen Note:** Releases are open-source and currently unsigned, so Windows may show *"Windows protected your PC"*. Click **More info → Run anyway** (or verify `SHA256SUMS.txt` / build from source below).
2. Connect two independent internet uplinks (for example, Wi-Fi/Ethernet + phone via **USB Tethering** or Hotspot).
3. Switch both connections **ON** in DualNet, pick **`ALL APPS (TUN)`** (for all apps) or **`SYSTEM`** (for browsers), and click **Start Engine**.
4. To accelerate a single large file download across all connections, paste its direct URL into the **Downloads** tab.

<details>
<summary><strong>Client Presets (APP PROXY Mode — Click to Expand)</strong></summary>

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
  curl -x http://127.0.0.1:1080 https://example.com
  ```

</details>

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
├── docs/               # Animated SVG hero & architecture graphics
├── src-tauri/          # Rust + Tokio proxy engine, Wintun TUN, IP Helper lookup, HTTP Range downloader & Tauri host
├── ui/                 # Modular Dark/Light desktop UI (index.html, styles.css, app.js, charts.js)
├── legacy-python/      # Original zero-dependency Python CLI/Web prototype
└── .github/workflows/  # Cross-platform CI tests + automated Windows Release builds
```

---

## Roadmap & Future Scope

- **DualNet Relay (Optional Self-Hosted QUIC/UDP Mode):** Pair with a user-hosted VPS for packet-level single-socket upload aggregation (OBS live streams) and hitless call failover — keeping Zero-VPS as the default.
- **Persistent Data-Cap History:** Persist daily and monthly GB counters per uplink across restarts.
- **OSS Code Signing (SignPath Foundation):** Signed Windows installers with zero SmartScreen prompts.

---

## Contributing & License

Contributions, bug reports, and feature ideas are welcome—open an [issue](https://github.com/GeekLuffy/DualNet/issues) or submit a pull request.

Released under the [MIT License](LICENSE).
