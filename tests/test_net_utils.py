"""Unit tests for cross-platform adapter detection and Windows cache fast-path."""

import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import net_utils


class TestNetUtils(unittest.TestCase):
    def test_parse_linux_ip_json(self):
        sample = json.dumps([
            {"ifname": "lo", "operstate": "UNKNOWN", "addr_info": [{"family": "inet", "local": "127.0.0.1"}]},
            {"ifname": "wlan0", "operstate": "UP", "addr_info": [{"family": "inet", "local": "192.168.1.50"}]},
            {"ifname": "usb0", "operstate": "UP", "addr_info": [{"family": "inet", "local": "10.42.0.15"}]},
            {"ifname": "tun0", "operstate": "UP", "addr_info": [{"family": "inet", "local": "10.8.0.2"}]},
            {"ifname": "eth0", "operstate": "DOWN", "addr_info": [{"family": "inet", "local": "192.168.2.10"}]},
        ])
        ifaces = net_utils.parse_linux_ip_json(sample)
        names = [i.name for i in ifaces]
        self.assertEqual(names, ["usb0", "wlan0", "tun0"])
        self.assertTrue(ifaces[0].recommended)
        self.assertTrue(ifaces[2].is_virtual)

    def test_parse_macos_ifconfig(self):
        sample = (
            "lo0: flags=8049<UP,LOOPBACK,RUNNING> mtu 16384\n"
            "\tinet 127.0.0.1 netmask 0xff000000\n"
            "en0: flags=8863<UP,BROADCAST,SMART,RUNNING> mtu 1500\n"
            "\tinet 192.168.1.25 netmask 0xffffff00 broadcast 192.168.1.255\n"
            "utun3: flags=8051<UP,POINTOPOINT,RUNNING> mtu 1380\n"
            "\tinet 10.5.0.2 --> 10.5.0.1 netmask 0xffffffff\n"
        )
        ifaces = net_utils.parse_macos_ifconfig(sample)
        self.assertEqual([i.name for i in ifaces], ["en0", "utun3"])
        self.assertFalse(ifaces[0].is_virtual)
        self.assertTrue(ifaces[1].is_virtual)

    def test_windows_cache_avoids_redundant_powershell(self):
        net_utils._cached_sig = None
        net_utils._cached_interfaces = []
        fake_iface = net_utils.DetectedInterface("Wi-Fi 2", "192.168.29.148", "Intel Wi-Fi", False, "866 Mbps", True)

        with patch.object(net_utils.sys, "platform", "win32"), \
             patch.object(net_utils, "_windows_ipv4_signature", side_effect=[("192.168.29.148",), ("192.168.29.148",), ("10.60.85.235", "192.168.29.148")]), \
             patch.object(net_utils, "_detect_windows_interfaces", return_value=[fake_iface]) as mock_ps:
            net_utils.detect_interfaces(use_cache=True)
            net_utils.detect_interfaces(use_cache=True)
            self.assertEqual(mock_ps.call_count, 1)

            net_utils.detect_interfaces(use_cache=True)
            self.assertEqual(mock_ps.call_count, 2)


if __name__ == "__main__":
    unittest.main()
