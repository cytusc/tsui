import hashlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts.prepare_deploy import plan, prepare


class DeploymentTest(unittest.TestCase):
    @patch("scripts.prepare_deploy.release_asset")
    def test_gateway_and_server_use_the_same_requested_tag(self, release):
        release.return_value = ("tag", "asset", "digest")
        tag = "v312.25-perf.3"
        gateway = plan("gateway-arm64", kernel=tag)
        server = plan("server-amd64", kernel=tag)
        self.assertEqual([a[0] for a in gateway + server],
                         ["cytusc/tsui", "cytusc/yamabiko", "cytusc/tsubasa"])
        self.assertEqual([call.args[1] for call in release.call_args_list], [None, tag, tag])
        self.assertEqual(release.call_args.args[2], "tsubasa-{version}-linux-amd64.tar.gz")

    @patch("scripts.prepare_deploy.release_asset")
    def test_defaults_and_invalid_combinations(self, release):
        release.return_value = ("tag", "asset", "digest")
        self.assertEqual(len(plan("windows-x64")), 1)
        self.assertEqual(plan("gateway-arm64")[1][0], "AFK-in-RL/yamabiko")
        self.assertEqual(plan("server-arm64")[0][0], "cytusc/tsubasa")
        self.assertEqual(plan("client-amd64")[0][0], "cytusc/yamabiko")
        self.assertEqual(plan("client-arm64", kernel="official")[0][0], "AFK-in-RL/yamabiko")
        with self.assertRaises(ValueError):
            plan("client-arm64", tsui="v0.2.10")
        with self.assertRaises(ValueError):
            plan("server-arm64", kernel="official")
        with self.assertRaises(ValueError):
            plan("windows-x64", kernel="custom")

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dest = Path(temp.name) / "packages"
        self.digest = hashlib.sha256(b"archive").hexdigest()
        self.assets = [("cytusc/tsui", "v0.2.9", "ui.tar.gz", self.digest),
                       ("cytusc/yamabiko", "v312.25-perf.3", "core.tar.gz", self.digest)]

    @patch("scripts.prepare_deploy.urllib.request.urlopen")
    def test_publish_only_complete_verified_directory(self, get):
        get.side_effect = [io.BytesIO(b"archive"), io.BytesIO(b"archive")]
        prepare(self.assets, self.dest)
        self.assertEqual((self.dest / "SHA256SUMS").read_text().splitlines(),
                         [f"{self.digest}  ui.tar.gz", f"{self.digest}  core.tar.gz"])
        with self.assertRaises(FileExistsError):
            prepare(self.assets, self.dest)
        self.assertEqual(get.call_count, 2)

    @patch("scripts.prepare_deploy.urllib.request.urlopen")
    def test_partial_download_or_wrong_digest_leaves_no_output(self, get):
        for failure in (OSError("interrupted"), io.BytesIO(b"changed")):
            get.side_effect = [io.BytesIO(b"archive"), failure]
            with self.assertRaises((OSError, ValueError)):
                prepare(self.assets, self.dest)
            self.assertEqual(list(self.dest.parent.iterdir()), [])
