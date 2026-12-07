"""Asyncio SOCKS5 (TCP CONNECT + UDP ASSOCIATE) multi-interface load-balancing engine
with automatic USB/cable hot-plug IP recovery.
"""

import asyncio
from collections import deque
import socket
import struct
import sys
import threading
import time
from dataclasses import dataclass
from urllib.parse import urlsplit

from net_utils import detect_interfaces


@dataclass
class InterfaceStats:
    ip: str
    label: str
    name: str = ""
    description: str = ""
    weight: int = 1
    cap_bytes: int = 0
    enabled: bool = True
    online: bool = True
    rx_bytes: int = 0
    tx_bytes: int = 0
    last_rx_bytes: int = 0
    last_tx_bytes: int = 0
    rx_mbps: float = 0.0
    tx_mbps: float = 0.0
    active_conns: int = 0
    total_conns: int = 0
    failures: int = 0
    consecutive_failures: int = 0
    cooldown_until: float = 0.0
    _cap_logged: bool = False

    @property
    def cap_reached(self) -> bool:
        return self.cap_bytes > 0 and (self.rx_bytes + self.tx_bytes) >= self.cap_bytes

    @property
    def is_available(self) -> bool:
        return self.enabled and self.online and bool(self.ip) and not self.cap_reached


class ClientUdpProtocol(asyncio.DatagramProtocol):
    def __init__(self, relay: "UdpAssociateRelay"):
        self.relay = relay

    def datagram_received(self, data: bytes, addr: tuple[str, int]):
        self.relay.handle_client_datagram(data, addr)


class RemoteUdpProtocol(asyncio.DatagramProtocol):
    def __init__(self, relay: "UdpAssociateRelay", iface: InterfaceStats):
        self.relay = relay
        self.iface = iface

    def datagram_received(self, data: bytes, addr: tuple[str, int]):
        self.relay.handle_remote_datagram(data, addr, self.iface)


class UdpAssociateRelay:
    def __init__(self, server: "DualNetSocks5Server", max_peer_entries: int = 2048):
        self.server = server
        self.max_peer_entries = max(1, max_peer_entries)
        self.client_addr: tuple[str, int] | None = None
        self.client_transport: asyncio.DatagramTransport | None = None
        # Keyed by id(iface) so IP changes on hot-plug keep the same slot
        self.remote_transports: dict[int, tuple[asyncio.DatagramTransport, InterfaceStats, str]] = {}
        self.peer_iface_map: dict[tuple[str, int], int] = {}
        self.loop = asyncio.get_running_loop()

    async def start(self) -> int:
        t_client, _ = await self.loop.create_datagram_endpoint(
            lambda: ClientUdpProtocol(self),
            local_addr=("127.0.0.1", 0),
        )
        self.client_transport = t_client  # type: ignore[assignment]
        local_port = t_client.get_extra_info("sockname")[1]

        for iface in self.server.interfaces:
            await self.bind_interface_socket(iface)
        return local_port

    async def bind_interface_socket(self, iface: InterfaceStats):
        key = id(iface)
        old = self.remote_transports.pop(key, None)
        if old is not None:
            try:
                old[0].close()
            except Exception:
                pass
        if not iface.online or not iface.ip:
            return
        try:
            t_rem, _ = await self.loop.create_datagram_endpoint(
                lambda i=iface: RemoteUdpProtocol(self, i),
                local_addr=(iface.ip, 0),
            )
            self.remote_transports[key] = (t_rem, iface, iface.ip)  # type: ignore[assignment]
        except Exception:
            iface.failures += 1

    def handle_client_datagram(self, data: bytes, addr: tuple[str, int]):
        self.client_addr = addr
        if len(data) < 10 or data[2] != 0:
            return
        atyp = data[3]
        offset = 4
        if atyp == 1:
            if len(data) < offset + 6:
                return
            dst_host = socket.inet_ntoa(data[offset : offset + 4])
            offset += 4
        elif atyp == 3:
            dlen = data[offset]
            offset += 1
            if len(data) < offset + dlen + 2:
                return
            dst_host = data[offset : offset + dlen].decode("utf-8", errors="replace")
            offset += dlen
        else:
            return

        dst_port = struct.unpack("!H", data[offset : offset + 2])[0]
        payload = data[offset + 2 :]

        if atyp == 1:
            self._send_to_peer(dst_host, dst_port, payload)
        else:
            asyncio.create_task(self._resolve_and_send(dst_host, dst_port, payload))

    async def _resolve_and_send(self, host: str, port: int, payload: bytes):
        try:
            infos = await self.loop.getaddrinfo(host, port, family=socket.AF_INET, type=socket.SOCK_DGRAM)
            if infos:
                self._send_to_peer(infos[0][4][0], port, payload)
        except Exception:
            pass

    def _send_to_peer(self, dst_ip: str, dst_port: int, payload: bytes):
        peer = (dst_ip, dst_port)
        iface_key = self.peer_iface_map.get(peer)
        existing = self.remote_transports.get(iface_key) if iface_key is not None else None
        if existing is None or not existing[1].is_available:
            candidates = self.server.next_interface_order()
            if not candidates:
                return
            iface_key = id(candidates[0])
            if peer not in self.peer_iface_map and len(self.peer_iface_map) >= self.max_peer_entries:
                self.peer_iface_map.pop(next(iter(self.peer_iface_map)))
            self.peer_iface_map[peer] = iface_key

        entry = self.remote_transports.get(iface_key)
        if entry is None:
            return
        transport, iface, _ = entry
        try:
            transport.sendto(payload, peer)
            iface.tx_bytes += len(payload)
        except Exception:
            iface.failures += 1

    def handle_remote_datagram(self, data: bytes, addr: tuple[str, int], iface: InterfaceStats):
        if self.client_transport is None or self.client_addr is None:
            return
        try:
            header = b"\x00\x00\x00\x01" + socket.inet_aton(addr[0]) + struct.pack("!H", addr[1])
            self.client_transport.sendto(header + data, self.client_addr)
            iface.rx_bytes += len(data)
        except Exception:
            pass

    def close(self):
        self.server.udp_relays.discard(self)
        if self.client_transport is not None:
            try:
                self.client_transport.close()
            except Exception:
                pass
        for t_rem, _, _ in self.remote_transports.values():
            try:
                t_rem.close()
            except Exception:
                pass
        self.remote_transports.clear()


