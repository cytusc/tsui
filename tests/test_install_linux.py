import io
import os
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from scripts import install_linux as installer


class InstallTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.units = self.root / "units"
        self.units.mkdir()
        self.bin = self.root / "bin"
        self.config = self.root / "etc"
        for name, path in (("BIN", self.bin), ("CONFIG", self.config), ("UNITS", self.units)):
            binding = patch.object(installer, name, path)
            binding.start()
            self.addCleanup(binding.stop)
        self.package = self.root / "pkg"
        units = self.package / "deploy/systemd"
        units.mkdir(parents=True)
        for name in ("tsubasa-tun", "yamabiko"):
            (self.package / name).write_bytes(b"program")
            (units / (name + ".service")).write_bytes(b"unit")
        (units / "tun.env.example").write_text("TSUBASA_FLAGS=-mode server -streams\n")

    def test_architectures(self):
        self.assertEqual(installer.target("tsui", "aarch64"), "gateway-arm64")
        self.assertEqual(installer.target("tsubasa", "x86_64"), "server-amd64")
        self.assertEqual(installer.target("yamabiko", "arm64"), "client-arm64")
        with self.assertRaises(ValueError):
            installer.target("tsui", "x86_64")

    @patch.object(installer, "run")
    def test_network_requires_one_static_address_and_router(self, run):
        address = "2: eth0 inet 192.168.1.8/24 scope global eth0\n"
        route = Mock(stdout="default via 192.168.1.1 dev eth0\n")
        run.side_effect = [Mock(stdout=address), route]
        self.assertEqual(installer.network(), 'address = "192.168.1.8/24"\nrouter = "192.168.1.1"\n')
        for bad in ("", address * 2, address + "dynamic", address.replace("/24", "/16")):
            run.side_effect = [Mock(stdout=bad), route]
            with self.assertRaises(ValueError):
                installer.network()

    @patch.object(installer, "run")
    def test_gateway_uses_verified_core_and_checks_socket(self, run):
        settings = 'address = "192.168.1.8/24"\nrouter = "192.168.1.1"\n'
        installer.gateway(self.package, self.bin, settings)
        self.assertEqual((self.package / "network.toml").read_text(), settings)
        start, check = run.call_args_list
        self.assertEqual(start.args, ("bash", "install.sh"))
        self.assertEqual(start.kwargs["cwd"], self.package)
        self.assertEqual(start.kwargs["env"]["YAMABIKO"], str(self.bin / "yamabiko"))
        self.assertEqual(check.args, ("systemctl", "is-active", "--quiet", "tsu-web.socket"))

    @patch.object(installer, "preflight")
    @patch.object(installer, "download")
    def test_existing_client_config_blocks_download(self, download, _preflight):
        self.config.mkdir()
        settings = self.config / "yamabiko.toml"
        settings.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            installer.install("yamabiko", [])
        download.assert_not_called()
        self.assertEqual(settings.read_bytes(), b"keep")

    def test_wrong_archive_root_rejected(self):
        package = self.root / "archive.tar.gz"
        with tarfile.open(package, "w:gz") as tar:
            tar.addfile(tarfile.TarInfo("other/file"), io.BytesIO())
        with self.assertRaises(ValueError):
            installer.unpack(package, self.root)
        self.assertFalse((self.root / "other").exists())

    @patch.object(installer, "preflight")
    @patch.object(installer, "download")
    @patch.object(installer, "run")
    @patch("builtins.input", return_value="example.org")
    def test_server_install_and_repeat(self, _input, run, download, _preflight):
        download.return_value = [self.package]
        run.return_value.stdout = b"tsubasa://fixture\n"
        installer.install("tsubasa", [])
        self.assertEqual((self.bin / "tsubasa-tun").read_bytes(), b"program")
        self.assertEqual((self.config / "node.txt").read_bytes(), b"tsubasa://fixture\n")
        settings = (self.config / "tun.env").read_bytes()
        self.assertIn(b"TSUBASA_FLAGS=-mode server -streams", settings)
        if os.name == "posix":
            self.assertEqual((self.config / "node.txt").stat().st_mode & 0o777, 0o600)
        run.assert_any_call("systemctl", "enable", "--now", "tsubasa-tun.service")
        with self.assertRaises(FileExistsError):
            installer.install("tsubasa", [])
        self.assertEqual(download.call_count, 1)
        self.assertEqual((self.config / "tun.env").read_bytes(), settings)

    @patch.object(installer, "run")
    @patch("sys.stdin.isatty", return_value=True)
    @patch("getpass.getpass", return_value="tsubasa://fixture")
    def test_client_passes_node_on_stdin(self, _prompt, _tty, run):
        (self.root / "yamabiko.toml").write_bytes(b"configured")
        configs = installer.client_config(self.package / "yamabiko", self.root)
        self.assertEqual(configs[self.config / "yamabiko.toml"], b"configured")
        self.assertEqual(run.call_args.kwargs["input"], b"tsubasa://fixture\n")
        self.assertNotIn("tsubasa://fixture", str(run.call_args.args))

    @patch("subprocess.run", return_value=Mock(returncode=0))
    @patch.object(installer, "run", side_effect=[None, subprocess.CalledProcessError(1, ["systemctl"])])
    def test_failed_start_removes_only_new_files(self, _run, systemctl):
        self.config.mkdir()
        previous = self.config / "existing"
        previous.write_bytes(b"keep")
        with self.assertRaises(subprocess.CalledProcessError):
            installer.service(self.package, "yamabiko", {self.config / "yamabiko.toml": b"new"})
        systemctl.assert_any_call(["systemctl", "disable", "--now", "yamabiko.service"], check=False)
        self.assertEqual(list(self.config.iterdir()), [previous])
        self.assertEqual(list(self.bin.iterdir()), [])
        self.assertEqual(list(self.units.iterdir()), [])
