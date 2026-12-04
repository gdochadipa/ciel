"""Launcher archive CLI and host/privilege seams; no real sudo, service or provider."""
import ast
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import types
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
REVISION = 'a' * 40


def launcher_module():
    # Load the Python body without invoking its CLI; mock only external host IO.
    body = (ROOT / 'install.sh').read_text().split("<<'PY'\n", 1)[1].rsplit('\nPY', 1)[0]
    tree = ast.parse(body)
    assert isinstance(tree.body[-1], ast.Try)
    tree.body.pop()
    module = types.ModuleType('ciel_launcher')
    exec(compile(tree, str(ROOT / 'install.sh'), 'exec'), module.__dict__)
    return module


class Launcher(unittest.TestCase):
    def setUp(self):
        previous_umask = os.umask(0o077)
        os.umask(previous_umask)
        self.addCleanup(os.umask, previous_umask)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.archive = self.root / 'test.tar.gz'
        self.home = self.root / 'home'
        self.home.mkdir(mode=0o700)
        self.module = launcher_module()

    def pack(self, entries):
        with tarfile.open(self.archive, 'w:gz') as packed:
            for relative, data, kind in entries:
                entry = tarfile.TarInfo('ciel-' + REVISION + '/' + relative)
                entry.size = len(data)
                entry.type = kind
                entry.linkname = '/tmp/must-not-be-written'
                packed.addfile(entry, io.BytesIO(data) if kind == tarfile.REGTYPE else None)
        self.checksum = self.archive.with_name(self.archive.name + '.sha256')
        self.checksum.write_text(hashlib.sha256(self.archive.read_bytes()).hexdigest() + '  ' + self.archive.name + '\n')

    def regular(self):
        return [('install.py', b'import json; print(json.dumps({"verified":True}))', tarfile.REGTYPE),
                ('SETUP.md', b'Guide', tarfile.REGTYPE),
                ('skills/ciel/SKILL.md', b'Skill', tarfile.REGTYPE)]

    def cli(self, *args):
        return subprocess.run(['sh', str(ROOT / 'install.sh'), '--revision', REVISION,
                               '--archive', str(self.archive), *args], env={**os.environ, 'HOME': str(self.home)},
                              capture_output=True, text=True, timeout=20)

    def test_download_only_does_not_run_privileged_installer_commands(self):
        installer = (b'import json,sys\nassert sys.argv[1]=="verify"\n'
                     b'print(json.dumps({"verified":True}))\n')
        entries = self.regular()
        entries[0] = ('install.py', installer, tarfile.REGTYPE)
        self.pack(entries)
        result = self.cli('--download-only')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('Verified and extracted only', result.stdout)
        self.assertEqual(len(list(self.home.glob('ciel-install-*/ciel-*/SETUP.md'))), 1)

    def test_corruption_and_wrong_checksum_filename_stop_before_execution(self):
        self.pack(self.regular())
        self.archive.write_bytes(self.archive.read_bytes() + b'changed')
        result = self.cli('--download-only')
        self.assertEqual(result.returncode, 1)
        self.assertIn('checksum mismatch', result.stderr)
        self.assertNotIn('"verified"', result.stdout)
        self.checksum.write_text('a' * 64 + '  unrelated.tar.gz\n')
        result = self.cli('--download-only')
        self.assertIn('does not name', result.stderr)

    def test_traversal_links_duplicates_and_extra_operator_files_are_rejected(self):
        for bad in [('../escape', b'x', tarfile.REGTYPE), ('SETUP.md', b'', tarfile.SYMTYPE),
                    ('SETUP.md', b'', tarfile.LNKTYPE), ('SETUP.md', b'duplicate', tarfile.REGTYPE),
                    ('other.py', b'x', tarfile.REGTYPE), ('/absolute', b'x', tarfile.REGTYPE)]:
            with self.subTest(bad=bad[0:1]):
                self.pack([*self.regular(), bad])
                result = self.cli('--download-only')
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertNotIn('"verified"', result.stdout)
        self.assertFalse((self.root / 'escape').exists())

    def test_oversized_expansion_and_archive_symlink_are_rejected(self):
        self.pack(self.regular())
        work = self.root / 'unpack'
        work.mkdir()
        with patch.object(self.module, 'MAX_BYTES', self.archive.stat().st_size + 10):
            # Highly compressible member fits compressed bound, exceeds expanded bound.
            self.pack([*self.regular(), ('release/large', b'x' * 65536, tarfile.REGTYPE)])
            with self.assertRaises(self.module.LauncherError):
                self.module.unpack(self.archive, self.checksum, REVISION, work)
        link = self.root / 'linked.tar.gz'
        link.symlink_to(self.archive)
        with self.assertRaisesRegex(self.module.LauncherError, 'regular file'):
            self.module.unpack(link, self.checksum, REVISION, work)

    def test_missing_agent_and_conflicting_flags_do_not_create_download_directory(self):
        for args in ([], ['--download-only', '--activate-setup'], ['--agent', '../other']):
            result = self.cli(*args)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(list(self.home.iterdir()), [])

    def test_pax_metadata_counts_toward_complete_expanded_stream_limit(self):
        with tarfile.open(self.archive, 'w:gz', format=tarfile.PAX_FORMAT) as packed:
            for relative, data, kind in self.regular():
                member = tarfile.TarInfo('ciel-' + REVISION + '/' + relative)
                member.size = len(data)
                member.pax_headers = {'comment': 'x' * 20000}
                packed.addfile(member, io.BytesIO(data))
        self.checksum = self.archive.with_name(self.archive.name + '.sha256')
        self.checksum.write_text(hashlib.sha256(self.archive.read_bytes()).hexdigest() + '  ' + self.archive.name + '\n')
        self.assertLess(self.archive.stat().st_size, 10000)
        work = self.root / 'unpack'
        work.mkdir()
        with patch.object(self.module, 'MAX_BYTES', 10000):
            with self.assertRaisesRegex(self.module.LauncherError, 'expanded size'):
                self.module.unpack(self.archive, self.checksum, REVISION, work)
        self.assertEqual(list(work.iterdir()), [])

    def test_old_installation_and_symlink_are_preserved(self):
        installed = self.root / 'installed'
        installed.mkdir()
        receipt = installed / 'release.json'
        receipt.write_text(json.dumps({'source_commit': 'b' * 40}))
        before = receipt.read_bytes()
        with self.assertRaisesRegex(self.module.LauncherError, 'reviewed upgrade'):
            self.module.guard_installation(installed, REVISION)
        self.assertEqual(receipt.read_bytes(), before)
        receipt.write_text(json.dumps({'source_commit': REVISION}))
        self.module.guard_installation(installed, REVISION)
        linked = self.root / 'linked'
        linked.symlink_to(installed)
        with self.assertRaises(self.module.LauncherError):
            self.module.guard_installation(linked, REVISION)

    def test_pinned_sdk_skill_errors_and_non_root_host_requirements(self):
        run = self.module.subprocess.run
        def invoke(skill, code=1):
            def response(args, **kwargs):
                if args[1:] == ['--version']:
                    return subprocess.CompletedProcess(args, 0, 'OpenClaw 2026.10.7 (synthetic)', '')
                return subprocess.CompletedProcess(args, code, json.dumps(skill), '')
            with patch.object(self.module.subprocess, 'run', side_effect=response):
                return self.module.host_tools('owner-agent')
        with patch.object(self.module.os, 'geteuid', return_value=1000), \
             patch.object(self.module.platform, 'system', return_value='Linux'), \
             patch.object(self.module.platform, 'machine', return_value='x86_64'), \
             patch.object(self.module.platform, 'libc_ver', return_value=('glibc', '2.39')), \
             patch.object(self.module.shutil, 'which', side_effect=lambda name: '/usr/bin/' + name):
            missing = {'ok':False, 'error':{'type':'cli_error','message':'Skill "ciel" not found.'}}
            self.assertIsNone(invoke(missing)[3])
            self.assertIsNone(invoke(missing, 0)[3])
            for value in ({'ok':False, 'error':{'message':'Permission denied'}}, [], {'ok':False, 'error':'other'}):
                with self.assertRaises(self.module.LauncherError):
                    invoke(value)
        with patch.object(self.module.os, 'geteuid', return_value=0):
            with self.assertRaisesRegex(self.module.LauncherError, 'non-root'):
                self.module.host_tools('owner-agent')
        self.assertIs(self.module.subprocess.run, run)

    def test_privilege_order_skill_preservation_and_explicit_activation(self):
        self.pack(self.regular())
        skill = self.root / 'SKILL.md'
        skill.write_bytes(b'Skill')
        for existing, activate in ((None, False), (str(skill), True)):
            events = []
            argv = ['install.sh', '--revision', REVISION, '--archive', str(self.archive), '--agent', 'owner-agent']
            if activate:
                argv.append('--activate-setup')
            with patch.object(sys, 'argv', argv), patch.object(Path, 'home', return_value=self.home), \
                 patch.object(self.module, 'host_tools', return_value=('/bin/openclaw', '/bin/node', '/bin/sudo', existing)), \
                 patch.object(self.module, 'guard_installation'), \
                 patch.object(self.module, 'command', side_effect=lambda args, label: events.append(args)):
                self.module.main()
            self.assertEqual(events[0][2], 'verify')
            sudo = [args for args in events if args[0] == '/bin/sudo']
            self.assertEqual([args[4] for args in sudo], ['install-files', 'setup'] + (['setup'] if activate else []))
            self.assertTrue(all(args[1:3] == ['--', '/usr/bin/python3'] for args in sudo))
            self.assertTrue(all('--activate-setup' not in args for args in events) if not activate else '--activate-setup' in events[-1])
            skill_installs = [args for args in events if args[0:3] == ['/bin/openclaw', 'skills', 'install']]
            self.assertEqual(len(skill_installs), 1 if existing is None else 0)
        skill.write_bytes(b'local customizations')
        with patch.object(sys, 'argv', argv), patch.object(Path, 'home', return_value=self.home), \
             patch.object(self.module, 'host_tools', return_value=('/bin/openclaw', '/bin/node', '/bin/sudo', str(skill))), \
             patch.object(self.module, 'guard_installation'), patch.object(self.module, 'command') as commands:
            with self.assertRaisesRegex(self.module.LauncherError, 'skill differs'):
                self.module.main()
            self.assertEqual(commands.call_count, 1)  # Verification only, before sudo.
