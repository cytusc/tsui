"""Replace one running systemd executable, keeping the unit and configuration intact."""
import hashlib
import os
import re
import shutil
import stat
import subprocess
import tempfile
import time
from pathlib import Path

BACKUPS = Path('/var/backups/tsui')


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        while block := f.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def running(unit):
    subprocess.run(['systemctl', 'is-active', '--quiet', unit], check=True)
    pid = int(subprocess.check_output(['systemctl', 'show', '-p', 'MainPID', '--value', unit]))
    if pid <= 1:
        raise RuntimeError(f'{unit} 无有效主进程')
    return pid, Path(f'/proc/{pid}/exe').resolve(strict=True)


def restart(unit, path, expected):
    subprocess.run(['systemctl', 'restart', unit], check=True)
    started = running(unit)
    time.sleep(5)
    pid, live = running(unit)
    if started != (pid, path) or live != path or digest(Path(f'/proc/{pid}/exe')) != expected:
        raise RuntimeError(f'{unit} 启动不稳定或运行程序不匹配')


def replace(path, source, expected):
    # Stage on the target filesystem so the running binary is never truncated.
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        shutil.copyfile(source, staged)
        if digest(staged) != expected:
            raise ValueError(f'{source.name} 复制后摘要不一致')
        staged.chmod(stat.S_IMODE(path.stat().st_mode))
        os.replace(staged, path)


def check_program(name, path):
    if not re.fullmatch(re.escape(name) + r'(?:-[\w.-]+)?', path.name) or not path.is_file():
        raise ValueError(f'{name} 运行路径异常，拒绝替换 {path}')
    st = path.stat()
    if st.st_uid or st.st_mode & 0o6022:
        raise ValueError(f'程序必须由 root 拥有，且无特殊权限或组、其他用户写权限：{path}')


def switch(name, candidate, backup):
    unit = name + '.service'
    pid, path = running(unit)
    check_program(name, path)
    previous = backup / 'previous'
    checksum = backup / 'previous.sha256'
    rollback = candidate is None
    if rollback:
        candidate = previous
        if not candidate.is_file() or not checksum.is_file() or digest(candidate) != checksum.read_text().strip():
            raise ValueError(f'没有可验证的回退副本：{backup}')
    old, new = digest(path), digest(candidate)
    if old == new:
        print(f'{unit} 已在运行目标程序，未重启')
        return
    with tempfile.TemporaryDirectory(dir=backup) as tmp:
        saved = Path(tmp) / 'current'
        shutil.copyfile(path, saved)
        if digest(saved) != old or running(unit) != (pid, path) or digest(path) != old:
            raise RuntimeError('备份期间服务或文件发生变化，请重新核对')
        try:
            replace(path, candidate, new)
            restart(unit, path, new)
            if not rollback:
                copy = Path(tmp) / 'previous'
                shutil.copyfile(saved, copy)
                if digest(copy) != old:
                    raise ValueError('回退副本校验失败')
                os.replace(copy, previous)
                checksum.write_text(old + '\n', encoding='ascii')
        except (OSError, subprocess.CalledProcessError, ValueError, RuntimeError, KeyboardInterrupt) as exc:
            if digest(path) == old:
                raise
            try:
                replace(path, saved, old)
                restart(unit, path, old)
            except (OSError, subprocess.CalledProcessError, ValueError, RuntimeError, KeyboardInterrupt) as restore:
                os.replace(saved, backup / 'recovery')
                raise RuntimeError(f'{unit} 自动恢复失败，请检查服务并使用 {backup / "recovery"} 恢复') from restore
            raise RuntimeError(f'{unit} 切换失败，已恢复原程序并确认启动') from exc
    print(f'{unit} 已切换并通过进程检查，程序 {path}，请复核实际连接。')


def maintain(name, candidate):
    import sys
    if sys.platform != 'linux':
        raise ValueError('仅支持 Linux systemd')
    import fcntl
    backup = BACKUPS / name
    backup.mkdir(mode=0o700, parents=True, exist_ok=True)
    if backup.is_symlink() or backup.stat().st_uid or backup.stat().st_mode & 0o077:
        raise ValueError(f'需要 root 私有备份目录：{backup}')
    with (backup / 'lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        switch(name, candidate, backup)
