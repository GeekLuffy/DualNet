# DualNet

A zero-dependency, local **TCP + UDP SOCKS5** load-balancing proxy and web dashboard for Windows. Combines multiple internet connections (such as home Wi-Fi/Ethernet and USB-tethered 4G/5G mobile data) for multi-connection downloads and torrents.

## Features

- **TCP & UDP SOCKS5 Load Balancing:** Supports both `TCP CONNECT` and `UDP ASSOCIATE` (HTTP/HTTPS, BitTorrent peers, DHT, and `udp://` trackers).
- **Windows Adapter Auto-Detection:** Automatically discovers physical IPv4 adapters and flags virtual/VPN adapters.
- **USB Hot-Plug Recovery:** Periodically refreshes adapter IPs and re-binds TCP/UDP sockets if a USB-tethered phone is unplugged and reconnected.
- **Weighted Routing (`1x–5x`):** Control the connection distribution ratio across active interfaces.
- **Live Web Dashboard:** Dark-mode UI at `http://127.0.0.1:8787` with real-time Rx/Tx Mbps graphing, active connection counts, `Online` / `Unplugged` status badges, and per-interface link testing.
- **Zero External Dependencies:** Built purely on Python 3.11+ standard library (`asyncio`, `http.server`, `socket`).

## Quick Start

1. Connect your network interfaces (e.g., Wi-Fi/Ethernet + Phone USB Tethering). Disconnect any conflicting VPN clients.
2. Run `Start_DualNet.bat` (or `python app.py`).
3. Your browser opens `http://127.0.0.1:8787`.
4. Select the interfaces you want to combine, optionally adjust weights, and click **Start Proxy**.
5. Point your download manager or torrent client (e.g., qBittorrent, Free Download Manager) to SOCKS5 proxy `127.0.0.1:1080`.

## Project Structure

- `app.py` — Web dashboard server and JSON API (`127.0.0.1:8787`)
- `proxy_engine.py` — `asyncio` SOCKS5 TCP/UDP load-balancing engine with hot-plug recovery
- `net_utils.py` — Windows network interface discovery and per-link connectivity testing
- `static/index.html` — Dark-mode dashboard frontend
- `Start_DualNet.bat` — One-click Windows launcher
