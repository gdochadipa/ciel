#!/usr/bin/env python3
"""Stage reviewed release files; install-files never starts services or activates plugins."""
import argparse
import hashlib
import json
import os
import platform
import shutil
import stat
import tarfile
import tempfile
from pathlib import Path
import re
import subprocess
import sys


class InstallerError(Exception):
    pass


def run(command, cwd=None, env=None, label='command', timeout=1200):
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        raise InstallerError(label + ' failed; no service or plugin was activated')
    return result.stdout.strip()


def reviewed_source(source, revision):
    source = source.resolve(strict=True)
    if not re.fullmatch(r'[0-9a-f]{40}', revision):
        raise InstallerError('a full reviewed Git commit is required')
    if Path(run(['git', 'rev-parse', '--show-toplevel'], source)).resolve() != source:
        raise InstallerError('source must be a Git checkout root')
    if run(['git', 'rev-parse', 'HEAD'], source) != revision:
        raise InstallerError('checkout differs from reviewed commit')
    if run(['git', 'status', '--porcelain', '--untracked-files=normal'], source):
        raise InstallerError('checkout must be clean')
    for name in ('Cargo.lock', 'bun.lock', 'Cargo.toml', 'package.json'):
        if not (source / name).is_file() or (source / name).is_symlink():
            raise InstallerError('actual dependency locks and manifests are required')
    return source


# Exact release allowlist: no live configuration, credentials, workbook or journals.
TEMPLATES = {
    'LICENSE': 'LICENSE',
    'scripts/preflight.py': 'scripts/preflight.py',
    'scripts/backup.py': 'scripts/backup.py',
    'templates/service.env.example': '.env.example',
    'templates/qualification.example.json': 'deploy/qualification.example.json',
    'templates/registry.example.json': 'config/workspace.example.json',
    'templates/openclaw.example.json': 'config/openclaw.example.json',
    'templates/secretary-core.service': 'deploy/secretary-core.service',
    'INSTALLATION.md': 'README.md',
}
ARTIFACTS = set(TEMPLATES) | {'bin/secretary-core', 'plugins/secretary-tools.tgz'}