class DualNetSocks5Server:
    def __init__(self, listen_host: str, listen_port: int, interfaces: list[InterfaceStats]):
        self.listen_host = listen_host
        self.listen_port = listen_port
        self.interfaces = interfaces
        self.udp_relays: set[UdpAssociateRelay] = set()
        self.events: deque[dict] = deque(maxlen=60)
        self._rr_pool: list[int] = []
        self._rr_cursor = 0
        self._build_rr_pool()

    def record_event(self, kind: str, message: str):
        self.events.append({
            "ts": time.strftime("%H:%M:%S"),
            "kind": kind,
            "message": message,
        })

    def _build_rr_pool(self):
        pool: list[int] = []
        for idx, iface in enumerate(self.interfaces):
            if iface.enabled:
                pool.extend([idx] * max(1, iface.weight))
        self._rr_pool = pool

    def update_interfaces_config(self, interfaces_cfg: list[dict]):
        """Update enabled state, weights, and data caps live without dropping existing connections."""
        by_name = {
            (item.get("name") or item.get("label") or ""): item
            for item in interfaces_cfg
            if item.get("name") or item.get("label")
        }
        by_ip = {item["ip"]: item for item in interfaces_cfg if item.get("ip")}
        existing_keys = {i.name or i.label for i in self.interfaces} | {i.ip for i in self.interfaces}

        for iface in self.interfaces:
            item = by_name.get(iface.name) or by_name.get(iface.label) or by_ip.get(iface.ip)
            if not item:
                iface.enabled = False
                continue
            iface.enabled = bool(item.get("enabled", True))
            if "weight" in item:
                iface.weight = max(1, min(5, int(item["weight"])))
            if "max_gb" in item or "cap_bytes" in item:
                max_gb = float(item.get("max_gb") or 0)
                cap_bytes = int(item.get("cap_bytes") or 0)
                if max_gb > 0 and cap_bytes <= 0:
                    cap_bytes = int(max_gb * 1024 * 1024 * 1024)
                iface.cap_bytes = max(0, cap_bytes)

        for item in interfaces_cfg:
            key = item.get("name") or item.get("label") or ""
            ip = item.get("ip", "")
            if not bool(item.get("enabled", True)):
                continue
            if (key and key in existing_keys) or (ip and ip in existing_keys):
                continue
            if not ip:
                continue
            max_gb = float(item.get("max_gb") or 0)
            cap_bytes = int(item.get("cap_bytes") or 0)
            if max_gb > 0 and cap_bytes <= 0:
                cap_bytes = int(max_gb * 1024 * 1024 * 1024)
            new_iface = InterfaceStats(
                ip=ip,
                label=item.get("label") or key or ip,
                name=key or ip,
                description=item.get("description") or "",
                weight=max(1, min(5, int(item.get("weight", 1)))),
                cap_bytes=max(0, cap_bytes),
                enabled=True,
            )
            self.interfaces.append(new_iface)
            for relay in list(self.udp_relays):
                asyncio.create_task(relay.bind_interface_socket(new_iface))

        self._build_rr_pool()

    def next_interface_order(self) -> list[InterfaceStats]:
        available = [i for i in self.interfaces if i.is_available]
        if not available:
            return []
        now = time.monotonic()
        healthy = [i for i in available if now >= i.cooldown_until]
        pool_candidates = healthy if healthy else available
        if not self._rr_pool:
            return pool_candidates
        start_idx = self._rr_pool[self._rr_cursor % len(self._rr_pool)]
        self._rr_cursor += 1
        primary = self.interfaces[start_idx]
        ordered = [primary] if primary in pool_candidates else []
        for iface in pool_candidates:
            if iface is not primary:
                ordered.append(iface)
        if healthy and len(healthy) < len(available):
            for iface in available:
                if iface not in ordered:
                    ordered.append(iface)
        return ordered

    async def refresh_interfaces_loop(self, stop_event: asyncio.Event):
        """Periodically check for USB/cable disconnect & reconnect with new IP."""
        loop = asyncio.get_running_loop()
        while not stop_event.is_set():
            try:
                await asyncio.wait_for(stop_event.wait(), timeout=3.5)
                break
            except asyncio.TimeoutError:
                pass

            try:
                detected = await loop.run_in_executor(None, lambda: detect_interfaces(use_cache=True))
            except Exception:
                continue

            by_name = {d.name: d for d in detected}
            by_desc = {d.description: d for d in detected if d.description}
            by_ip = {d.ip: d for d in detected}

            for iface in self.interfaces:
                match = by_name.get(iface.name) or by_desc.get(iface.description) or by_ip.get(iface.ip)
                if match is None:
                    if iface.online:
                        iface.online = False
                        self.record_event("warn", f"{iface.label} unplugged or offline")
                        for relay in list(self.udp_relays):
                            await relay.bind_interface_socket(iface)
                else:
                    ip_changed = (match.ip != iface.ip) or (not iface.online)
                    iface.ip = match.ip
                    iface.name = match.name
                    iface.online = True
                    if ip_changed:
                        iface.consecutive_failures = 0
                        iface.cooldown_until = 0.0
                        self.record_event("info", f"{iface.label} online at {iface.ip}")
                        for relay in list(self.udp_relays):
                            await relay.bind_interface_socket(iface)

    async def pipe(
        self,
        reader: asyncio.StreamReader,
        writer: asyncio.StreamWriter,
        iface: InterfaceStats,
        is_rx: bool,
        idle_timeout: float = 120.0,
    ):
        try:
            while True:
                data = await asyncio.wait_for(reader.read(262144), timeout=idle_timeout)
                if not data:
                    break
                if is_rx:
                    iface.rx_bytes += len(data)
                else:
                    iface.tx_bytes += len(data)
                if iface.cap_reached and not iface._cap_logged:
                    iface._cap_logged = True
                    self.record_event("warn", f"{iface.label} reached data cap")
                writer.write(data)
                await writer.drain()
        except (ConnectionResetError, BrokenPipeError, asyncio.CancelledError, asyncio.TimeoutError, OSError):
            pass
        finally:
            try:
                writer.close()
            except Exception:
                pass

    @staticmethod
    def _tune_tcp_socket(sock: socket.socket | None):
        if sock is None:
            return
        try:
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_KEEPALIVE, 1)
        except OSError:
            pass

    async def connect_via_interface(self, target_host: str, target_port: int, iface: InterfaceStats, timeout: float = 8.0):
        loop = asyncio.get_running_loop()
        infos = await loop.getaddrinfo(target_host, target_port, family=socket.AF_INET, type=socket.SOCK_STREAM)
        if not infos:
            raise OSError(f"No IPv4 address for {target_host}")

        remote_addr = infos[0][4]
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.setblocking(False)
        self._tune_tcp_socket(sock)
        try:
            sock.bind((iface.ip, 0))
            await asyncio.wait_for(loop.sock_connect(sock, remote_addr), timeout=timeout)
            return await asyncio.open_connection(sock=sock)
        except OSError as exc:
            # WinError 10049 = local IP disappeared (cable unplugged)
            if getattr(exc, "winerror", None) == 10049:
                iface.online = False
            try:
                sock.close()
            except Exception:
                pass
            raise
        except Exception:
            try:
                sock.close()
            except Exception:
                pass
            raise

    async def _open_balanced_connection(self, target_host: str, target_port: int):
        """Try enabled interfaces in weighted order and return (reader, writer, iface) or (None, None, None)."""
        for iface in self.next_interface_order():
            try:
                remote_reader, remote_writer = await self.connect_via_interface(target_host, target_port, iface)
                iface.consecutive_failures = 0
                iface.cooldown_until = 0.0
                iface.active_conns += 1
                iface.total_conns += 1
                return remote_reader, remote_writer, iface
            except Exception:
                iface.failures += 1
                iface.consecutive_failures += 1
                if iface.consecutive_failures >= 3:
                    backoff = min(15.0, float(2 ** (iface.consecutive_failures - 2)))
                    iface.cooldown_until = time.monotonic() + backoff
                    if iface.consecutive_failures == 3:
                        self.record_event("warn", f"{iface.label} entered {int(backoff)}s failure cooldown")
                continue
        return None, None, None

    async def handle_client(self, client_reader: asyncio.StreamReader, client_writer: asyncio.StreamWriter):
        remote_writer = None
        chosen_iface = None
        udp_relay: UdpAssociateRelay | None = None
        self._tune_tcp_socket(client_writer.get_extra_info("socket"))
        try:
            first_byte = await asyncio.wait_for(client_reader.readexactly(1), timeout=10.0)
            if first_byte == b"\x05":
                remote_writer, chosen_iface, udp_relay = await self._handle_socks5(client_reader, client_writer)
            elif first_byte.isalpha():
                remote_writer, chosen_iface = await self._handle_http(first_byte, client_reader, client_writer)
            else:
                client_writer.close()
                return
        except (asyncio.IncompleteReadError, asyncio.TimeoutError, ConnectionResetError, OSError):
            pass
        finally:
            if udp_relay is not None:
                udp_relay.close()
            if chosen_iface is not None:
                chosen_iface.active_conns = max(0, chosen_iface.active_conns - 1)
            for w in (client_writer, remote_writer):
                if w is not None:
                    try:
                        w.close()
                    except Exception:
                        pass

    async def _handle_socks5(
        self, client_reader: asyncio.StreamReader, client_writer: asyncio.StreamWriter
    ):
        remote_writer = None
        chosen_iface = None
        udp_relay: UdpAssociateRelay | None = None

        nmethods = (await asyncio.wait_for(client_reader.readexactly(1), timeout=10.0))[0]
        methods = await asyncio.wait_for(client_reader.readexactly(nmethods), timeout=10.0)
        if 0 not in methods:
            client_writer.write(b"\x05\xff")
            await client_writer.drain()
            return None, None, None

        client_writer.write(b"\x05\x00")
        await client_writer.drain()

        req = await asyncio.wait_for(client_reader.readexactly(4), timeout=10.0)
        ver, cmd, _, atyp = req
        if ver != 5:
            return None, None, None

        if atyp == 1:
            target_host = socket.inet_ntoa(await asyncio.wait_for(client_reader.readexactly(4), timeout=10.0))
        elif atyp == 3:
            dlen = (await asyncio.wait_for(client_reader.readexactly(1), timeout=10.0))[0]
            target_host = (await asyncio.wait_for(client_reader.readexactly(dlen), timeout=10.0)).decode(
                "utf-8", errors="replace"
            )
        elif atyp == 4:
            raw_ip6 = await asyncio.wait_for(client_reader.readexactly(16), timeout=10.0)
            target_host = socket.inet_ntop(socket.AF_INET6, raw_ip6)
        else:
            client_writer.write(b"\x05\x08\x00\x01\x00\x00\x00\x00\x00\x00")
            await client_writer.drain()
            return None, None, None

        target_port = struct.unpack("!H", await asyncio.wait_for(client_reader.readexactly(2), timeout=10.0))[0]

        if cmd == 3:  # UDP ASSOCIATE
            udp_relay = UdpAssociateRelay(self)
            self.udp_relays.add(udp_relay)
            udp_port = await udp_relay.start()
            reply = b"\x05\x00\x00\x01" + socket.inet_aton("127.0.0.1") + struct.pack("!H", udp_port)
            client_writer.write(reply)
            await client_writer.drain()
            while await client_reader.read(1024):
                pass
            return None, None, udp_relay

        if cmd != 1:
            client_writer.write(b"\x05\x07\x00\x01\x00\x00\x00\x00\x00\x00")
            await client_writer.drain()
            return None, None, None

        if atyp == 4:
            client_writer.write(b"\x05\x05\x00\x01\x00\x00\x00\x00\x00\x00")
            await client_writer.drain()
            return None, None, None

        remote_reader, remote_writer, chosen_iface = await self._open_balanced_connection(target_host, target_port)
        if remote_reader is None or remote_writer is None or chosen_iface is None:
            client_writer.write(b"\x05\x05\x00\x01\x00\x00\x00\x00\x00\x00")
            await client_writer.drain()
            return None, None, None

        client_writer.write(b"\x05\x00\x00\x01\x00\x00\x00\x00\x00\x00")
        await client_writer.drain()

        t1 = asyncio.create_task(self.pipe(client_reader, remote_writer, chosen_iface, is_rx=False))
        t2 = asyncio.create_task(self.pipe(remote_reader, client_writer, chosen_iface, is_rx=True))
        await asyncio.gather(t1, t2, return_exceptions=True)
        return remote_writer, chosen_iface, None

    @staticmethod
    def _parse_host_port(authority: str, default_port: int) -> tuple[str, int]:
        authority = authority.strip()
        if authority.startswith("["):
            end = authority.find("]")
            host = authority[1:end] if end != -1 else authority
            rest = authority[end + 1 :] if end != -1 else ""
            port = int(rest[1:]) if rest.startswith(":") and rest[1:].isdigit() else default_port
            return host, port
        if ":" in authority:
            host, port_str = authority.rsplit(":", 1)
            if port_str.isdigit():
                return host, int(port_str)
        return authority, default_port

    async def _handle_http(
        self, first_byte: bytes, client_reader: asyncio.StreamReader, client_writer: asyncio.StreamWriter
    ):
        rest_line = await asyncio.wait_for(client_reader.readuntil(b"\n"), timeout=10.0)
        req_line = (first_byte + rest_line).decode("latin-1").strip()
        parts = req_line.split()
        if len(parts) < 3:
            return None, None
        method, target, version = parts[0].upper(), parts[1], parts[2]

        headers: list[str] = []
        host_header = ""
        for _ in range(64):
            line_bytes = await asyncio.wait_for(client_reader.readuntil(b"\n"), timeout=10.0)
            line = line_bytes.decode("latin-1").rstrip("\r\n")
            if not line:
                break
            low = line.lower()
            if low.startswith("host:"):
                host_header = line.split(":", 1)[1].strip()
            if low.startswith("proxy-connection:") or low.startswith("proxy-authorization:"):
                continue
            headers.append(line)

        if method == "CONNECT":
            target_host, target_port = self._parse_host_port(target, 443)
            remote_reader, remote_writer, chosen_iface = await self._open_balanced_connection(target_host, target_port)
            if remote_reader is None or remote_writer is None or chosen_iface is None:
                client_writer.write(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                await client_writer.drain()
                return None, None
            client_writer.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            await client_writer.drain()
        else:
            parsed = urlsplit(target)
            if parsed.hostname:
                target_host = parsed.hostname
                target_port = parsed.port or 80
            elif host_header:
                target_host, target_port = self._parse_host_port(host_header, 80)
            else:
                client_writer.write(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                await client_writer.drain()
                return None, None

            path_query = parsed.path or "/"
            if parsed.query:
                path_query = f"{path_query}?{parsed.query}"

            remote_reader, remote_writer, chosen_iface = await self._open_balanced_connection(target_host, target_port)
            if remote_reader is None or remote_writer is None or chosen_iface is None:
                client_writer.write(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                await client_writer.drain()
                return None, None

            outbound = f"{method} {path_query} {version}\r\n" + "\r\n".join(headers) + "\r\n\r\n"
            raw_out = outbound.encode("latin-1")
            remote_writer.write(raw_out)
            await remote_writer.drain()
            chosen_iface.tx_bytes += len(raw_out)

        t1 = asyncio.create_task(self.pipe(client_reader, remote_writer, chosen_iface, is_rx=False))
        t2 = asyncio.create_task(self.pipe(remote_reader, client_writer, chosen_iface, is_rx=True))
        await asyncio.gather(t1, t2, return_exceptions=True)
        return remote_writer, chosen_iface


class ProxyController:
    """Thread-safe lifecycle & metrics controller for the Web UI."""

    def __init__(self):
        self._lock = threading.Lock()
        self._thread: threading.Thread | None = None
        self._loop: asyncio.AbstractEventLoop | None = None
        self._stop_event: asyncio.Event | None = None
        self._server_logic: DualNetSocks5Server | None = None
        self.running = False
        self.listen_host = "127.0.0.1"
        self.listen_port = 1080
        self.started_at: float | None = None
        self.last_error: str | None = None
        self._last_sample_time = time.monotonic()
        self.telemetry_log: deque[dict] = deque(maxlen=3600)

    def start(self, interfaces_cfg: list[dict], host: str = "127.0.0.1", port: int = 1080) -> dict:
        self.stop()
        if not interfaces_cfg:
            return {"ok": False, "error": "Select at least one network interface."}

        stats = []
        for item in interfaces_cfg:
            max_gb = float(item.get("max_gb") or 0)
            cap_bytes = int(item.get("cap_bytes") or 0)
            if max_gb > 0 and cap_bytes <= 0:
                cap_bytes = int(max_gb * 1024 * 1024 * 1024)
            stats.append(
                InterfaceStats(
                    ip=item["ip"],
                    label=item.get("label") or item.get("name") or item["ip"],
                    name=item.get("name") or item.get("label") or "",
                    description=item.get("description") or "",
                    weight=int(item.get("weight", 1)),
                    cap_bytes=max(0, cap_bytes),
                )
            )

        ready_ev = threading.Event()
        self.last_error = None
        self.listen_host = host
        self.listen_port = int(port)

        def runner():
            loop = asyncio.new_event_loop()
            asyncio.set_event_loop(loop)
            self._loop = loop
            self._stop_event = asyncio.Event()
            self._server_logic = DualNetSocks5Server(self.listen_host, self.listen_port, stats)
            self.telemetry_log.clear()
            self._server_logic.record_event(
                "info", f"Proxy started on {self.listen_host}:{self.listen_port} ({len(stats)} adapters)"
            )

            async def serve():
                try:
                    srv = await asyncio.start_server(
                        self._server_logic.handle_client, self.listen_host, self.listen_port
                    )
                    self.running = True
                    self.started_at = time.time()
                    self._last_sample_time = time.monotonic()
                    watcher = asyncio.create_task(self._server_logic.refresh_interfaces_loop(self._stop_event))
                    ready_ev.set()
                    async with srv:
                        await self._stop_event.wait()
                    watcher.cancel()
                except Exception as exc:
                    self.last_error = str(exc)
                    self.running = False
                    ready_ev.set()

            try:
                loop.run_until_complete(serve())
            finally:
                self.running = False
                loop.close()

        self._thread = threading.Thread(target=runner, daemon=True)
        self._thread.start()
        ready_ev.wait(timeout=4.0)

        if self.last_error:
            return {"ok": False, "error": self.last_error}
        return {"ok": True, "host": self.listen_host, "port": self.listen_port}

    def stop(self) -> dict:
        with self._lock:
            if self._loop and self._stop_event and self.running:
                self._loop.call_soon_threadsafe(self._stop_event.set)
            if self._thread and self._thread.is_alive():
                self._thread.join(timeout=2.5)
            self.running = False
            self._thread = None
            self._loop = None
            self._stop_event = None
            return {"ok": True}

    def update_config(self, interfaces_cfg: list[dict]) -> dict:
        if not self.running or self._server_logic is None or self._loop is None:
            return {"ok": False, "error": "Proxy is not running."}
        self._loop.call_soon_threadsafe(self._server_logic.update_interfaces_config, interfaces_cfg)
        return {"ok": True}

    def get_status(self) -> dict:
        now = time.monotonic()
        dt = max(0.2, now - self._last_sample_time)
        self._last_sample_time = now

        if not self.running or self._server_logic is None:
            return {
                "running": False,
                "host": self.listen_host,
                "port": self.listen_port,
                "uptime_sec": 0,
                "total_rx_mbps": 0.0,
                "total_tx_mbps": 0.0,
                "total_rx_mbs": 0.0,
                "total_active_conns": 0,
                "interfaces": [],
                "events": [],
                "error": self.last_error,
            }

        iface_list = []
        total_rx_mbps = 0.0
        total_tx_mbps = 0.0
        total_rx_mbs = 0.0
        total_active_conns = 0

        for iface in self._server_logic.interfaces:
            rx_delta = iface.rx_bytes - iface.last_rx_bytes
            tx_delta = iface.tx_bytes - iface.last_tx_bytes
            iface.last_rx_bytes = iface.rx_bytes
            iface.last_tx_bytes = iface.tx_bytes

            iface.rx_mbps = round((rx_delta * 8) / (dt * 1_000_000), 2)
            iface.tx_mbps = round((tx_delta * 8) / (dt * 1_000_000), 2)

            total_rx_mbps += iface.rx_mbps
            total_tx_mbps += iface.tx_mbps
            total_rx_mbs += rx_delta / (dt * 1_048_576)
            total_active_conns += iface.active_conns

            iface_list.append({
                "ip": iface.ip,
                "name": iface.name,
                "label": iface.label,
                "enabled": iface.enabled,
                "online": iface.online,
                "weight": iface.weight,
                "cap_bytes": iface.cap_bytes,
                "cap_reached": iface.cap_reached,
                "cooldown_sec": max(0.0, round(iface.cooldown_until - now, 1)),
                "rx_mbps": iface.rx_mbps,
                "tx_mbps": iface.tx_mbps,
                "rx_bytes": iface.rx_bytes,
                "tx_bytes": iface.tx_bytes,
                "active_conns": iface.active_conns,
                "total_conns": iface.total_conns,
                "failures": iface.failures,
            })

        ts_str = time.strftime("%Y-%m-%d %H:%M:%S")
        for item in iface_list:
            self.telemetry_log.append({
                "timestamp": ts_str,
                "total_rx_mbps": round(total_rx_mbps, 2),
                "total_tx_mbps": round(total_tx_mbps, 2),
                "total_active_conns": total_active_conns,
                **item,
            })

        return {
            "running": True,
            "host": self.listen_host,
            "port": self.listen_port,
            "uptime_sec": int(time.time() - (self.started_at or time.time())),
            "total_rx_mbps": round(total_rx_mbps, 2),
            "total_tx_mbps": round(total_tx_mbps, 2),
            "total_rx_mbs": round(total_rx_mbs, 2),
            "total_active_conns": total_active_conns,
            "interfaces": iface_list,
            "events": list(self._server_logic.events),
            "error": self.last_error,
        }

    def export_csv(self) -> str:
        header = "timestamp,interface,ip,rx_mbps,tx_mbps,rx_bytes,tx_bytes,active_conns,failures,total_rx_mbps,total_tx_mbps\n"
        rows = [
            f"{r['timestamp']},{r['label']},{r['ip']},{r['rx_mbps']},{r['tx_mbps']},{r['rx_bytes']},{r['tx_bytes']},{r['active_conns']},{r['failures']},{r['total_rx_mbps']},{r['total_tx_mbps']}"
            for r in self.telemetry_log
        ]
        return header + "\n".join(rows) + ("\n" if rows else "")
