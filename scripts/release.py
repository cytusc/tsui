"""Check dev candidates, verify releases, then fast-forward main."""
import argparse
import json
import re
import shutil
import subprocess
import tempfile
import time
import tomllib
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

from scripts.prepare_deploy import download_asset
from scripts.yamabiko_release import SHA256, STABLE

ROOT = Path(__file__).resolve().parents[1]
PERF_TAG = r"v[0-9]+\.[0-9]+-perf\.[0-9]+"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def git(path, *args):
    return subprocess.check_output(['git', '-C', str(path), *args], text=True, encoding='utf-8').strip()


def github(repo, endpoint):
    url = f'https://api.github.com/repos/cytusc/{repo}/{endpoint}'
    try:
        with urllib.request.urlopen(url, timeout=30) as response:
            return json.load(response)
    except json.JSONDecodeError as exc:
        raise ValueError(f'GitHub 返回的 {repo} 元数据不是有效 JSON') from exc


def remote_refs(repo, tag, branch):
    url = f'https://github.com/cytusc/{repo}.git'
    refs = git(ROOT, 'ls-remote', url, f'refs/heads/{branch}', f'refs/tags/{tag}', f'refs/tags/{tag}^{{}}')
    tips = {ref: sha for sha, ref in (line.split() for line in refs.splitlines())}
    tagged = tips.get(f'refs/tags/{tag}^{{}}', tips.get(f'refs/tags/{tag}'))
    return tips.get(f'refs/heads/{branch}'), tagged


def check_source(repo, path, tag, sha, transport):
    def read(name):
        return (path / name).read_text(encoding='utf-8').strip()

    require(not git(path, 'status', '--porcelain'), f'{repo} 工作区有未提交改动')
    require(git(path, 'rev-parse', 'HEAD') == sha, f'{repo} HEAD 与远端候选不一致')
    remote = 'origin' if repo == 'tsui' else 'personal'
    urls = git(path, 'remote', 'get-url', '--push', '--all', remote).splitlines()
    require(len(urls) == 1 and re.fullmatch(rf'(https://github\.com/|git@github\.com:)cytusc/{repo}(\.git)?', urls[0]),
            f'{repo} 的 {remote} 推送目标必须是 cytusc/{repo}')
    if repo == 'tsui':
        version = tag[1:]
        require(tomllib.loads(read('Cargo.toml'))['package']['version'] == version, 'Cargo.toml 版本不一致')
        packages = tomllib.loads(read('Cargo.lock'))['package']
        require(any(p['name'] == 'tsubasa-tui' and p['version'] == version for p in packages), 'Cargo.lock 版本不一致')
        require(f'## [{version}]' in read('CHANGELOG.md'), '缺少对应版本的更新说明')
        return
    upstream = tag[1:].split('-perf.')[0]
    require(read('upstream.version') == upstream, f'{repo} 上游版本不匹配')
    require(f"inputs.version || '{tag[1:]}'" in read('.github/workflows/custom-build.yml'), f'{repo} 候选版本不匹配')
    ref = f'refs/tags/v{upstream}'
    rows = git(path, 'ls-remote', f'https://github.com/AFK-in-RL/{repo}.git', ref, ref + '^{}')
    refs = {key: value for value, key in (row.split() for row in rows.splitlines())}
    tip = refs.get(ref + '^{}', refs.get(ref))
    require(tip and tip == git(path, 'rev-parse', ref + '^{commit}'), f'{repo} 上游标签缺失或已变化，请复核后合并')
    git(path, 'merge-base', '--is-ancestor', tip, sha)
    if repo == 'yamabiko':
        require(read('transport.lock') == transport, 'transport.lock 未锁定本次服务端提交')
        module = 'github.com/AFK-in-RL/tsubasa'
        version, = [line.split()[1] for line in read('go.mod').splitlines() if line.strip().startswith(module + ' ')]
        require(f'replace {module} {version} => ../tsubasa' in read('go.work.perf9').splitlines(), 'Go 工作区替换版本不匹配')


def check_ci(repo, branch, sha):
    workflow = 'ci.yml' if repo == 'tsui' else 'custom-build.yml'
    runs = github(repo, f'actions/workflows/{workflow}/runs?event=push&branch={branch}&head_sha={sha}&per_page=1')
    rows = runs['workflow_runs']
    require(rows and rows[0]['head_sha'] == sha and rows[0]['conclusion'] == 'success',
            f'{repo} {branch} 的候选构建未成功完成')