def fingerprint(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def native_host():
    return {'system': platform.system(), 'machine': platform.machine(),
            'libc': list(platform.libc_ver())}


def plain_path(path):
    path = Path(os.path.abspath(path))
    if any(p.is_symlink() for p in (path, *path.parents)):
        raise InstallerError('symlinked release paths are forbidden')
    return path


def plugin_contract(archive):
    with tarfile.open(archive, 'r:gz') as packed:
        members = packed.getmembers()
        files = [m for m in members if m.isfile()]
        expected = {'package/package.json', 'package/openclaw.plugin.json', 'package/dist/index.js'}
        if (len(files) != 3 or {m.name for m in files} != expected
                or any(not (m.isfile() or m.isdir()) or m.size > 16 * 1024 * 1024 for m in members)
                or any(m.isdir() and m.name.rstrip('/') not in ('package', 'package/dist') for m in members)):
            raise InstallerError('plugin archive contains unexpected runtime files')
        manifest = json.load(packed.extractfile('package/openclaw.plugin.json'))
    tools = manifest.get('contracts', {}).get('tools', [])
    properties = manifest.get('configSchema', {}).get('properties', {})
    task_tools = {'tasks_propose', 'tasks_resume', 'tasks_inspect', 'tasks_capture',
                  'tasks_execute', 'tasks_discard', 'tasks_end'}
    setup_tools = {'ciel_setup_status', 'ciel_setup_preview', 'ciel_setup_apply'}
    permission_tools = {'ciel_permissions_propose', 'ciel_permissions_status'}
    profile = properties.get('permissionConversation', {})
    permission = len(tools) == 38 and permission_tools <= set(tools)
    setup = (len(tools) == 36 or permission) and setup_tools <= set(tools) and task_tools <= set(tools)
    scoped = len(tools) == 33 and task_tools <= set(tools) and not setup_tools.intersection(tools)
    # Preserve verification of already published 26-tool bundles. New bundles
    # declare gated task/setup/permission tools; metadata alone activates none.
    supported = (len(tools) == 26 and not (task_tools | setup_tools).intersection(tools)) or scoped or setup
    if (manifest.get('id') != 'secretary-tools' or not supported or len(set(tools)) != len(tools)
            or not {'sheets_preview_create_tab', 'sheets_create_tab', 'docs_search'} <= set(tools)
            or properties.get('approvalTransportQualified', {}).get('default') is not False
            or properties.get('schedulerQualified', {}).get('default') is not False
            or ((scoped or setup) and any(properties.get(key, {}).get('default') is not False
                               for key in ('taskToolsEnabled', 'taskTransportQualified')))
            or (setup and properties.get('setupOnly', {}).get('default') is not False)
            or (not permission and permission_tools.intersection(tools))
            or not isinstance(profile, dict) or 'default' in profile
            or (permission and profile.get('properties', {}).get('enabled') != {'const': True})):
        raise InstallerError('plugin contract or inactive defaults differ')
    return tools


def verify_release(release, revision):
    release = plain_path(release)
    if not release.is_dir() or not re.fullmatch(r'[0-9a-f]{40}', revision):
        raise InstallerError('release directory and full reviewed commit are required')
    found = set()
    for path in release.rglob('*'):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise InstallerError('release contains non-regular entries')
        if path.is_file():
            found.add(path.relative_to(release).as_posix())
    if found != ARTIFACTS | {'release.json'}:
        raise InstallerError('release contains missing or unexpected files')
    receipt = json.loads((release / 'release.json').read_text())
    if (receipt.get('format_version') != 2 or receipt.get('source_commit') != revision
            or receipt.get('production_writes') is not False
            or receipt.get('starts_services') is not False or receipt.get('activates_plugins') is not False
            or set(receipt.get('artifact_hashes', {})) != ARTIFACTS):
        raise InstallerError('release receipt does not match the selected inactive revision')
    for name in ARTIFACTS:
        if fingerprint(release / name) != receipt['artifact_hashes'][name]:
            raise InstallerError('release artifact hash mismatch')
    if not (release / 'bin/secretary-core').stat().st_mode & 0o111:
        raise InstallerError('Core binary must be executable')
    plugin_contract(release / 'plugins/secretary-tools.tgz')
    qualification = json.loads((release / 'templates/qualification.example.json').read_text())
    registry = json.loads((release / 'templates/registry.example.json').read_text())
    environment = (release / 'templates/service.env.example').read_text().splitlines()
    if (qualification.get('qualified') is not False
            or any(s.get('create_tabs', False) is not False for s in registry.get('spreadsheets', []))
            or any(d.get('writable', False) is not False for d in registry.get('documents', []))
            or 'SECRETARY_WRITES_ENABLED=false' not in environment or 'SECRETARY_MOCK_MODE=false' not in environment):
        raise InstallerError('release examples must retain disabled qualification and write gates')
    return receipt


def build_environment(home):
    # Build tools get isolated config/home and caches, never inherited Core/Google secrets.
    allowed = ('PATH', 'CARGO_HOME', 'CARGO_TARGET_DIR', 'CARGO_BUILD_JOBS', 'RUSTUP_HOME',
               'BUN_INSTALL_CACHE_DIR', 'TMPDIR', 'LANG', 'LC_ALL', 'SYSTEMROOT')
    env = {key: os.environ[key] for key in allowed if key in os.environ}
    original_home = Path.home()
    env.setdefault('CARGO_HOME', str(original_home / '.cargo'))
    env.setdefault('RUSTUP_HOME', str(original_home / '.rustup'))
    env['HOME'] = str(home)
    env['XDG_CONFIG_HOME'] = str(home / '.config')
    env['CI'] = '1'
    return env


def tool_versions(source, env):
    versions = {name: run([name, '--version'], source, env, name + ' version', 30)
                for name in ('node', 'bun', 'rustc', 'cargo', 'openclaw')}
    match = re.fullmatch(r'v(\d+)\.(\d+)\.(\d+)', versions['node'])
    version = tuple(map(int, match.groups())) if match else (0, 0, 0)
    if not ((24, 22, 1) <= version < (25, 0, 0) or version >= (26, 12, 1)):
        raise InstallerError('Node version is outside the pinned SDK engine range')
    if (versions['bun'] != '1.2.21' or not versions['rustc'].startswith('rustc 1.95.0 ')
            or not versions['cargo'].startswith('cargo 1.95.0 ')
            or not re.search(r'\b2026\.10\.7\b', versions['openclaw'])):
        raise InstallerError('Bun, Rust/Cargo and OpenClaw must match the qualified versions')
    host = run(['rustc', '-vV'], source, env, 'Rust target', 30)
    versions['rust_host'] = next((line[6:] for line in host.splitlines() if line.startswith('host: ')), '')
    if not versions['rust_host']:
        raise InstallerError('Rust host target unavailable')
    return versions


def stage(source, revision, output, offline):
    if os.geteuid() == 0:
        raise InstallerError('build/stage as an unprivileged operator; reserve root for install-files')
    output = plain_path(output)
    if output == source or output.is_relative_to(source):
        raise InstallerError('stage output must be outside the checkout')
    parent = output.parent
    info = parent.stat()
    if info.st_uid != os.geteuid() or info.st_mode & 0o077:
        raise InstallerError('stage parent must be private and owned by the invoking user')
    lock = parent / ('.' + output.name + '.lock')
    descriptor = os.open(lock, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    temporary = None
    try:
        if output.exists():
            receipt = verify_release(output, revision)
            if receipt.get('build_host') != native_host():
                raise InstallerError('existing release was built for another native host')
            return {'source_commit': revision, 'reused': True}
        temporary = Path(tempfile.mkdtemp(prefix='.' + output.name + '-', dir=parent))
        home = temporary / '.build-home'
        home.mkdir(mode=0o700)
        env = build_environment(home)
        versions = tool_versions(source, env)
        if not offline:
            run(['bun', 'install', '--frozen-lockfile'], source, env, 'frozen JavaScript install')
        sdk = source / 'node_modules/openclaw/package.json'
        if not sdk.is_file() or json.loads(sdk.read_text()).get('version') != '2026.10.7':
            raise InstallerError('actual locked SDK required; offline staging needs a prior frozen install')
        command = ['cargo', 'build', '--release', '--locked', '--target', versions['rust_host'],
                   '--message-format=json', '-p', 'secretary-core']
        if offline:
            command.append('--offline')
        events = run(command, source, env, 'locked native Core build')
        binaries = []
        for line in events.splitlines():
            event = json.loads(line)
            if (event.get('reason') == 'compiler-artifact' and event.get('target', {}).get('name') == 'secretary-core'
                    and 'bin' in event.get('target', {}).get('kind', []) and event.get('executable')):
                binaries.append(Path(event['executable']))
        if len(binaries) != 1 or not binaries[0].is_file() or binaries[0].is_symlink():
            raise InstallerError('Cargo must report exactly one native Core executable')
        (temporary / 'bin').mkdir()
        shutil.copyfile(binaries[0], temporary / 'bin/secretary-core')
        (temporary / 'bin/secretary-core').chmod(0o755)
        run(['bun', 'run', 'build'], source, env, 'actual SDK build/typecheck')
        run(['bun', 'run', 'validate'], source, env, 'actual SDK validation')
        (temporary / 'plugins').mkdir()
        run(['openclaw', 'plugins', 'pack', '--root', str(source / 'plugins/secretary-tools'),
             '--out', str(temporary / 'plugins/secretary-tools.tgz'), '--json'], source, env, 'plugin packing')
        tools = plugin_contract(temporary / 'plugins/secretary-tools.tgz')
        shutil.rmtree(home)
        for target, origin in TEMPLATES.items():
            destination = temporary / target
            destination.parent.mkdir(parents=True, exist_ok=True)
            plain_path(source / origin)
            if not (source / origin).is_file():
                raise InstallerError('release inputs must be regular tracked files')
            shutil.copyfile(source / origin, destination)
            destination.chmod(0o644)
        reviewed_source(source, revision)
        receipt = {'format_version': 2, 'source_commit': revision, 'build_host': native_host(),
                   'tool_versions': versions, 'tool_count': len(tools), 'production_writes': False,
                   'starts_services': False, 'activates_plugins': False,
                   'lock_hashes': {name: fingerprint(source / name) for name in ('Cargo.lock', 'bun.lock')},
                   'artifact_hashes': {name: fingerprint(temporary / name) for name in sorted(ARTIFACTS)}}
        (temporary / 'release.json').write_text(json.dumps(receipt, indent=2, sort_keys=True) + '\n')
        verify_release(temporary, revision)
        if output.exists():
            raise InstallerError('stage destination appeared during build')
        temporary.rename(output)
        temporary = None
        return {'source_commit': revision, 'reused': False}
    finally:
        if temporary is not None:
            shutil.rmtree(temporary)
        os.close(descriptor)
        lock.unlink()


def inactive_service(root, reused):
    # Look beyond /etc: a vendor/runtime unit could already be waiting to restart.
    locations = ('run/systemd/system', 'usr/local/lib/systemd/system',
                 'usr/lib/systemd/system', 'lib/systemd/system')
    for directory in locations:
        candidate = root / directory / 'secretary-core.service'
        if candidate.exists() or candidate.is_symlink():
            raise InstallerError('an existing vendor/runtime unit requires explicit operator reconciliation')
    for directory in ('etc/systemd/system', *locations):
        for suffix in ('wants', 'requires', 'upholds'):
            if any((root / directory).glob('*.' + suffix + '/secretary-core.service')):
                raise InstallerError('existing service enablement links require operator reconciliation')
    if root == Path('/'):
        output = run(['systemctl', 'show', 'secretary-core.service', '-p', 'LoadState',
                      '-p', 'ActiveState', '-p', 'SubState', '-p', 'UnitFileState', '-p', 'FragmentPath'],
                     label='read-only system unit inspection', timeout=30)
        properties = dict(line.split('=', 1) for line in output.splitlines() if '=' in line)
        if (properties.get('ActiveState') != 'inactive' or properties.get('SubState') != 'dead'
                or properties.get('UnitFileState') not in ('', 'disabled', 'static')
                or properties.get('LoadState') not in (('loaded', 'not-found') if reused else ('not-found',))
                or properties.get('FragmentPath') not in (('', '/etc/systemd/system/secretary-core.service') if reused else ('',))):
            raise InstallerError('effective service state is active, enabled, conflicting or unresolved')


def install_files(release, revision, root):
    receipt = verify_release(release, revision)
    release = plain_path(release)
    root = plain_path(root)
    if root == Path('/') and (os.geteuid() != 0 or platform.system() != 'Linux'):
        raise InstallerError('system file installation requires explicit root execution on Linux')
    if not root.is_dir() or root.stat().st_uid != os.geteuid() or root.stat().st_mode & 0o022:
        raise InstallerError('installation root must be existing, owned and not group/other-writable')
    if receipt.get('build_host') != native_host():
        raise InstallerError('release must match the native OS, architecture and libc')
    destination = plain_path(root / 'opt/secretary')
    unit = plain_path(root / 'etc/systemd/system/secretary-core.service')
    if (destination == release or destination.is_relative_to(release)
            or release.is_relative_to(destination)):
        raise InstallerError('release and installation trees must be separate')
    unit_bytes = (release / 'templates/secretary-core.service').read_bytes()
    # Check every existing target before placing files. Never overwrite configuration/state.
    reused = destination.exists()
    if unit.exists() and (not reused or not unit.is_file() or unit.read_bytes() != unit_bytes):
        raise InstallerError('existing service unit differs; preserve it for an explicit upgrade')
    if reused:
        existing = verify_release(destination, revision)
        if existing != receipt:
            raise InstallerError('existing installation differs; automatic upgrades are forbidden')
    inactive_service(root, reused)
    destination.parent.mkdir(mode=0o755, parents=True, exist_ok=True)
    lock = destination.parent / '.secretary-install.lock'
    descriptor = os.open(lock, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    temporary = None
    unit_temporary = None
    try:
        inactive_service(root, reused)
        if not reused:
            temporary = Path(tempfile.mkdtemp(prefix='.secretary-install-', dir=destination.parent))
            shutil.copytree(release, temporary, dirs_exist_ok=True)
            for path in temporary.rglob('*'):
                path.chmod(0o755 if path.is_dir() or path.relative_to(temporary).as_posix() == 'bin/secretary-core' else 0o644)
            temporary.chmod(0o755)
            verify_release(temporary, revision)
            if destination.exists():
                raise InstallerError('installation destination appeared during staging')
            temporary.rename(destination)
            temporary = None
        unit.parent.mkdir(mode=0o755, parents=True, exist_ok=True)
        if not unit.exists():
            fd, name = tempfile.mkstemp(prefix='.secretary-unit-', dir=unit.parent)
            unit_temporary = Path(name)
            with os.fdopen(fd, 'wb') as stream:
                stream.write(unit_bytes)
                stream.flush()
                os.fsync(stream.fileno())
            unit_temporary.chmod(0o644)
            os.link(unit_temporary, unit)
        plain_path(unit)
        if unit.read_bytes() != unit_bytes:
            raise InstallerError('service template changed during installation')
        return {'source_commit': revision, 'files_installed': True, 'reused': reused,
                'starts_services': False, 'activates_plugins': False, 'production_writes': False}
    finally:
        if temporary is not None:
            shutil.rmtree(temporary)
        if unit_temporary is not None:
            unit_temporary.unlink()
        os.close(descriptor)
        lock.unlink()


SETUP_TOOLS = ('ciel_setup_status', 'ciel_setup_preview', 'ciel_setup_apply')
SETUP_DROPIN = b'[Service]\nExecStartPre=\nExecStart=\nExecStart=/opt/secretary/bin/secretary-core service setup\n'
SETUP_NATIVE_KEY_CODE = r'''
import hmac, os, re, stat, sys
key = sys.stdin.read(66)
if not re.fullmatch(r'[a-f0-9]{64}', key):
    sys.exit(1)
os.umask(0o077)
directory = os.open(sys.argv[1], os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
try:
    info = os.fstat(directory)
    if info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) != 0o700:
        sys.exit(1)
    try:
        os.mkdir('credentials', 0o700, dir_fd=directory)
    except FileExistsError:
        pass
    parent = os.open('credentials', os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=directory)
    try:
        info = os.fstat(parent)
        if info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) != 0o700:
            sys.exit(1)
        try:
            descriptor = os.open('ciel-setup.key', os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=parent)
        except FileExistsError:
            descriptor = os.open('ciel-setup.key', os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
            try:
                info = os.fstat(descriptor)
                if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_uid != os.geteuid()
                        or stat.S_IMODE(info.st_mode) != 0o600 or info.st_size not in (64, 65)):
                    sys.exit(1)
                if not hmac.compare_digest(os.read(descriptor, 66).rstrip(b'\n'), key.encode()):
                    sys.exit(1)
            finally:
                os.close(descriptor)
        else:
            with os.fdopen(descriptor, 'wb') as stream:
                stream.write((key + '\n').encode())
                stream.flush()
                os.fsync(stream.fileno())
        os.fsync(parent)
        os.fsync(directory)
    finally:
        os.close(parent)
finally:
    os.close(directory)
'''


def setup_selection(agents, bindings, agent_id, current_entry=None, current_approval=None):
    """Use supported host configuration data, never caller-supplied owner/peer IDs."""
    if (not isinstance(agents, dict) or not isinstance(bindings, list)
            or not re.fullmatch(r'[A-Za-z0-9_-]{1,100}', agent_id)):
        raise InstallerError('invalid setup agent configuration')
    agent = agents.get(agent_id)
    if not isinstance(agent, dict):
        raise InstallerError('select exactly one existing OpenClaw agent')
    peers = []
    for binding in bindings:
        if not isinstance(binding, dict) or binding.get('agentId') != agent_id:
            continue
        match = binding.get('match', {})
        if not isinstance(match, dict):
            raise InstallerError('setup requires one unambiguous direct owner binding')
        peer = match.get('peer', {})
        channel = match.get('channel')
        if (not isinstance(peer, dict) or not isinstance(channel, str)
                or not re.fullmatch(r'[a-z][a-z0-9_-]{0,63}', channel) or peer.get('kind') != 'direct'
                or not isinstance(peer.get('id'), str)
                or not re.fullmatch(r'[A-Za-z0-9_+@.:-]{1,256}', peer['id'])
                or (channel == 'whatsapp' and not re.fullmatch(r'\+[1-9][0-9]{6,14}', peer['id']))):
            raise InstallerError('setup requires one unambiguous direct owner binding')
        peers.append((channel, peer['id']))
    if len(set(peers)) != 1:
        raise InstallerError('setup requires one unambiguous direct owner binding')
    channel, owner = peers[0]
    entry = current_entry or {}
    if not isinstance(entry, dict) or entry.get('enabled') is True:
        raise InstallerError('disable the existing Ciel plugin before bootstrap')
    config = entry.get('config', {})
    if (not isinstance(config, dict) or config.get('owner', owner) != owner
            or any(config.get(flag, False) is not False for flag in
                   ('approvalTransportQualified', 'schedulerQualified', 'taskToolsEnabled',
                    'taskTransportQualified', 'summaryMemoryEnabled', 'readOnlyRuntime', 'setupManagementEnabled'))):
        raise InstallerError('existing Ciel authority requires explicit operator reconciliation')
    approval = {'enabled': True, 'mode': 'targets', 'agentFilter': [agent_id],
                'targets': [{'channel': channel, 'to': owner}]}
    if current_approval not in (None, {}, approval):
        raise InstallerError('preserve the existing plugin approval routes; reconcile them before setup')
    field, allowed = setup_tool_policy(agent.get('tools', {}))
    return agent_id, owner, entry, approval, allowed, field


def setup_tool_policy(tools):
    if not isinstance(tools, dict):
        raise InstallerError('invalid agent tool policy')
    field = 'allow' if 'allow' in tools else 'alsoAllow'
    before = tools.get(field, [])
    if (not isinstance(before, list) or any(not isinstance(item, str) for item in before)
            or ('allow' in tools and tools.get('alsoAllow'))):
        raise InstallerError('invalid agent tool policy')
    return field, list(dict.fromkeys([*before, *SETUP_TOOLS]))


def setup_private(path, uid, mode, directory=False):
    """Check existing entries; never chmod/chown an unknown existing target."""
    plain_path(path)
    if path.exists():
        meta = path.stat()
        valid = stat.S_ISDIR(meta.st_mode) if directory else stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1
        if not valid or meta.st_uid != uid or stat.S_IMODE(meta.st_mode) != mode:
            raise InstallerError('unsafe existing setup file or directory')


def setup_write(path, data, uid, gid):
    setup_private(path, uid, 0o600)
    descriptor, name = tempfile.mkstemp(prefix='.ciel-setup-', dir=path.parent)
    temporary = Path(name)
    try:
        with os.fdopen(descriptor, 'wb') as stream:
            os.fchown(stream.fileno(), uid, gid)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
        descriptor = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)
    finally:
        temporary.unlink(missing_ok=True)


def setup_environment(data):
    values = {}
    for line in data.decode().splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        key, separator, value = line.partition('=')
        if (not separator or not re.fullmatch(r'[A-Z][A-Z0-9_]*', key) or key in values
                or not re.fullmatch(r'[A-Za-z0-9_./:+@=\-]+', value)):
            raise InstallerError('existing environment needs explicit operator reconciliation')
        values[key] = value
    return values


def setup_unset(stdout, path):
    """The pinned CLI reports valid-but-unset paths as structured stdout errors."""
    try:
        error = json.loads(stdout)['error']
        return (error.get('type') == 'cli_error' and isinstance(error.get('message'), str)
                and error['message'].startswith('Config path is valid but unset: ' + path + '.'))
    except (ValueError, KeyError, TypeError, AttributeError):
        return False


def bootstrap_setup(release, revision, username, agent_id, activate, openclaw_bin=None, node_bin=None):
    if platform.system() != 'Linux' or os.geteuid() != 0:
        raise InstallerError('setup requires an explicit root operator on Linux')
    lock = Path('/opt/.secretary-install.lock')
    descriptor = os.open(lock, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    try:
        return bootstrap_setup_locked(release, revision, username, agent_id, activate, openclaw_bin, node_bin)
    finally:
        os.close(descriptor)
        lock.unlink()


def bootstrap_setup_locked(release, revision, username, agent_id, activate, openclaw_bin=None, node_bin=None):
    """One operator action provisions only the fixed zero-provider setup profile."""
    import pwd
    import secrets
    import sqlite3
    verify_release(release, revision)
    if (platform.system() != 'Linux' or os.geteuid() != 0 or release != Path('/opt/secretary')
            or not set(SETUP_TOOLS) <= set(plugin_contract(release / 'plugins/secretary-tools.tgz'))):
        raise InstallerError('setup requires root on Linux and the installed reviewed release with setup tools')
    inactive_service(Path('/'), True)
    account = pwd.getpwnam(username)
    if account.pw_uid == 0:
        raise InstallerError('select the existing non-root OpenClaw OS user')
    try:
        core = pwd.getpwnam('secretary')
    except KeyError:
        if any(path.exists() or path.is_symlink() for path in (Path('/etc/secretary'), Path('/var/lib/secretary'))):
            raise InstallerError('existing Core directories without a service identity require reconciliation')
        run(['/usr/sbin/useradd', '--system', '--user-group', '--no-create-home',
             '--home-dir', '/var/lib/secretary', '--shell', '/usr/sbin/nologin', 'secretary'],
            label='inactive dedicated Core account preparation', timeout=30)
        core = pwd.getpwnam('secretary')
    if account.pw_uid == 0 or core.pw_uid == 0 or core.pw_uid == account.pw_uid:
        raise InstallerError('OpenClaw and Core require distinct existing non-root users')
    home = plain_path(Path(account.pw_dir))
    host = home / '.openclaw'
    setup_private(host, account.pw_uid, 0o700, True)
    if not host.is_dir():
        raise InstallerError('existing OpenClaw state is required')
    executable = openclaw_bin or shutil.which('openclaw')
    node = node_bin or shutil.which('node')
    if not executable or not node or not Path(executable).is_absolute() or not Path(node).is_absolute():
        raise InstallerError('explicit absolute OpenClaw/Node executable paths are required when sudo hides the user PATH')
    child_path = str(Path(node).parent) + os.pathsep + os.environ.get('PATH', '/usr/local/bin:/usr/bin:/bin')
    operator_environment = {'PATH': '/usr/sbin:/usr/bin:/bin', 'LANG': 'C.UTF-8'}
    def host_command(arguments, optional=False):
        result = subprocess.run(['runuser', '-u', username, '--', 'env', '-i',
                                 'HOME=' + str(home), 'USER=' + username, 'LOGNAME=' + username,
                                 'PATH=' + child_path, 'OPENCLAW_STATE_DIR=' + str(host),
                                 'OPENCLAW_CONFIG_PATH=' + str(host / 'openclaw.json'),
                                 executable, *arguments], env=operator_environment,
                                capture_output=True, text=True, timeout=120)
        if result.returncode:
            if optional and arguments[:2] == ['config', 'get'] and setup_unset(result.stdout, arguments[2]):
                return None
            raise InstallerError('OpenClaw setup step unconfirmed; inspect Core/plugin state before retrying')
        return result.stdout
    def get(path, optional=False):
        data = host_command(['config', 'get', path, '--json'], optional)
        return None if data is None else json.loads(data)
    if not re.search(r'\b2026\.10\.7\b', host_command(['--version'])):
        raise InstallerError('setup requires the pinned OpenClaw version')
    if get('plugins.enabled', True) is False:
        raise InstallerError('preserve the existing global plugin disable policy')
    agents, bindings = get('agents.entries'), get('bindings')
    agent_key, owner, entry, approval, allowed, tool_field = setup_selection(
        agents, bindings, agent_id, get('plugins.entries.secretary-tools', True), get('approvals.plugin', True))
    deny = get('plugins.deny', True) or []
    if not isinstance(deny, list) or any(not isinstance(value, str) for value in deny):
        raise InstallerError('invalid existing plugin deny policy')
    global_tools = get('tools', True) or {}
    if not isinstance(global_tools, dict):
        raise InstallerError('invalid global tool policy')
    global_allowed = setup_tool_policy(global_tools)[1] if 'allow' in global_tools else None
    config_dir, state = Path('/etc/secretary'), Path('/var/lib/secretary')
    for path, uid, gid, mode in ((config_dir, 0, core.pw_gid, 0o750), (state, core.pw_uid, core.pw_gid, 0o700)):
        plain_path(path)
        if not path.exists():
            path.mkdir(mode=mode)
            descriptor = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                os.fchown(descriptor, uid, gid)
                os.fchmod(descriptor, mode)
            finally:
                os.close(descriptor)
    setup_private(state, core.pw_uid, 0o700, True)
    if not state.is_dir():
        raise InstallerError('the existing private Core state directory is required')
    for file in state.iterdir():
        setup_private(file, core.pw_uid, 0o600)
        if file.name not in ('registry.json', 'secretary.lock', 'secretary.sqlite3', 'secretary.sqlite3-wal', 'secretary.sqlite3-shm'):
            raise InstallerError('unknown Core state requires operator reconciliation')
    database = state / 'secretary.sqlite3'
    if database.exists():
        try:
            with sqlite3.connect(database.as_uri() + '?mode=ro', uri=True) as db:
                tables = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
                if ('setup_binding' not in tables or tables.intersection(('readonly_runtime_binding', 'read_tasks', 'write_task_binding'))
                        or db.execute('SELECT owner,agent FROM setup_binding WHERE singleton=1').fetchall() != [(owner, agent_id)]):
                    raise InstallerError('foreign or legacy Core journal requires operator reconciliation')
        except sqlite3.Error:
            raise InstallerError('setup journal cannot be inspected safely') from None
    environment = config_dir / 'service.env'
    setup_private(environment, core.pw_uid, 0o600)
    values = setup_environment(environment.read_bytes()) if environment.exists() else {}
    if (values.get('SECRETARY_OWNER', owner) != owner or any(values.get(flag, 'false') != 'false'
            for flag in ('SECRETARY_WRITES_ENABLED', 'SECRETARY_WRITE_TASKS_ENABLED', 'SECRETARY_MOCK_MODE'))):
        raise InstallerError('existing Core authority requires operator reconciliation')
    if not config_dir.is_dir() or config_dir.stat().st_uid != 0 or stat.S_IMODE(config_dir.stat().st_mode) != 0o750:
        raise InstallerError('protected /etc/secretary directory is required')
    plain_path(config_dir)
    key_dir = host / 'credentials'
    setup_private(key_dir, account.pw_uid, 0o700, True)
    key_file = key_dir / 'ciel-setup.key'
    setup_private(key_file, account.pw_uid, 0o600)
    key = values.get('SECRETARY_SETUP_TOKEN')
    if key_file.exists():
        if key is None:
            raise InstallerError('native setup key has no matching private Core key')
    elif key is not None:
        raise InstallerError('existing setup key has no matching native key file')
    else:
        key = secrets.token_hex(32)
    if not re.fullmatch(r'[a-f0-9]{64}', key):
        raise InstallerError('invalid setup key')
    for name in ('SECRETARY_CORE_TOKEN', 'SECRETARY_APPROVAL_TOKEN'):
        values.setdefault(name, secrets.token_hex(32))
    if len({key, values['SECRETARY_CORE_TOKEN'], values['SECRETARY_APPROVAL_TOKEN']}) != 3:
        raise InstallerError('distinct setup, source and approval credentials are required')
    registry = state / 'registry.json'
    source_registry = Path(values.get('SECRETARY_CONFIG', '/etc/secretary/registry.json'))
    if source_registry != registry and source_registry.exists():
        # No automatic migration, downgrade or reset of a previously registered resource.
        raise InstallerError('existing registry needs explicit protected migration; nothing is overwritten')
    if registry.exists():
        run([str(release / 'bin/secretary-core'), 'registry', 'check', '--config', str(registry), '--profile', 'readonly'], label='offline read-only registry validation')
    unit = Path('/etc/systemd/system/secretary-core.service')
    plain_path(unit)
    if unit.read_bytes() != (release / 'templates/secretary-core.service').read_bytes():
        raise InstallerError('installed production unit differs from the verified release')
    dropins = unit.with_name(unit.name + '.d')
    plain_path(dropins)
    if dropins.exists() and (dropins.stat().st_uid != 0 or stat.S_IMODE(dropins.stat().st_mode) & 0o022
                            or any(item.name != '10-ciel-setup.conf' for item in dropins.iterdir())):
        raise InstallerError('preserve existing service overrides; reconcile them before setup')
    dropin = dropins / '10-ciel-setup.conf'
    if dropin.exists() and (dropin.is_symlink() or dropin.stat().st_uid != 0 or dropin.stat().st_nlink != 1
                           or stat.S_IMODE(dropin.stat().st_mode) != 0o644 or dropin.read_bytes() != SETUP_DROPIN):
        raise InstallerError('managed setup override differs')
    effective_dropins = run(['systemctl', 'show', 'secretary-core.service', '-p', 'DropInPaths', '--value'],
                           label='read-only service overrides inspection', timeout=30)
    if effective_dropins not in ('', str(dropin)):
        raise InstallerError('preserve effective service overrides; reconcile them before setup')
    # Services/plugin remain inactive while private account/config preparation occurs.
    # From here a failure stays disabled;
    # backups are private and no rollback pretends an external CLI was atomic.
    backup = Path(tempfile.mkdtemp(prefix='.ciel-before-setup-', dir=config_dir))
    if environment.exists():
        shutil.copyfile(environment, backup / 'service.env')
        (backup / 'service.env').chmod(0o600)
    backup_config = json.dumps({'entry': entry, 'approval': get('approvals.plugin', True), 'agent_tool_field': tool_field,
                                'agent_tool_names': agents[agent_key].get('tools', {}).get(tool_field),
                                'global_allow': global_tools.get('allow')}).encode()
    (backup / 'openclaw-selection.json').write_bytes(backup_config)
    (backup / 'openclaw-selection.json').chmod(0o600)
    # Drop root before touching user-owned paths. The key travels through a
    # private pipe, never argv/environment or model output; child IO holds dir FDs.
    native_key = subprocess.run(['runuser', '-u', username, '--', '/usr/bin/python3', '-c',
                                 SETUP_NATIVE_KEY_CODE, str(host)], input=key,
                                env=operator_environment, capture_output=True, text=True, timeout=30)
    if native_key.returncode:
        raise InstallerError('native setup key preparation failed; inspect the private pair before retrying')
    values.update({'SECRETARY_STATE_DIR': str(state), 'SECRETARY_CONFIG': str(registry),
                   'SECRETARY_OWNER': owner, 'SECRETARY_SETUP_AGENT': agent_id,
                   'SECRETARY_SETUP_TOKEN': key, 'SECRETARY_SETUP_ENABLED': 'true',
                   'SECRETARY_WRITES_ENABLED': 'false', 'SECRETARY_WRITE_TASKS_ENABLED': 'false',
                   'SECRETARY_MOCK_MODE': 'false'})
    values.setdefault('GOOGLE_APPLICATION_CREDENTIALS', '/etc/secretary/google-service-account.json')
    setup_write(environment, ''.join(name + '=' + value + '\n' for name, value in sorted(values.items())).encode(), core.pw_uid, core.pw_gid)
    # Hold the selected plugin disabled during archive replacement and config edits.
    host_command(['config', 'set', 'plugins.deny', json.dumps(list(dict.fromkeys([*deny, 'secretary-tools']))), '--json'])
    host_command(['plugins', 'install', str(release / 'plugins/secretary-tools.tgz'), '--force', '--no-enable', '--accept-capabilities'])
    config = dict(entry.get('config', {}))
    config.update({'owner': owner, 'coreUrl': 'http://127.0.0.1:8787', 'setupOnly': True,
                   'setupAgentId': agent_id, 'setupKeyFile': str(key_file),
                   'setupChannel': approval['targets'][0]['channel']})
    host_command(['config', 'set', 'plugins.entries.secretary-tools', json.dumps({**entry, 'enabled': False, 'config': config}), '--json'])
    host_command(['config', 'set', 'approvals.plugin', json.dumps(approval), '--json'])
    if get('agents.entries') != agents or get('bindings') != bindings:
        raise InstallerError('agent routing changed during bootstrap; plugin remains disabled')
    host_command(['config', 'set', f'agents.entries.{agent_key}.tools.{tool_field}', json.dumps(allowed), '--json'])
    if global_allowed is not None:
        if get('tools') != global_tools:
            raise InstallerError('global tool policy changed during bootstrap; plugin remains disabled')
        host_command(['config', 'set', 'tools.allow', json.dumps(global_allowed), '--json'])
    host_command(['config', 'validate'])
    if not dropins.exists():
        dropins.mkdir(mode=0o755)
    if not dropin.exists():
        descriptor = os.open(dropin, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
        with os.fdopen(descriptor, 'wb') as stream:
            stream.write(SETUP_DROPIN)
            stream.flush()
            os.fsync(stream.fileno())
    run(['systemctl', 'daemon-reload'], label='setup-only unit reload', timeout=30)
    if activate:
        result = subprocess.run(['systemctl', 'start', 'secretary-core.service'], capture_output=True, timeout=30)
        if result.returncode:
            raise InstallerError('setup-only service start unconfirmed; inspect state before retrying')
        setup_health(key, owner, agent_id)
        host_command(['plugins', 'enable', 'secretary-tools'])
    return {'source_commit': revision, 'setup_prepared': True, 'setup_activation_requested': activate,
            'production_writes': False, 'source_runtime_enabled': False, 'live_approval_verified': False}


def setup_health(key, owner, agent):
    """Authenticate the zero-provider process before requesting plugin enablement."""
    import hashlib
    import hmac
    import time
    import urllib.error
    import urllib.request
    import uuid
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    for _ in range(10):
        try:
            with client.open('http://127.0.0.1:8787/v1/setup/challenge', timeout=1) as response:
                value = json.loads(response.read(4097))
            generation = value['generation']
            if not isinstance(generation, str) or str(uuid.UUID(generation)) != generation:
                raise ValueError('invalid generation')
            data = ('ciel.setup.server.v1\0' + generation + '\0' + owner + '\0' + agent).encode()
            expected = hmac.new(key.encode(), data, hashlib.sha256).hexdigest()
            if not isinstance(value['proof'], str) or not hmac.compare_digest(expected, value['proof']):
                raise ValueError('invalid proof')
            return
        except (OSError, ValueError, KeyError, TypeError, urllib.error.URLError):
            time.sleep(0.2)
    raise InstallerError('setup service proof unconfirmed; inspect state before retrying or enabling the plugin')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=('plan', 'stage', 'verify', 'install-files', 'setup'))
    parser.add_argument('--source', type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument('--revision', required=True, help='full reviewed source commit')
    parser.add_argument('--output', type=Path, help='new release directory outside the checkout')
    parser.add_argument('--release', type=Path, help='trusted staged release to verify or install')
    parser.add_argument('--offline', action='store_true', help='skip JS install; require prior frozen dependencies, use Cargo offline')
    parser.add_argument('--root', type=Path, default=Path('/'), help='target filesystem root; non-/ is for disposable offline staging')
    parser.add_argument('--openclaw-user', help='existing non-root OpenClaw OS user; setup only')
    parser.add_argument('--agent', help='existing agent with exactly one direct owner route; setup only')
    parser.add_argument('--activate-setup', action='store_true', help='explicitly start/enable only the zero-provider setup profile')
    parser.add_argument('--openclaw-bin', help='absolute existing OpenClaw executable; setup only')
    parser.add_argument('--node-bin', help='absolute existing supported Node executable; setup only')
    args = parser.parse_args()
    try:
        if args.command == 'setup':
            if args.release is None or args.root != Path('/') or not args.openclaw_user or not args.agent:
                raise InstallerError('setup requires --release, --openclaw-user and --agent on the actual host')
            print(json.dumps(bootstrap_setup(args.release, args.revision, args.openclaw_user, args.agent,
                                             args.activate_setup, args.openclaw_bin, args.node_bin)))
            return 0
        if args.command == 'install-files':
            if args.release is None:
                raise InstallerError('--release is required')
            print(json.dumps(install_files(args.release, args.revision, args.root)))
            return 0
        if args.command == 'verify':
            if args.release is None:
                raise InstallerError('--release is required')
            verify_release(args.release, args.revision)
            print(json.dumps({'verified': True, 'source_commit': args.revision}))
            return 0
        source = reviewed_source(args.source, args.revision)
        if args.command == 'stage':
            if args.output is None:
                raise InstallerError('--output is required')
            print(json.dumps(stage(source, args.revision, args.output, args.offline)))
            return 0
        print(json.dumps({'source_commit': args.revision, 'starts_services': False,
                          'activates_plugins': False, 'production_writes': False,
                          'prerequisites': {'node': '>=24.22.1 <25 || >=26.12.1',
                                            'bun': '1.2.21', 'rust': '1.95.0', 'openclaw': '2026.10.7'}}))
        return 0
    except (InstallerError, OSError, ValueError, subprocess.SubprocessError, tarfile.TarError, KeyError, TypeError, AttributeError) as error:
        message = str(error) if isinstance(error, InstallerError) else 'local prerequisites or command failed'
        print('Installer denied: ' + message, file=sys.stderr)
        return 1


if __name__ == '__main__':
    raise SystemExit(main())
