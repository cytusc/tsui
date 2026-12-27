import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import install_linux
from scripts import upgrade_linux as upgrade


class UpgradeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.program = self.root / 'tsubasa-tun-jp1372'
        self.program.write_bytes(b'old')
        self.candidate = self.root / 'tsubasa-tun'
        self.candidate.write_bytes(b'new')
        self.backup = self.root / 'backup'
        self.backup.mkdir()
        self.unit = 'tsubasa-tun.service'
        self.config = self.root / 'tun.env'
        self.config.write_bytes(b'unchanged')
        def mock(name):
            binding = patch.object(upgrade, name)
            self.addCleanup(binding.stop)
            return binding.start()

        self.running = mock("running")
        self.restart = mock("restart")
        mock("check_program")
        self.running.return_value = (123, self.program)

    def switch(self):
        upgrade.switch('tsubasa-tun', self.candidate, self.backup)

    def test_switch_repeat_and_offline_rollback(self):
        self.switch()
        self.assertEqual(self.program.read_bytes(), b'new')
        self.switch()
        self.restart.assert_called_once_with(self.unit, self.program, upgrade.digest(self.candidate))
        self.candidate.unlink()
        upgrade.switch('tsubasa-tun', None, self.backup)
        self.assertEqual(self.program.read_bytes(), b'old')
        self.assertEqual(self.config.read_bytes(), b'unchanged')
        self.assertEqual(self.restart.call_count, 2)

    def test_changed_pid_stops_before_replace(self):
        self.running.side_effect = [(123, self.program), (124, self.program)]
        with self.assertRaisesRegex(RuntimeError, '备份期间'):
            self.switch()
        self.assertEqual(self.program.read_bytes(), b'old')
        self.restart.assert_not_called()

    def test_failed_restart_restores_original(self):
        self.restart.side_effect = [subprocess.CalledProcessError(1, ['systemctl']), None]
        with self.assertRaisesRegex(RuntimeError, '已恢复原程序'):
            self.switch()
        self.assertEqual(self.program.read_bytes(), b'old')
        self.assertEqual(self.restart.call_count, 2)

    def test_failed_recovery_retains_original(self):
        self.restart.side_effect = RuntimeError('failed')
        with self.assertRaisesRegex(RuntimeError, '自动恢复失败'):
            self.switch()
        self.assertEqual((self.backup / 'recovery').read_bytes(), b'old')

    def test_corrupted_backup_does_not_restart(self):
        self.switch()
        (self.backup / 'previous').write_bytes(b'bad')
        with self.assertRaisesRegex(ValueError, '回退副本'):
            upgrade.switch('tsubasa-tun', None, self.backup)
        self.assertEqual(self.program.read_bytes(), b'new')
        self.assertEqual(self.restart.call_count, 1)


class InstallerActions(unittest.TestCase):
    @patch('scripts.install_linux.maintain')
    @patch('scripts.install_linux.download', return_value=[Path('package')])
    @patch('scripts.install_linux.plan', return_value=[('repo', 'tag', 'release.tar.gz', 'hash')])
    @patch('scripts.install_linux.preflight')
    @patch('os.umask')
    def test_upgrade_uses_executable_inside_archive(self, mask, preflight, plan, download, maintain):
        for role, name in [('tsubasa', 'tsubasa-tun'), ('yamabiko', 'yamabiko')]:
            with patch.object(sys, 'argv', ['install', role, '--upgrade']):
                install_linux.main()
            maintain.assert_called_with(name, Path('package') / name)

    @patch('scripts.install_linux.maintain')
    @patch('scripts.install_linux.plan')
    @patch('scripts.install_linux.preflight')
    @patch('os.umask')
    def test_rollback_never_resolves_a_release(self, mask, preflight, plan, maintain):
        with patch.object(sys, 'argv', ['install', 'yamabiko', '--rollback']):
            install_linux.main()
        plan.assert_not_called()
        maintain.assert_called_once_with('yamabiko', None)

    @patch('scripts.install_linux.plan')
    def test_gateway_upgrade_and_ambiguous_actions_rejected(self, plan):
        for args in [('tsui', '--upgrade'), ('tsubasa', '--rollback', '--check'),
                     ('tsubasa', '--upgrade', '--rollback')]:
            with patch.object(sys, 'argv', ['install', *args]), self.assertRaises(SystemExit):
                install_linux.main()
        plan.assert_not_called()

    @patch('scripts.install_linux.maintain')
    @patch('scripts.install_linux.plan', return_value=[])
    @patch('scripts.install_linux.preflight')
    def test_check_skips_writes(self, preflight, plan, maintain):
        with patch.object(sys, 'argv', ['install', 'tsubasa', '--upgrade', '--check']):
            install_linux.main()
        preflight.assert_not_called()
        maintain.assert_not_called()
