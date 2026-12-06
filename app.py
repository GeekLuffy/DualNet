"""DualNet Web Dashboard & REST API Server."""

import argparse
import json
import os
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

from net_utils import detect_interfaces, test_interface_connectivity
from proxy_engine import ProxyController

BASE_DIR = Path(__file__).resolve().parent
STATIC_DIR = BASE_DIR / "static"

controller = ProxyController()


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
            self._send_json(res, status=200 if res.get("ok") else 400)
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


def main():
    parser = argparse.ArgumentParser(description="DualNet UI Server")
    parser.add_argument("--ui-port", type=int, default=8787, help="Dashboard web port (default: 8787)")
    parser.add_argument("--no-browser", action="store_true", help="Do not auto-open browser")
    args = parser.parse_args()

    url = f"http://127.0.0.1:{args.ui_port}"
    server = ThreadingHTTPServer(("127.0.0.1", args.ui_port), DualNetHandler)
    print(f"DualNet Dashboard running at {url}")
    print("Press Ctrl+C to quit.")

    if not args.no_browser:
        webbrowser.open(url)

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nShutting down DualNet...")
    finally:
        controller.stop()
        server.server_close()


if __name__ == "__main__":
    main()
