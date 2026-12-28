import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
from lan import private_wifi, reply, update_access


class DiscoveryTest(unittest.TestCase):
    @patch("lan.subprocess.run")
    def test_nginx_drops_old_subnet_before_reload(self, run):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "config").mkdir()
            rule = root / "config/lan-allow.conf"
            for address in ("192.168.1.80", "10.1.2.3"):
                net = private_wifi(address, "255.255.255.0")
                update_access(root, net)
                self.assertEqual(rule.read_text(), f"allow {net};\n")
            update_access(root, None)
            self.assertNotIn("allow", rule.read_text())
            self.assertEqual([call.args[0][-1] for call in run.call_args_list], ["-t", "reload"] * 3)

    def test_move_and_disconnect(self):
        self.assertEqual(str(private_wifi("10.3.7.91", "255.255.254.0")), "10.3.6.0/23")
        self.assertIsNone(private_wifi("192.168.1.1", "0.0.0.0"))
        self.assertIsNone(private_wifi("203.0.113.1", "255.255.255.0"))

    def test_only_local_exact_queries(self):
        net = private_wifi("192.168.2.51", "255.255.255.0")
        query = b"MeowWave/1 " + bytes(range(16))
        pin = bytes(range(32))
        self.assertEqual(reply(net, "192.168.2.9", query, pin), query + pin)
        self.assertIsNone(reply(net, "192.168.1.9", query, pin))
        self.assertIsNone(reply(net, "192.168.2.9", query + b"x", pin))
        self.assertIsNone(reply(net, "192.168.2.9", b"x" * len(query), pin))
        self.assertIsNone(reply(None, "192.168.2.9", query, pin))
