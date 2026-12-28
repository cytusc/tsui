import hashlib
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import release


class SyncTests(unittest.TestCase):
    def test_fast_forward_main_with_and_without_worktree(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dev, main, remote = root / 'dev', root / 'main', root / 'remote.git'
            git = release.git
            git(root, 'init', '-q', '--bare', str(remote))
            git(root, 'init', '-q', '-b', 'dev', str(dev))
            git(dev, 'remote', 'add', 'origin', str(remote))
            git(dev, 'config', 'user.name', 'Release test')
            git(dev, 'config', 'user.email', 'release@example.invalid')
            git(dev, 'commit', '-qm', 'base', '--allow-empty')
            git(dev, 'branch', 'main')
            git(dev, 'push', '-q', 'origin', 'main')
            for checked_out in (False, True):
                before = git(remote, 'rev-parse', 'main')
                git(dev, 'commit', '-qm', 'candidate', '--allow-empty')
                sha = git(dev, 'rev-parse', 'dev')
                candidates = [('tsui', 'v1.0.0', sha, dev, 'origin', None)]
                refs = [(sha, sha), (before, sha)]
                if checked_out:
                    git(dev, 'worktree', 'add', '-q', str(main), 'main')
                    note = main / 'untracked'
                    note.touch()
                    with patch.object(release, 'remote_refs', side_effect=refs), self.assertRaises(ValueError):
                        release.sync_main(candidates)
                    self.assertEqual(git(remote, 'rev-parse', 'main'), before)
                    note.unlink()
                with patch.object(release, 'remote_refs', side_effect=refs):
                    release.sync_main(candidates)
                self.assertEqual(git(dev, 'rev-parse', 'main'), sha)
                self.assertEqual(git(remote, 'rev-parse', 'main'), sha)


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.serv = '1' * 40
        self.client = '2' * 40
        self.tag = 'v313.05-perf.2'
        def mock(name):
            binding = patch.object(release, name)
            self.addCleanup(binding.stop)
            return binding.start()

        self.check_source = mock('check_source')
        self.check_ci = mock('check_ci')
        self.git = mock('git')
        self.verify = mock('verify')
        self.remote_refs = mock('remote_refs')
        self.remote_refs.side_effect = [(self.serv, None), (self.client, None)]

    def invoke(self, *args):
        with patch.object(sys, 'argv', ['release', '--perf', self.tag, *args]):
            release.main()

    def test_read_only_by_default(self):
        self.invoke()
        self.git.assert_not_called()
        self.verify.assert_not_called()
        self.assertEqual(self.check_ci.call_count, 2)
        self.assertEqual(self.check_source.call_args.args[-1], self.serv)

    def test_invalid_second_candidate_prevents_any_push(self):
        self.check_ci.side_effect = [None, ValueError('CI incomplete')]
        with self.assertRaises(SystemExit):
            self.invoke('--publish')
        self.git.assert_not_called()

    def test_never_overwrite_public_tag(self):
        self.remote_refs.side_effect = [(self.serv, '3' * 40)]
        with self.assertRaises(SystemExit):
            self.invoke('--publish')
        self.git.assert_not_called()

    def test_only_push_exact_tag_and_stop_if_verification_fails(self):
        self.verify.side_effect = ValueError('corrupt archive')
        with self.assertRaises(SystemExit):
            self.invoke('--publish')
        self.git.assert_called_once()
        self.assertEqual(self.git.call_args.args[1:], ('push', '--no-follow-tags', 'personal', f'{self.serv}:refs/tags/{self.tag}'))

    def test_resume_partially_published_pair(self):
        self.remote_refs.side_effect = [(self.serv, self.serv), (self.client, None)]
        with patch.object(release, 'sync_main') as sync:
            self.invoke('--publish')
        sync.assert_called_once()
        self.assertEqual([row[2] for row in sync.call_args.args[0]], [self.serv, self.client])
        self.git.assert_called_once()
        self.assertEqual(self.git.call_args.args[1:], ('push', '--no-follow-tags', 'personal', f'{self.client}:refs/tags/{self.tag}'))
        self.assertEqual([c.args[0] for c in self.verify.call_args_list], ['tsubasa', 'yamabiko'])

    def test_second_bad_archive_prevents_sync(self):
        self.verify.side_effect = [None, ValueError('corrupt client')]
        with patch.object(release, 'sync_main') as sync, self.assertRaises(SystemExit):
            self.invoke('--publish')
        sync.assert_not_called()

    def test_dev_moved_before_sync(self):
        self.remote_refs.side_effect = [(self.client, self.serv)]
        with self.assertRaisesRegex(ValueError, 'dev'):
            release.sync_main([('tsubasa', self.tag, self.serv, Path('.'), 'personal', None)])
        self.git.assert_not_called()

    def test_tsui_checks_dev_ci(self):
        with patch.object(sys, 'argv', ['release', '--tsui', 'v0.2.11']):
            release.main()
        self.check_ci.assert_called_once_with('tsui', 'dev', self.serv)

    def test_verify_uses_historical_tag_without_local_checkout(self):
        self.remote_refs.side_effect = [('3' * 40, self.serv), ('4' * 40, self.client)]
        self.invoke('--verify')
        self.git.assert_not_called()
        self.check_source.assert_not_called()
        self.assertEqual(self.verify.call_args.args, ('yamabiko', self.tag, self.client, self.serv))

    def test_invalid_api_response(self):
        response = patch('urllib.request.urlopen', return_value=io.BytesIO(b'<html>'))
        with response, self.assertRaisesRegex(ValueError, 'JSON'):
            release.github('tsui', 'releases/latest')

    def test_transport_lock_and_sums(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            hashes = {n: hashlib.sha256(n.encode()).hexdigest() for n in release.expected_files('yamabiko', self.tag)}
            commits = folder / 'commits.txt'
            sums = folder / f'SHA256SUMS-{self.tag[1:]}'
            commits.write_text(f'source={self.client}\ntransport={self.serv}\n')
            sums.write_text(''.join(f'{h}  {n}\n' for n, h in hashes.items() if n.endswith(('.tar.gz', '.zip'))))
            args = folder, 'yamabiko', self.tag, hashes, self.client
            release.verify_files(*args, self.serv)
            with self.assertRaisesRegex(ValueError, '传输库'):
                release.verify_files(*args, self.client)
            sums.write_text('')
            with self.assertRaisesRegex(ValueError, '摘要'):
                release.verify_files(*args, self.serv)

    def test_reject_invalid_signature(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / 'update.json').write_bytes(b'{}')
            (folder / 'update.json.sig').write_text('00' * 64)
            with self.assertRaises(subprocess.CalledProcessError):
                release.verify_tsui(folder, 'v0.2.10', {})
