"""Unit and integration tests for DualNet's SOCKS5 TCP/UDP proxy engine."""

import asyncio
import socket
import struct
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from proxy_engine import DualNetSocks5Server, InterfaceStats, UdpAssociateRelay


class _EchoUdpProtocol(asyncio.DatagramProtocol):
    def connection_made(self, transport):
        self.transport = transport

    def datagram_received(self, data: bytes, addr):
        self.transport.sendto(data, addr)


class _ClientUdpProtocol(asyncio.DatagramProtocol):
    def __init__(self, future: asyncio.Future):
        self.future = future

    def datagram_received(self, data: bytes, addr):
        if not self.future.done():
            self.future.set_result(data)


async def _handle_tcp_echo(reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
    try:
        while True:
            data = await reader.read(4096)
            if not data:
                break
            writer.write(data)
            await writer.drain()
    finally:
        writer.close()


class TestDualNetSocks5(unittest.IsolatedAsyncioTestCase):
    async def test_tcp_connect_and_weighted_round_robin(self):
        echo_srv = await asyncio.start_server(_handle_tcp_echo, "127.0.0.1", 0)
        echo_port = echo_srv.sockets[0].getsockname()[1]

        iface_a = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=2)
        iface_b = InterfaceStats(ip="127.0.0.1", label="Secondary", name="Secondary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface_a, iface_b])
        proxy_srv = await asyncio.start_server(proxy.handle_client, "127.0.0.1", 0)
        proxy_port = proxy_srv.sockets[0].getsockname()[1]

        try:
            for i in range(3):
                reader, writer = await asyncio.open_connection("127.0.0.1", proxy_port)
                # SOCKS5 greeting: ver=5, 1 method, no-auth(0)
                writer.write(b"\x05\x01\x00")
                await writer.drain()
                self.assertEqual(await reader.readexactly(2), b"\x05\x00")

                # CONNECT to 127.0.0.1:echo_port
                req = b"\x05\x01\x00\x01" + socket.inet_aton("127.0.0.1") + struct.pack("!H", echo_port)
                writer.write(req)
                await writer.drain()
                resp = await reader.readexactly(10)
                self.assertEqual(resp[:2], b"\x05\x00")

                payload = f"ping-{i}".encode()
                writer.write(payload)
                await writer.drain()
                self.assertEqual(await reader.readexactly(len(payload)), payload)

                writer.close()
                await writer.wait_closed()

            self.assertEqual(iface_a.total_conns, 2)
            self.assertEqual(iface_b.total_conns, 1)
            self.assertGreater(iface_a.rx_bytes, 0)
            self.assertGreater(iface_b.tx_bytes, 0)
        finally:
            proxy_srv.close()
            await proxy_srv.wait_closed()
            echo_srv.close()
            await echo_srv.wait_closed()

    async def test_udp_associate_relay(self):
        loop = asyncio.get_running_loop()
        echo_transport, _ = await loop.create_datagram_endpoint(
            _EchoUdpProtocol, local_addr=("127.0.0.1", 0)
        )
        echo_port = echo_transport.get_extra_info("sockname")[1]

        iface = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface])
        proxy_srv = await asyncio.start_server(proxy.handle_client, "127.0.0.1", 0)
        proxy_port = proxy_srv.sockets[0].getsockname()[1]

        ctrl_writer = None
        client_udp_transport = None
        try:
            ctrl_reader, ctrl_writer = await asyncio.open_connection("127.0.0.1", proxy_port)
            ctrl_writer.write(b"\x05\x01\x00")
            await ctrl_writer.drain()
            self.assertEqual(await ctrl_reader.readexactly(2), b"\x05\x00")

            # UDP ASSOCIATE (cmd=3)
            ctrl_writer.write(b"\x05\x03\x00\x01\x00\x00\x00\x00\x00\x00")
            await ctrl_writer.drain()
            resp = await ctrl_reader.readexactly(10)
            self.assertEqual(resp[:2], b"\x05\x00")
            relay_port = struct.unpack("!H", resp[8:10])[0]

            recv_future = loop.create_future()
            client_udp_transport, _ = await loop.create_datagram_endpoint(
                lambda: _ClientUdpProtocol(recv_future), local_addr=("127.0.0.1", 0)
            )
            pkt = (
                b"\x00\x00\x00\x01"
                + socket.inet_aton("127.0.0.1")
                + struct.pack("!H", echo_port)
                + b"udp-hello"
            )
            client_udp_transport.sendto(pkt, ("127.0.0.1", relay_port))
            echoed = await asyncio.wait_for(recv_future, timeout=3.0)
            self.assertTrue(echoed.endswith(b"udp-hello"))
            self.assertGreater(iface.tx_bytes, 0)
            self.assertGreater(iface.rx_bytes, 0)
        finally:
            if client_udp_transport is not None:
                client_udp_transport.close()
            if ctrl_writer is not None:
                ctrl_writer.close()
                await ctrl_writer.wait_closed()
            proxy_srv.close()
            await proxy_srv.wait_closed()
            echo_transport.close()

    async def test_data_cap_skips_exhausted_interface(self):
        echo_srv = await asyncio.start_server(_handle_tcp_echo, "127.0.0.1", 0)
        echo_port = echo_srv.sockets[0].getsockname()[1]

        capped = InterfaceStats(ip="127.0.0.1", label="Mobile", name="Mobile", weight=1, cap_bytes=10)
        backup = InterfaceStats(ip="127.0.0.1", label="Fiber", name="Fiber", weight=1, cap_bytes=0)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [capped, backup])
        proxy_srv = await asyncio.start_server(proxy.handle_client, "127.0.0.1", 0)
        proxy_port = proxy_srv.sockets[0].getsockname()[1]

        try:
            for _ in range(3):
                reader, writer = await asyncio.open_connection("127.0.0.1", proxy_port)
                writer.write(b"\x05\x01\x00")
                await writer.drain()
                await reader.readexactly(2)

                req = b"\x05\x01\x00\x01" + socket.inet_aton("127.0.0.1") + struct.pack("!H", echo_port)
                writer.write(req)
                await writer.drain()
                await reader.readexactly(10)

                payload = b"0123456789ab"  # 12 bytes (> 10 byte cap)
                writer.write(payload)
                await writer.drain()
                self.assertEqual(await reader.readexactly(len(payload)), payload)
                writer.close()
                await writer.wait_closed()

            self.assertTrue(capped.cap_reached)
            self.assertEqual(capped.total_conns, 1)
            self.assertEqual(backup.total_conns, 2)
        finally:
            proxy_srv.close()
            await proxy_srv.wait_closed()
            echo_srv.close()
            await echo_srv.wait_closed()

    async def test_udp_peer_map_pruning(self):
        iface = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface])
        relay = UdpAssociateRelay(proxy, max_peer_entries=3)
        await relay.start()
        try:
            for port in range(40001, 40006):
                relay._send_to_peer("127.0.0.1", port, b"hi")
            self.assertEqual(len(relay.peer_iface_map), 3)
            self.assertNotIn(("127.0.0.1", 40001), relay.peer_iface_map)
            self.assertIn(("127.0.0.1", 40005), relay.peer_iface_map)
        finally:
            relay.close()

    async def test_http_connect_tunnel(self):
        echo_srv = await asyncio.start_server(_handle_tcp_echo, "127.0.0.1", 0)
        echo_port = echo_srv.sockets[0].getsockname()[1]

        iface_a = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        iface_b = InterfaceStats(ip="127.0.0.1", label="Secondary", name="Secondary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface_a, iface_b])
        proxy_srv = await asyncio.start_server(proxy.handle_client, "127.0.0.1", 0)
        proxy_port = proxy_srv.sockets[0].getsockname()[1]

        try:
            for i in range(2):
                reader, writer = await asyncio.open_connection("127.0.0.1", proxy_port)
                writer.write(
                    f"CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\nHost: 127.0.0.1:{echo_port}\r\n\r\n".encode()
                )
                await writer.drain()
                status_line = await reader.readuntil(b"\r\n\r\n")
                self.assertIn(b"200 Connection Established", status_line)

                payload = f"tunnel-{i}".encode()
                writer.write(payload)
                await writer.drain()
                self.assertEqual(await reader.readexactly(len(payload)), payload)
                writer.close()
                await writer.wait_closed()

            self.assertEqual(iface_a.total_conns, 1)
            self.assertEqual(iface_b.total_conns, 1)
        finally:
            proxy_srv.close()
            await proxy_srv.wait_closed()
            echo_srv.close()
            await echo_srv.wait_closed()

    async def test_plain_http_forwarding(self):
        async def handle_http_origin(reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
            try:
                req = await reader.readuntil(b"\r\n\r\n")
                self.assertTrue(req.startswith(b"GET /hello?x=1 HTTP/1.1\r\n"))
                self.assertNotIn(b"Proxy-Connection", req)
                body = b"hello-dualnet"
                writer.write(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\n" + body
                )
                await writer.drain()
            finally:
                writer.close()

        origin_srv = await asyncio.start_server(handle_http_origin, "127.0.0.1", 0)
        origin_port = origin_srv.sockets[0].getsockname()[1]

        iface = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface])
        proxy_srv = await asyncio.start_server(proxy.handle_client, "127.0.0.1", 0)
        proxy_port = proxy_srv.sockets[0].getsockname()[1]

        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", proxy_port)
            writer.write(
                (
                    f"GET http://127.0.0.1:{origin_port}/hello?x=1 HTTP/1.1\r\n"
                    f"Host: 127.0.0.1:{origin_port}\r\n"
                    "Proxy-Connection: keep-alive\r\n"
                    "Connection: close\r\n\r\n"
                ).encode()
            )
            await writer.drain()
            resp = await reader.read()
            self.assertIn(b"HTTP/1.1 200 OK", resp)
            self.assertTrue(resp.endswith(b"hello-dualnet"))
            self.assertEqual(iface.total_conns, 1)
            writer.close()
            await writer.wait_closed()
        finally:
            proxy_srv.close()
            await proxy_srv.wait_closed()
            origin_srv.close()
            await origin_srv.wait_closed()

    async def test_live_weight_and_cap_update(self):
        iface_a = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        iface_b = InterfaceStats(ip="127.0.0.1", label="Secondary", name="Secondary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface_a, iface_b])

        proxy.update_interfaces_config([
            {"name": "Primary", "weight": 3, "max_gb": 0},
            {"name": "Secondary", "weight": 1, "cap_bytes": 50},
        ])
        self.assertEqual(iface_a.weight, 3)
        self.assertEqual(iface_b.cap_bytes, 50)
        picks = [proxy.next_interface_order()[0].name for _ in range(4)]
        self.assertEqual(picks.count("Primary"), 3)
        self.assertEqual(picks.count("Secondary"), 1)

    async def test_failure_cooldown_skips_flaky_interface(self):
        echo_srv = await asyncio.start_server(_handle_tcp_echo, "127.0.0.1", 0)
        echo_port = echo_srv.sockets[0].getsockname()[1]

        flaky = InterfaceStats(ip="192.0.2.1", label="Flaky", name="Flaky", weight=1)
        healthy = InterfaceStats(ip="127.0.0.1", label="Healthy", name="Healthy", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [flaky, healthy])

        try:
            # 3 failed connection attempts on flaky interface put it into cooldown
            for _ in range(3):
                flaky.failures += 1
                flaky.consecutive_failures += 1
            flaky.cooldown_until = time.monotonic() + 10.0

            # Force _rr_cursor to point at flaky first; next_interface_order must still pick healthy first
            proxy._rr_cursor = 0
            ordered = proxy.next_interface_order()
            self.assertEqual(ordered[0].name, "Healthy")
            self.assertEqual(ordered[1].name, "Flaky")

            r, w, chosen = await proxy._open_balanced_connection("127.0.0.1", echo_port)
            self.assertIsNotNone(chosen)
            self.assertEqual(chosen.name, "Healthy")
            w.close()
            await w.wait_closed()
        finally:
            echo_srv.close()
            await echo_srv.wait_closed()

    async def test_pipe_idle_timeout_closes_stalled_connection(self):
        async def stalled_handler(reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
            await asyncio.sleep(0.3)
            writer.close()

        stalled_srv = await asyncio.start_server(stalled_handler, "127.0.0.1", 0)
        port = stalled_srv.sockets[0].getsockname()[1]
        iface = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary")
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface])

        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            await proxy.pipe(reader, writer, iface, is_rx=True, idle_timeout=0.05)
            self.assertTrue(writer.is_closing())
        finally:
            stalled_srv.close()
            await stalled_srv.wait_closed()

    async def test_live_toggle_enable_disable(self):
        iface_a = InterfaceStats(ip="127.0.0.1", label="Primary", name="Primary", weight=1)
        iface_b = InterfaceStats(ip="127.0.0.1", label="Secondary", name="Secondary", weight=1)
        proxy = DualNetSocks5Server("127.0.0.1", 0, [iface_a, iface_b])

        proxy.update_interfaces_config([
            {"name": "Primary", "ip": "127.0.0.1", "enabled": False, "weight": 1},
            {"name": "Secondary", "ip": "127.0.0.1", "enabled": True, "weight": 1},
        ])
        picks = [proxy.next_interface_order()[0].name for _ in range(3)]
        self.assertEqual(picks, ["Secondary", "Secondary", "Secondary"])

        proxy.update_interfaces_config([
            {"name": "Primary", "ip": "127.0.0.1", "enabled": True, "weight": 1},
            {"name": "Secondary", "ip": "127.0.0.1", "enabled": True, "weight": 1},
        ])
        picks_after = [proxy.next_interface_order()[0].name for _ in range(2)]
        self.assertEqual(set(picks_after), {"Primary", "Secondary"})

    async def test_event_log_and_csv_export(self):
        from proxy_engine import ProxyController
        ctrl = ProxyController()
        res = ctrl.start([{"ip": "127.0.0.1", "name": "Loop", "label": "Loop", "weight": 1}], port=0)
        try:
            self.assertTrue(res["ok"])
            st = ctrl.get_status()
            self.assertTrue(any("Proxy started" in e["message"] for e in st["events"]))
            csv_out = ctrl.export_csv()
            self.assertIn("timestamp,interface,ip,rx_mbps", csv_out)
            self.assertIn("Loop,127.0.0.1", csv_out)
        finally:
            ctrl.stop()


if __name__ == "__main__":
    unittest.main()
