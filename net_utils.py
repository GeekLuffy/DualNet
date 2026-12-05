"""Network interface discovery and per-interface connectivity testing for Windows."""

import json
import socket
import subprocess
import time
import urllib.request
from dataclasses import dataclass, asdict


VIRTUAL_KEYWORDS = (
    "loopback",
    "net-merge",
    "nordlynx",
    "wintun",
    "wireguard",
    "vethernet",
    "wsl",
    "vmware",
    "virtualbox",
    "hyper-v",
    "tap-",
    "tun",
)


@dataclass
class DetectedInterface:
    name: str
    ip: str
    description: str
    is_virtual: bool
    link_speed: str
    recommended: bool

    def to_dict(self) -> dict:
        return asdict(self)


def detect_interfaces() -> list[DetectedInterface]:
    """Detect active IPv4 network adapters on Windows using PowerShell."""
    ps_script = (
        "Get-NetIPAddress -AddressFamily IPv4 | "
        "Where-Object { $_.IPAddress -ne '127.0.0.1' -and $_.PrefixOrigin -ne 'WellKnown' } | "
        "ForEach-Object { "
        "  $ad = Get-NetAdapter -InterfaceIndex $_.InterfaceIndex -ErrorAction SilentlyContinue; "
        "  [PSCustomObject]@{ "
        "    Name = $_.InterfaceAlias; "
        "    IP = $_.IPAddress; "
        "    Description = if ($ad) { $ad.InterfaceDescription } else { '' }; "
        "    Status = if ($ad) { $ad.Status.ToString() } else { 'Up' }; "
        "    LinkSpeed = if ($ad) { $ad.LinkSpeed } else { '' } "
        "  } "
        "} | ConvertTo-Json -Compress"
    )

    try:
        result = subprocess.run(
            ["powershell", "-NoProfile", "-Command", ps_script],
            capture_output=True,
            text=True,
            timeout=6,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        raw = result.stdout.strip()
        if not raw:
            return []
        data = json.loads(raw)
        if isinstance(data, dict):
            data = [data]

        interfaces: list[DetectedInterface] = []
        for item in data:
            if item.get("Status") not in ("Up", "", None):
                continue
            name = str(item.get("Name", "Unknown"))
            ip = str(item.get("IP", ""))
            desc = str(item.get("Description", ""))
            link_speed = str(item.get("LinkSpeed", ""))
            combined = f"{name} {desc}".lower()
            is_virtual = any(k in combined for k in VIRTUAL_KEYWORDS) or ip.startswith("198.18.")
            interfaces.append(
                DetectedInterface(
                    name=name,
                    ip=ip,
                    description=desc,
                    is_virtual=is_virtual,
                    link_speed=link_speed,
                    recommended=not is_virtual,
                )
            )
        # Put recommended physical interfaces first
        interfaces.sort(key=lambda x: (x.is_virtual, x.name.lower()))
        return interfaces
    except Exception:
        return []


def test_interface_connectivity(ip: str) -> dict:
    """Test TCP latency (1.1.1.1:443) and fetch public IPv4 bound to a specific local IP."""
    t0 = time.perf_counter()
    try:
        with socket.create_connection(("1.1.1.1", 443), timeout=4.0, source_address=(ip, 0)):
            latency_ms = round((time.perf_counter() - t0) * 1000, 1)
    except Exception as exc:
        return {"ok": False, "ip": ip, "error": str(exc), "latency_ms": None, "public_ip": None}

    public_ip = None
    try:
        # Quick HTTP GET to api.ipify.org bound to this interface IP
        with socket.create_connection(("api.ipify.org", 80), timeout=4.0, source_address=(ip, 0)) as s:
            req = b"GET / HTTP/1.1\r\nHost: api.ipify.org\r\nConnection: close\r\n\r\n"
            s.sendall(req)
            resp = b""
            while True:
                chunk = s.recv(1024)
                if not chunk:
                    break
                resp += chunk
            body = resp.split(b"\r\n\r\n", 1)[-1].decode("utf-8", errors="ignore").strip()
            if body and len(body) <= 45:
                public_ip = body
    except Exception:
        pass

    return {
        "ok": True,
        "ip": ip,
        "latency_ms": latency_ms,
        "public_ip": public_ip,
    }
