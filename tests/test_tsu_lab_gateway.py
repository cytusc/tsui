"""Exercise the external adapter launch without root, networking or systemd."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


class AdapterCaptured(Exception):
    pass


class Child:
    pid = 12345

    def __init__(self):
        self.code = None

    def poll(self):
        return self.code

    def terminate(self):
        self.code = 0

    def wait(self, timeout=None):
        return 0

    def kill(self):
        self.code = -9


class Feed:
    status = 200

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False


class LabGatewayTest(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location(
            "lab_gateway_under_test",
            Path(__file__).resolve().parents[1] / "deploy/tsu-lab/gateway_core.py",
        )
        self.gateway = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.gateway)
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.gateway.BASE = self.root
        self.gateway.RUN = self.root
        self.gateway.STATE = self.root / "state.json"
        (self.root / "control_bridge.py").write_text(
            "def run_config(state):\n    return " + repr('mode = "proxy"\n') + "\n",
            encoding="utf-8",
        )

    def capture_launch(self, legacy):
        self.gateway.STATE.write_text(json.dumps({"legacy_config": legacy}), encoding="utf-8")
        launches = []

        def spawn(args, **kwargs):
            if args[0] == self.gateway.ADAPTER:
                launches.append(args)
                raise AdapterCaptured()
            return Child()

        with patch.object(self.gateway.signal, "signal"), \
                patch.object(self.gateway.sp, "Popen", side_effect=spawn), \
                patch.object(self.gateway.sp, "run"), \
                patch.object(self.gateway.urllib.request, "urlopen", return_value=Feed()), \
                patch.object(self.gateway, "status", return_value={"active_valid": True}):
            with self.assertRaises(AdapterCaptured):
                self.gateway.main()
        return launches[0]

    def test_household_adapter_has_explicit_bounded_session_capacity(self):
        args = self.capture_launch('tun = "test-tun"\n')
        self.assertEqual(args.count("--max-sessions"), 1)
        self.assertEqual(args[args.index("--max-sessions") + 1], "1024")
        self.assertEqual(args[args.index("--proxy") + 1], "socks5://127.0.0.1:19360")
        self.assertEqual(args[args.index("--virtual-dns-pool") + 1], "198.19.0.0/16")

    def test_capacity_change_keeps_configured_interface_and_mtu(self):
        args = self.capture_launch('tun = "test-other"\ntun-mtu = 1280\n')
        self.assertEqual(args[args.index("--tun") + 1], "test-other")
        self.assertEqual(args[args.index("--mtu") + 1], "1280")
        self.assertEqual(args[args.index("--max-sessions") + 1], "1024")

    def test_invalid_interface_is_rejected_before_starting_children(self):
        self.gateway.STATE.write_text(
            json.dumps({"legacy_config": 'tun = "invalid/name"\n'}), encoding="utf-8"
        )
        with patch.object(self.gateway.signal, "signal"), \
                patch.object(self.gateway.sp, "Popen") as spawn:
            with self.assertRaisesRegex(RuntimeError, "invalid gateway TUN name"):
                self.gateway.main()
        spawn.assert_not_called()


if __name__ == "__main__":
    unittest.main()
