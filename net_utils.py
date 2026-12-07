"""Network interface discovery and per-interface connectivity testing for Windows."""

import ctypes
import json
import socket
import struct
import subprocess
import sys
import time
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


def _build_interface(name: str, ip: str, description: str = "", link_speed: str = "") -> DetectedInterface:
    combined = f"{name} {description}".lower()
    is_virtual = any(k in combined for k in VIRTUAL_KEYWORDS) or ip.startswith("198.18.")
    return DetectedInterface(
        name=name,
        ip=ip,
        description=description,
        is_virtual=is_virtual,
        link_speed=link_speed,
        recommended=not is_virtual,
    )


_cached_sig: tuple[str, ...] | None = None
_cached_interfaces: list[DetectedInterface] = []


def _windows_ipv4_signature() -> tuple[str, ...] | None:
    """Fast zero-subprocess read of active Windows IPv4 addresses via iphlpapi."""
    try:
        iphlp = ctypes.windll.iphlpapi
        size = ctypes.c_ulong(4096)
        buf = ctypes.create_string_buffer(size.value)
        rc = iphlp.GetIpAddrTable(buf, ctypes.byref(size), False)
        if rc == 122:  # ERROR_INSUFFICIENT_BUFFER
            buf = ctypes.create_string_buffer(size.value)
            rc = iphlp.GetIpAddrTable(buf, ctypes.byref(size), False)
        if rc != 0:
            return None
        count = struct.unpack_from("<I", buf.raw, 0)[0]
        ips = sorted(
            socket.inet_ntoa(buf.raw[4 + i * 24 : 8 + i * 24])
            for i in range(count)
            if 8 + i * 24 <= len(buf.raw)
        )
        return tuple(ips)
    except Exception:
        return None


def _detect_windows_interfaces() -> list[DetectedInterface]:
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
            interfaces.append(
                _build_interface(
                    name=str(item.get("Name", "Unknown")),
                    ip=str(item.get("IP", "")),
                    description=str(item.get("Description", "")),
                    link_speed=str(item.get("LinkSpeed", "")),
                )
            )
        interfaces.sort(key=lambda x: (x.is_virtual, x.name.lower()))
        return interfaces
    except Exception:
        return []


def detect_interfaces(use_cache: bool = False) -> list[DetectedInterface]:
    """Detect active IPv4 network adapters on the current OS."""
    global _cached_sig, _cached_interfaces
    if sys.platform == "win32":
        sig = _windows_ipv4_signature()
        if use_cache and sig is not None and sig == _cached_sig:
            return list(_cached_interfaces)
        interfaces = _detect_windows_interfaces()
        if sig is not None:
            _cached_sig = sig
            _cached_interfaces = list(interfaces)
        return interfaces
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
