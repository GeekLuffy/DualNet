"""DualNet Web Dashboard & REST API Server."""

import argparse
import json
import os
import sys
import threading
import time
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

from net_utils import detect_interfaces, test_interface_connectivity
from proxy_engine import ProxyController

BASE_DIR = Path(__file__).resolve().parent
BUNDLE_DIR = Path(getattr(sys, "_MEIPASS", BASE_DIR))
STATIC_DIR = BUNDLE_DIR / "static"
CONFIG_FILE = BASE_DIR / "config.json"

controller = ProxyController()


def _load_config() -> dict:
    if not CONFIG_FILE.exists():
        return {"port": 1080, "interfaces": {}}
    try:
        data = json.loads(CONFIG_FILE.read_text(encoding="utf-8"))
        if isinstance(data, dict):
            return {
                "port": int(data.get("port", 1080)),
                "interfaces": data.get("interfaces", {}) if isinstance(data.get("interfaces"), dict) else {},
            }
    except Exception:
        pass
    return {"port": 1080, "interfaces": {}}


def _save_config(port: int, state_map: dict | None = None, interfaces_list: list[dict] | None = None):
    cfg = _load_config()
    cfg["port"] = int(port)
    if isinstance(state_map, dict):
        cfg["interfaces"] = state_map
    elif isinstance(interfaces_list, list):
        merged = dict(cfg.get("interfaces", {}))
        for name in merged:
            if isinstance(merged[name], dict):
                merged[name]["enabled"] = False
        for item in interfaces_list:
            key = item.get("name") or item.get("label")
            if not key:
                continue
            merged[key] = {
                "enabled": True,
                "weight": int(item.get("weight", 1)),
                "max_gb": float(item.get("max_gb", 0) or 0),
            }
        cfg["interfaces"] = merged
    try:
        CONFIG_FILE.write_text(json.dumps(cfg, indent=2), encoding="utf-8")
    except Exception:
        pass


class DualNetHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args):
        # Silence per-poll HTTP logs to keep terminal clean
        pass

    def _send_json(self, payload: dict | list, status: int = 200):
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            self.wfile.write(body)
        except (ConnectionAbortedError, ConnectionResetError, BrokenPipeError):
            pass

    def _read_json(self) -> dict:
        length = int(self.headers.get("Content-Length", "0"))
        if length <= 0:
            return {}
        raw = self.rfile.read(length)
        return json.loads(raw.decode("utf-8"))

    def do_GET(self):
        path = urlparse(self.path).path

        if path == "/" or path == "/index.html":
            index_file = STATIC_DIR / "index.html"
            if not index_file.exists():
                self.send_error(404, "index.html not found")
                return
            data = index_file.read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            try:
                self.wfile.write(data)
            except (ConnectionAbortedError, ConnectionResetError, BrokenPipeError):
                pass
            return

        if path == "/api/interfaces":
            ifaces = [i.to_dict() for i in detect_interfaces()]
            self._send_json({"interfaces": ifaces})
            return

        if path == "/api/status":
            self._send_json(controller.get_status())
            return

        if path == "/api/config":
            self._send_json(_load_config())
            return

        if path == "/api/export.csv":
            csv_data = controller.export_csv().encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/csv; charset=utf-8")
            self.send_header("Content-Disposition", 'attachment; filename="dualnet_telemetry.csv"')
            self.send_header("Content-Length", str(len(csv_data)))
            self.end_headers()
            try:
                self.wfile.write(csv_data)
            except (ConnectionAbortedError, ConnectionResetError, BrokenPipeError):
                pass
            return

        self.send_error(404, "Not found")

    def do_POST(self):
        path = urlparse(self.path).path
        try:
            body = self._read_json()
        except Exception:
            self._send_json({"ok": False, "error": "Invalid JSON"}, status=400)
            return

        if path == "/api/start":
            interfaces = body.get("interfaces", [])
            port = int(body.get("port", 1080))
            host = str(body.get("host", "127.0.0.1"))
            res = controller.start(interfaces, host=host, port=port)
            if res.get("ok"):
                _save_config(port, state_map=body.get("config_state"), interfaces_list=interfaces)
            self._send_json(res, status=200 if res.get("ok") else 400)
            return

        if path == "/api/update":
            interfaces = body.get("interfaces", [])
            port = int(body.get("port", 1080))
            _save_config(port, state_map=body.get("config_state"), interfaces_list=interfaces)
            res = controller.update_config(interfaces) if controller.running else {"ok": True}
            self._send_json(res)
            return

        if path == "/api/stop":
            res = controller.stop()
            self._send_json(res)
            return

        if path == "/api/test":
            ip = str(body.get("ip", ""))
            if not ip:
                self._send_json({"ok": False, "error": "Missing IP"}, status=400)
                return
            res = test_interface_connectivity(ip)
            self._send_json(res)
            return

        self.send_error(404, "Not found")


