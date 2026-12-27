import unittest

from scripts.yamabiko_release import kernel, resolve


class YamabikoReleaseTest(unittest.TestCase):
    def setUp(self):
        self.digest = "a" * 64
        self.asset = {"name": "yamabiko-312.25-windows-amd64.zip",
                      "digest": "sha256:" + self.digest}
        self.release = {"tag_name": "v312.25", "draft": False, "prerelease": False,
                        "assets": [{"name": "yamabiko-312.25-linux-arm64.tar.gz"}, self.asset]}

    def test_selects_matching_windows_asset(self):
        self.assertEqual(resolve(self.release), ("v312.25", self.digest))
        with self.assertRaises(ValueError):
            resolve(self.release, "v310.34")

    def test_rejects_nonstable_or_ambiguous_release(self):
        for change in ({"draft": True}, {"prerelease": True}, {"tag_name": "v312.25-perf.3"},
                       {"assets": []}, {"assets": [self.asset, self.asset]}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                resolve({**self.release, **change})

    def test_requires_sha256(self):
        for digest in (None, "sha256:abc", "sha256:" + "z" * 64, "sha1:" + self.digest):
            asset = {**self.asset, "digest": digest}
            with self.subTest(digest=digest), self.assertRaises(ValueError):
                resolve({**self.release, "assets": [asset]})

    def test_offline_archive_requires_explicit_version_and_hash(self):
        env = {"YAMABIKO_ZIP": "local.zip", "YAMABIKO_VERSION": "v312.25-perf.3"}
        with self.assertRaises(ValueError):
            kernel(env)
        env["YAMABIKO_SHA256"] = self.digest
        self.assertEqual(kernel(env), ("v312.25-perf.3", self.digest))