def expected_files(repo, tag):
    if repo == 'tsui':
        packages = [f'tsui-{tag}-windows-x64.zip', f'tsui-{tag}-linux-arm64.tar.gz', 'tsui-install.pyz']
        return {*packages, *(n + '.sha256' for n in packages), 'SHA256SUMS', 'update.json', 'update.json.sig'}
    base = f'{repo}-{tag[1:]}'
    names = {f'{base}-linux-{arch}.tar.gz' for arch in ('amd64', 'arm64')}
    if repo == 'yamabiko':
        names.add(base + '-windows-amd64.zip')
    return names | {f'SHA256SUMS-{tag[1:]}', 'commits.txt'}


def verify_tsui(folder, tag, digests):
    key_source = (ROOT / 'src/update/mod.rs').read_text(encoding='utf-8')
    key, = re.findall(r'const DEFAULT_PUBLIC_KEY: &str = "([a-f0-9]{64})";', key_source)
    subprocess.run(['node', '-e', '''
const crypto = require('node:crypto'), fs = require('node:fs');
const key = crypto.createPublicKey({type:'spki',format:'der',key:Buffer.from('302a300506032b6570032100'+process.argv[1],'hex')});
const sig = fs.readFileSync('update.json.sig','utf8').trim();
if (!/^[0-9a-f]{128}$/.test(sig) || !crypto.verify(null,fs.readFileSync('update.json'),key,Buffer.from(sig,'hex'))) process.exit(1);
''', key], cwd=folder, check=True)
    try:
        manifest = json.loads((folder / 'update.json').read_bytes())
    except json.JSONDecodeError as exc:
        raise ValueError('签名清单 JSON 无效') from exc
    require(manifest['tag'] == tag and manifest['version'] == tag[1:], '签名清单版本不匹配')
    for platform, ext in [('windows-x64', 'zip'), ('linux-arm64', 'tar.gz')]:
        name = f'tsui-{tag}-{platform}.{ext}'
        meta = manifest['platforms'][platform]
        require(meta['asset'] == name and meta['sha256'] == digests[name] and meta['size'] == (folder / name).stat().st_size,
                f'{name} 与签名清单不一致')
    with zipfile.ZipFile(folder / f'tsui-{tag}-windows-x64.zip') as archive:
        version = archive.read(f'tsui-{tag}-windows-x64/yamabiko.version').decode().strip()
        require(re.fullmatch(STABLE, version), 'Windows 包的官方内核版本无效')
        print('Windows 内置 Yamabiko', version)


def verify_files(folder, repo, tag, digests, sha, transport):
    if repo == 'tsui':
        verify_tsui(folder, tag, digests)
        sums = {name: {name[:-7]} for name in digests if name.endswith('.sha256')}
        sums['SHA256SUMS'] = {f'tsui-{tag}-linux-arm64.tar.gz'}
    else:
        commits = dict(line.split('=', 1) for line in (folder / 'commits.txt').read_text().splitlines())
        require(commits == {'source': sha, 'transport': transport}, f'{repo} 构建提交或传输库不匹配')
        sums = {f'SHA256SUMS-{tag[1:]}': {n for n in digests if n.endswith(('.tar.gz', '.zip'))}}
    for filename, names in sums.items():
        lines = (folder / filename).read_text(encoding='ascii').splitlines()
        hashes = {n.removeprefix('*'): h for h, n in (line.split() for line in lines)}
        require(len(lines) == len(names) and hashes == {n: digests[n] for n in names}, f'{filename} 摘要不匹配')


def verify(repo, tag, sha, transport, wait=False):
    deadline = time.monotonic() + 1800
    while True:
        try:
            release = github(repo, f'releases/tags/{tag}')
            if not wait or len(release['assets']) >= len(expected_files(repo, tag)):
                break
        except urllib.error.HTTPError as exc:
            if exc.code != 404 or not wait:
                raise
        if time.monotonic() >= deadline:
            raise TimeoutError(f'{repo} {tag} 尚未上传完整，请检查 Actions 后使用 --verify')
        print(f'等待 {repo} {tag} 正式发布…', flush=True)
        time.sleep(60)
    require(release['tag_name'] == tag and not release['draft'] and not release['prerelease'], '不是指定的正式发布')
    files = {a['name']: a['digest'] for a in release['assets']}
    require(len(files) == len(release['assets']) and set(files) == expected_files(repo, tag), f'{repo} 发布附件清单不匹配')
    with tempfile.TemporaryDirectory() as tmp:
        digests = {}
        for name, digest in files.items():
            require(digest and re.fullmatch('sha256:' + SHA256, digest), f'{name} 缺少有效摘要')
            digests[name] = digest[7:]
            download_asset(f'cytusc/{repo}', tag, name, digest[7:], Path(tmp))
        verify_files(Path(tmp), repo, tag, digests, sha, transport)
    print(f'{repo} {tag} 已验收 {len(files)} 个附件')