def _run_headless(port: int, ips: list[str] | None):
    if ips:
        chosen = [{"ip": ip, "name": ip, "label": ip, "weight": 1, "max_gb": 0} for ip in ips]
    else:
        cfg = _load_config()
        saved_map = cfg.get("interfaces", {})
        detected = detect_interfaces()
        chosen = []
        for iface in detected:
            saved = saved_map.get(iface.name) if isinstance(saved_map, dict) else None
            enabled = saved.get("enabled", iface.recommended) if isinstance(saved, dict) else iface.recommended
            if not enabled:
                continue
            chosen.append({
                "ip": iface.ip,
                "name": iface.name,
                "description": iface.description,
                "label": iface.name,
                "weight": int(saved.get("weight", 1)) if isinstance(saved, dict) else 1,
                "max_gb": float(saved.get("max_gb", 0)) if isinstance(saved, dict) else 0,
            })
        if port == 1080 and cfg.get("port"):
            port = int(cfg["port"])

    res = controller.start(chosen, host="127.0.0.1", port=port)
    if not res.get("ok"):
        print(f"Failed to start DualNet proxy: {res.get('error')}", file=sys.stderr)
        sys.exit(1)

    print(f"DualNet running headless on 127.0.0.1:{port} (SOCKS5 + HTTP). Press Ctrl+C to quit.")
    try:
        while True:
            time.sleep(2.0)
            st = controller.get_status()
            parts = [
                f"{i['label']}: {i['rx_mbps']:.1f}↓/{i['tx_mbps']:.1f}↑ Mbps ({i['active_conns']} conns)"
                for i in st.get("interfaces", [])
            ]
            print(f"Total {st['total_rx_mbps']:.1f}↓/{st['total_tx_mbps']:.1f}↑ Mbps | " + " | ".join(parts))
    except KeyboardInterrupt:
        print("\nShutting down DualNet...")
    finally:
        controller.stop()


def main():
    parser = argparse.ArgumentParser(description="DualNet Multi-Interface Proxy & Dashboard")
    parser.add_argument("--ui-port", type=int, default=8787, help="Dashboard web port (default: 8787)")
    parser.add_argument("--port", type=int, default=1080, help="Proxy listen port in headless mode (default: 1080)")
    parser.add_argument("--headless", action="store_true", help="Run proxy without web dashboard UI")
    parser.add_argument("--ips", nargs="+", help="Explicit local interface IPs to bind in headless mode")
    parser.add_argument("--tray", action="store_true", help="Run with Windows system tray icon")
    parser.add_argument("--browser", action="store_true", help="Open in web browser instead of native desktop window")
    parser.add_argument("--no-browser", action="store_true", help="Do not auto-open browser in browser mode")
    args = parser.parse_args()

    if args.headless:
        _run_headless(args.port, args.ips)
        return

    url = f"http://127.0.0.1:{args.ui_port}"
    server = ThreadingHTTPServer(("127.0.0.1", args.ui_port), DualNetHandler)

    webview_mod = None
    if not args.browser:
        try:
            import webview as _webview
            webview_mod = _webview
        except ImportError:
            webview_mod = None

    use_tray = (args.tray or getattr(sys, "frozen", False) or webview_mod is not None) and sys.platform == "win32"

    if webview_mod is not None:
        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()

        exiting = False
        win = webview_mod.create_window(
            "DualNet — Multi-WAN Load Balancer",
            url,
            width=1220,
            height=800,
            min_size=(960, 660),
            background_color="#070a0f",
        )

        if use_tray:
            from tray import run_tray

            def on_closing():
                if not exiting:
                    win.hide()
                    return False
                return True

            def trigger_exit():
                nonlocal exiting
                exiting = True
                try:
                    win.destroy()
                except Exception:
                    pass

            win.events.closing += on_closing
            threading.Thread(
                target=run_tray,
                args=(url,),
                kwargs={"on_open": win.show, "on_exit": trigger_exit},
                daemon=True,
            ).start()

        try:
            webview_mod.start(gui="edgechromium" if sys.platform == "win32" else None)
        finally:
            exiting = True
            controller.stop()
            server.shutdown()
            server.server_close()
        return

    print(f"DualNet Dashboard running at {url}")
    print("Press Ctrl+C to quit.")

    if not args.no_browser:
        webbrowser.open(url)

    if use_tray:
        from tray import run_tray

        srv_thread = threading.Thread(target=server.serve_forever, daemon=True)
        srv_thread.start()
        try:
            run_tray(url, on_exit=server.shutdown)
        finally:
            controller.stop()
            server.server_close()
        return

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nShutting down DualNet...")
    finally:
        controller.stop()
        server.server_close()


if __name__ == "__main__":
    main()
