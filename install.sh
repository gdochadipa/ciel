#!/bin/sh
# Clone-free launcher. Privileged file/setup effects stay in the reviewed installer.
set -eu
command -v python3 >/dev/null 2>&1 || { echo 'Ciel requires Python 3.11 or newer.' >&2; exit 1; }
exec python3 - "$@" <<'PY'
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import platform
import pwd
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request

MAX_BYTES = 100 * 1024 * 1024
DEFAULT_REVISION = '__CIEL_RELEASE_REVISION__'


class LauncherError(Exception):
    pass


def fail(message):
    raise LauncherError(message)


def download(url, destination, limit):
    started = time.monotonic()
    with urllib.request.urlopen(url, timeout=30) as response, destination.open('xb') as stream:
        if not response.url.startswith('https://'):
            fail('Download redirected outside HTTPS.')
        size = 0
        while block := response.read1(65536):
            size += len(block)
            if size > limit or time.monotonic() - started > 180:
                fail('Download exceeded its size or time limit.')
            stream.write(block)


def unpack(archive, checksum, revision, work):
    if not archive.is_file() or archive.is_symlink() or archive.stat().st_size > MAX_BYTES:
        fail('Archive must be a regular file within the distribution size limit.')
    if not checksum.is_file() or checksum.is_symlink() or checksum.stat().st_size > 256:
        fail('A matching .sha256 sidecar is required.')
    fields = checksum.read_text().split()
    if (len(fields) != 2 or not re.fullmatch(r'[a-f0-9]{64}', fields[0])
            or fields[1] != archive.name):
        fail('Checksum sidecar does not name the selected archive.')
    # Extract the exact bytes that were hashed, even if a local archive path is
    # replaced or modified concurrently. Keep both compressed and expanded bounds.
    with archive.open('rb') as stream:
        data = stream.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != fields[0]:
        fail('Archive checksum mismatch; nothing was installed.')
    # Tar parsers consume PAX/GNU metadata before yielding regular members. Bound
    # the complete expanded stream before parsing, including those hidden headers.
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as compressed:
        expanded = compressed.read(MAX_BYTES + 1)
    if len(expanded) > MAX_BYTES:
        fail('Archive expanded size exceeded its limit; nothing was installed.')
    prefix = 'ciel-' + revision
    names, total = set(), 0
    with tarfile.open(fileobj=io.BytesIO(expanded), mode='r:') as packed:
        for member in packed:
            path = PurePosixPath(member.name)
            total += member.size
            if (not member.isfile() or path.is_absolute() or '..' in path.parts
                    or path.as_posix() != member.name or len(path.parts) < 2
                    or path.parts[0] != prefix or member.name in names
                    or len(names) >= 64 or member.size < 0 or total > MAX_BYTES):
                fail('Unsafe or oversized archive entry; nothing was installed.')
            relative = path.relative_to(prefix).as_posix()
            if relative not in ('install.py', 'install.sh', 'SETUP.md', 'skills/ciel/SKILL.md') and not relative.startswith('release/'):
                fail('Unexpected operator file in archive.')
            names.add(member.name)
            target = work / member.name
            target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            with packed.extractfile(member) as source, target.open('xb') as output:
                shutil.copyfileobj(source, output)
            target.chmod(0o700 if relative == 'release/bin/secretary-core' else 0o600)
    root = work / prefix
    if not all((root / name).is_file() for name in ('install.py', 'SETUP.md', 'skills/ciel/SKILL.md')):
        fail('Selected release predates the bundled setup guide and skill.')
    return root


def command(arguments, label):
    if subprocess.run(arguments, timeout=600).returncode:
        fail(label + ' failed. Inspect the reported state before retrying; files were preserved.')


def host_tools(agent):
    if os.geteuid() == 0:
        fail('Run as the existing non-root OpenClaw user, without sudo. The installer requests sudo when needed.')
    if (platform.system(), platform.machine(), platform.libc_ver()) != ('Linux', 'x86_64', ('glibc', '2.39')):
        fail('This release requires Ubuntu 24.04 x86_64 / glibc 2.39.')
    tools = [shutil.which(name) for name in ('openclaw', 'node', 'sudo')]
    if any(path is None for path in tools):
        fail('Existing OpenClaw, Node and sudo are required; no replacement runtime is installed.')
    claw, node, sudo = tools
    version = subprocess.run([claw, '--version'], capture_output=True, text=True, timeout=30)
    if version.returncode or not re.search(r'\b2026\.10\.7\b', version.stdout):
        fail('This release requires the existing OpenClaw 2026.10.7 installation.')
    # Inspect skill metadata without printing agent configuration or credential paths.
    result = subprocess.run([claw, 'skills', 'info', 'ciel', '--agent', agent, '--json'],
                            capture_output=True, text=True, timeout=30)
    value = json.loads(result.stdout)
    if not isinstance(value, dict):
        fail('Invalid selected-agent skill metadata; inspect OpenClaw before retrying.')
    if result.returncode or value.get('ok') is False:
        error = value.get('error')
        if not isinstance(error, dict) or error.get('message') != 'Skill "ciel" not found.':
            fail('Cannot inspect the selected agent skill; check its ID and OpenClaw status.')
        skill = None
    else:
        skill = value.get('filePath')
        if not isinstance(skill, str) or Path(skill).name != 'SKILL.md':
            fail('Existing Ciel skill metadata is incomplete; preserve it for review.')
    return claw, node, sudo, skill