def sync_main(candidates):
    ready = []
    for repo, tag, sha, path, remote, _ in candidates:
        require(remote_refs(repo, tag, 'dev') == (sha, sha), f'{repo} 的 dev 或标签已变化，停止同步')
        main, _ = remote_refs(repo, tag, 'main')
        require(main, f'{repo} 缺少远端 main')
        require(git(path, 'rev-parse', 'refs/heads/dev') == sha, f'{repo} 本地 dev 已变化')
        for base in (main, 'refs/heads/main'):
            git(path, 'merge-base', '--is-ancestor', base, sha)
        tree = git(path, 'for-each-ref', '--format=%(worktreepath)', 'refs/heads/main')
        if tree:
            require(git(tree, 'branch', '--show-current') == 'main' and not git(tree, 'status', '--porcelain'),
                    f'{repo} 的 main 工作区不可用或存在改动')
        ready.append((repo, path, remote, sha, tree))
    for repo, path, remote, sha, tree in ready:
        git(path, 'push', '--no-follow-tags', remote, f'{sha}:refs/heads/main')
        if tree:
            git(tree, 'merge', '--ff-only', '--no-overwrite-ignore', sha)
        else:
            git(path, 'fetch', '--no-tags', '.', f'{sha}:refs/heads/main')
        print(repo, 'main 已同步至', sha, flush=True)


def main():
    parser = argparse.ArgumentParser(description='核对 dev 候选。默认只读，--publish 验包后快进 main')
    parser.add_argument('--perf', help='双端性能版标签，例如 v313.05-perf.3')
    parser.add_argument('--tsui', help='TSUI 标签，例如 v0.2.11')
    parser.add_argument('--kernels', type=Path, default=ROOT.parent / 'tsu-perf-310.34' / 'dev', help='两个 Go 仓库的父目录')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--publish', action='store_true', help='发布已通过 CI 的候选，全部验包后快进各仓 main')
    mode.add_argument('--verify', action='store_true', help='只核验已有正式版，不要求本地检出对应版本')
    args = parser.parse_args()
    if not (args.tsui or args.perf):
        parser.error('请指定 --tsui 或 --perf')
    if args.perf and not re.fullmatch(PERF_TAG, args.perf):
        parser.error('性能版标签格式错误')
    if args.tsui and not re.fullmatch(r'v\d+\.\d+\.\d+', args.tsui):
        parser.error('TSUI 标签格式错误')
    if args.tsui and (args.publish or args.verify) and not shutil.which('node'):
        parser.error('核验 TSUI 的 Ed25519 签名需要 Node.js')
    selected = [('tsubasa', args.perf), ('yamabiko', args.perf), ('tsui', args.tsui)]
    candidates = []
    transport = None
    try:
        for repo, tag in selected:
            if not tag:
                continue
            path, remote = (ROOT, 'origin') if repo == 'tsui' else (args.kernels / repo, 'personal')
            branch = 'dev'
            tip, existing = remote_refs(repo, tag, branch)
            sha = existing if args.verify else tip
            require(sha, f'{repo} 缺少对应的远端标签或分支')
            if repo == 'tsubasa':
                transport = sha
            if not args.verify:
                require(not existing or existing == sha, f'{repo} {tag} 已指向不同提交，禁止覆盖')
                check_source(repo, path, tag, sha, transport)
                check_ci(repo, branch, sha)
            print(repo, tag, sha, '标签已存在' if existing else '待发布', flush=True)
            candidates.append((repo, tag, sha, path, remote, existing))
        for repo, tag, sha, path, remote, existing in candidates:
            if args.publish and not existing:
                git(path, 'push', '--no-follow-tags', remote, f'{sha}:refs/tags/{tag}')
            if args.verify or args.publish:
                verify(repo, tag, sha, transport, wait=args.publish)
        if args.publish:
            sync_main(candidates)
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError, zipfile.BadZipFile) as exc:
        parser.exit(1, f'发布检查失败：{exc}\n')


if __name__ == '__main__':
    main()
