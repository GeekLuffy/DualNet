# DualNet

[![CI](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml/badge.svg)](https://github.com/GeekLuffy/DualNet/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A zero-dependency, local **SOCKS5 (TCP + UDP) & HTTP/HTTPS** load-balancing proxy and web dashboard. Combines multiple internet connections (such as home Wi-Fi/Ethernet and USB-tethered 4G/5G mobile data) for multi-connection downloads and torrents without a paid VPN or remote VPS.

## Features

- **SOCKS5 + HTTP/HTTPS on One Port:** Supports SOCKS5 `TCP CONNECT`, SOCKS5 `UDP ASSOCIATE` (DHT, `udp://` trackers, uTP), HTTP `CONNECT` tunnels, and plain HTTP forwarding on `127.0.0.1:1080`.
- **Cross-Platform Adapter Detection:** Auto-detects active IPv4 adapters on **Windows** (with a zero-subprocess `iphlpapi` IPv4 change cache), **Linux** (`ip -j -4 addr show`), and **macOS** (`ifconfig`), flagging virtual/VPN adapters automatically.
- **USB Hot-Plug Recovery:** Automatically detects when a USB-tethered phone disconnects/reconnects with a new IP and re-binds TCP/UDP sockets.
- **Per-Adapter Data Caps & Live Weights (`1x–5x`):** Set a GB cap per adapter (auto-disables the link when reached) and adjust weights live without restarting the proxy.
- **Health-Aware Failover & Low-RAM Tuning:** Sets `TCP_NODELAY`, uses 256 KB pipe buffers with a 120s idle reaper, and applies exponential cooldown on failing interfaces.
- **Headless CLI & Saved Settings:** Run with `--headless` on servers/terminals, or use the web dashboard with `config.json` persistence.
- **Zero Runtime Dependencies:** Built purely on Python 3.11+ standard library (`asyncio`, `http.server`, `socket`).

## Quick Start

1. Connect your network interfaces (e.g., Wi-Fi/Ethernet + Phone USB Tethering). Disconnect any conflicting VPN clients.
2. Run `Start_DualNet.bat` (Windows) or `python app.py` (or `python app.py --headless` for CLI-only mode).
3. Your browser opens `http://127.0.0.1:8787`.
4. Enable the adapters you want to combine, adjust weights/data caps if needed, and click **Start Proxy**.
5. Point your app to `127.0.0.1:1080` (SOCKS5 or HTTP).

## App Presets

- **qBittorrent:** *Options → Connection → Proxy Server* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`, check *Use proxy for peer connections* (and set *Peer connection protocol* to `TCP` if needed).
- **Free Download Manager (FDM):** *Preferences → Proxy* → Type: `SOCKS5`, Host: `127.0.0.1`, Port: `1080`.
- **FoxyProxy (Browser Extension):** *Add Proxy* → Type: `SOCKS5` (or `HTTP`), Hostname: `127.0.0.1`, Port: `1080`.
- **aria2c (multi-connection HTTP/torrent):**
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

## Development & Packaging

Run the test suite:
```bash
python -m unittest discover -s tests -v
```

Build a standalone Windows executable (requires `pip install pyinstaller`):
```bat
build_exe.bat
```

## Project Structure

- `app.py` — Web dashboard server, `config.json` persistence, and REST API (`127.0.0.1:8787`)
- `proxy_engine.py` — `asyncio` SOCKS5 (TCP + UDP) & HTTP/HTTPS load-balancing engine
- `net_utils.py` — Cross-platform network interface discovery and per-link latency/public-IP tester
- `static/index.html` — Dark-mode dashboard frontend
- `tests/` — `unittest` integration and unit tests
- `Start_DualNet.bat` / `build_exe.bat` — Windows launcher and PyInstaller build script

## License

[MIT](LICENSE)