def guard_installation(installed, revision):
    if not installed.exists() and not installed.is_symlink():
        return
    receipt = installed / 'release.json'
    if installed.is_symlink() or not installed.is_dir() or not receipt.is_file() or receipt.is_symlink():
        fail('Existing Ciel needs a reviewed upgrade. Preserve it and follow SETUP.md: Existing installations. Nothing was replaced.')
    value = json.loads(receipt.read_text())
    if not isinstance(value, dict) or value.get('source_commit') != revision:
        fail('Existing Ciel needs a reviewed upgrade. Preserve it and follow SETUP.md: Existing installations. Nothing was replaced.')


def main():
    parser = argparse.ArgumentParser(prog='install.sh', description='Download and verify Ciel, then prepare its bounded OpenClaw plugin setup.')
    parser.add_argument('--revision', default=DEFAULT_REVISION, help='reviewed full release commit; published launcher defaults to its own release')
    parser.add_argument('--agent', help='existing owner agent ID; required except for --download-only')
    parser.add_argument('--download-only', action='store_true', help='verify/extract only; no sudo, plugin or service changes')
    parser.add_argument('--archive', type=Path, help='use an already downloaded archive with its .sha256 sidecar')
    parser.add_argument('--activate-setup', action='store_true', help='explicitly start only the zero-provider setup test')
    args = parser.parse_args()
    if sys.version_info < (3, 11):
        fail('Python 3.11 or newer is required.')
    if not re.fullmatch(r'[a-f0-9]{40}', args.revision):
        fail('--revision must be a reviewed full lowercase 40-character commit.')
    if (args.download_only and args.activate_setup) or (not args.download_only and
            (args.agent is None or not re.fullmatch(r'[A-Za-z0-9_-]{1,100}', args.agent))):
        fail('Select --agent ID for installation; --activate-setup cannot accompany --download-only.')
    tools = None if args.download_only else host_tools(args.agent)
    installed = Path('/opt/secretary')
    if not args.download_only:
        guard_installation(installed, args.revision)
    os.umask(0o077)
    work = Path(tempfile.mkdtemp(prefix='ciel-install-', dir=Path.home()))
    print('Ciel package directory: ' + str(work), flush=True)
    archive = args.archive
    if archive is None:
        archive = work / ('ciel-' + args.revision + '-linux-x86_64.tar.gz')
        url = 'https://github.com/gdochadipa/ciel/releases/download/build-' + args.revision + '/' + archive.name
        print('Downloading the selected release and checksum...', flush=True)
        download(url, archive, MAX_BYTES)
        download(url + '.sha256', archive.with_name(archive.name + '.sha256'), 256)
    root = unpack(archive, archive.with_name(archive.name + '.sha256'), args.revision, work)
    installer = [sys.executable, str(root / 'install.py')]
    selected = ['--revision', args.revision, '--release', str(root / 'release')]
    command([*installer, 'verify', *selected], 'Package verification')
    if args.download_only:
        print('Verified and extracted only. Setup guide: ' + str(root / 'SETUP.md'))
        return
    claw, node, sudo, skill = tools
    if skill is not None and Path(skill).read_bytes() != (root / 'skills/ciel/SKILL.md').read_bytes():
        fail('Existing Ciel skill differs. Preserve/review it before an intentional skill update; nothing was installed.')
    # Keep privilege changes in the existing installer. Never run the OpenClaw CLI as root.
    privileged = [sudo, '--', '/usr/bin/python3', str(root / 'install.py')]
    command([*privileged, 'install-files', *selected], 'Core file installation')
    command([*privileged, 'setup', '--release', str(installed), '--revision', args.revision,
             '--openclaw-user', pwd.getpwuid(os.getuid()).pw_name, '--agent', args.agent,
             '--openclaw-bin', claw, '--node-bin', node], 'Inactive plugin setup')
    if skill is None:
        command([claw, 'skills', 'install', str(root / 'skills/ciel'), '--agent', args.agent], 'Ciel skill installation')
    if args.activate_setup:
        command([*privileged, 'setup', '--release', str(installed), '--revision', args.revision,
                 '--openclaw-user', pwd.getpwuid(os.getuid()).pw_name, '--agent', args.agent,
                 '--openclaw-bin', claw, '--node-bin', node, '--activate-setup'], 'Setup test activation')
    print('Ciel setup ' + ('test started' if args.activate_setup else 'prepared; plugin and Core remain inactive') + '.')
    print('Live approval and Google access remain unverified. Follow ' + str(root / 'SETUP.md'))


try:
    main()
except (LauncherError, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, tarfile.TarError):
    # Command failures above carry actionable summaries; raw provider/host output
    # and private paths from exception objects must not become installer diagnostics.
    error = sys.exc_info()[1]
    message = str(error) if isinstance(error, LauncherError) else 'Prerequisite, download or local command failed; inspect the last completed stage.'
    print('Ciel installer stopped: ' + message, file=sys.stderr)
    sys.exit(1)
PY
