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


def parse_linux_ip_json(raw: str) -> list[DetectedInterface]:
    """Parse `ip -j -4 addr show` JSON output into DetectedInterface list."""
    if not raw.strip():
        return []
    data = json.loads(raw)
    interfaces: list[DetectedInterface] = []
    for entry in data:
        name = str(entry.get("ifname", "unknown"))
        oper = str(entry.get("operstate", "")).upper()
        if oper == "DOWN":
            continue
        for addr in entry.get("addr_info", []):
            if addr.get("family") != "inet":
                continue
            ip = str(addr.get("local", ""))
            if not ip or ip == "127.0.0.1":
                continue
            interfaces.append(_build_interface(name=name, ip=ip, description=name))
    interfaces.sort(key=lambda x: (x.is_virtual, x.name.lower()))
    return interfaces


def _detect_linux_interfaces() -> list[DetectedInterface]:
    try:
        res = subprocess.run(["ip", "-j", "-4", "addr", "show"], capture_output=True, text=True, timeout=4)
        return parse_linux_ip_json(res.stdout)
    except Exception:
        return []


def parse_macos_ifconfig(raw: str) -> list[DetectedInterface]:
    """Parse macOS `ifconfig` output into DetectedInterface list."""
    interfaces: list[DetectedInterface] = []
    current_name = ""
    is_up = False
    for line in raw.splitlines():
        if line and not line[0].isspace() and ":" in line:
            current_name = line.split(":", 1)[0].strip()
            is_up = "UP" in line
        elif current_name and is_up and line.lstrip().startswith("inet "):
            parts = line.split()
            if len(parts) >= 2:
                ip = parts[1]
                if ip != "127.0.0.1":
                    interfaces.append(_build_interface(name=current_name, ip=ip, description=current_name))
    interfaces.sort(key=lambda x: (x.is_virtual, x.name.lower()))
    return interfaces


def _detect_macos_interfaces() -> list[DetectedInterface]:
    try:
        res = subprocess.run(["ifconfig"], capture_output=True, text=True, timeout=4)
        return parse_macos_ifconfig(res.stdout)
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
    if sys.platform.startswith("linux"):
        return _detect_linux_interfaces()
    if sys.platform == "darwin":
        return _detect_macos_interfaces()
    return []


def test_interface_connectivity(ip: str, samples: int = 3) -> dict:
    """Test multi-sample TCP latency + jitter (1.1.1.1:443) and fetch public IPv4."""
    rtts: list[float] = []
    last_err = ""
    for _ in range(max(1, samples)):
        t0 = time.perf_counter()
        try:
            with socket.create_connection(("1.1.1.1", 443), timeout=3.5, source_address=(ip, 0)):
                rtts.append((time.perf_counter() - t0) * 1000.0)
        except Exception as exc:
            last_err = str(exc)

    if not rtts:
        return {"ok": False, "ip": ip, "error": last_err, "latency_ms": None, "jitter_ms": None, "public_ip": None}

    latency_ms = round(sum(rtts) / len(rtts), 1)
    if len(rtts) >= 2:
        diffs = [abs(rtts[i] - rtts[i - 1]) for i in range(1, len(rtts))]
        jitter_ms = round(sum(diffs) / len(diffs), 1)
    else:
        jitter_ms = 0.0

    public_ip = None
    try:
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
        "jitter_ms": jitter_ms,
        "public_ip": public_ip,
    }
