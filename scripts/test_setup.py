"""Pure bootstrap decisions and private-file effects; no privileged host invocation."""
import importlib.util
import os
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest

spec = importlib.util.spec_from_file_location('ciel_installer', Path(__file__).with_name('install.py'))
install = importlib.util.module_from_spec(spec)
spec.loader.exec_module(install)


class BoundedSetup(unittest.TestCase):
    def test_unset_cli_value_does_not_hide_other_errors_or_another_path(self):
        value = '{"ok":false,"error":{"type":"cli_error","message":"Config path is valid but unset: approvals.plugin. The runtime default applies."}}'
        self.assertTrue(install.setup_unset(value, 'approvals.plugin'))
        self.assertFalse(install.setup_unset(value, 'plugins.enabled'))
        for value in ('', '{}', '{"error":{"type":"cli_error","message":"Permission denied"}}'):
            self.assertFalse(install.setup_unset(value, 'approvals.plugin'))

    def test_native_key_io_is_owner_scoped_and_never_outputs_key(self):
        with tempfile.TemporaryDirectory(prefix='ciel-setup-native-key-') as temporary:
            directory = Path(temporary).resolve()
            for key, expected in [('1' * 64, 0), ('1' * 64, 0), ('2' * 64, 1)]:
                result = subprocess.run([sys.executable, '-c', install.SETUP_NATIVE_KEY_CODE, str(directory)],
                                        input=key, capture_output=True, text=True)
                self.assertEqual(result.returncode, expected)
                self.assertEqual(result.stdout, '')
                self.assertNotIn(key, result.stderr)
            path = directory / 'credentials/ciel-setup.key'
            self.assertEqual(path.read_text(), '1' * 64 + '\n')
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            path.unlink()
            path.symlink_to('/etc/passwd')
            result = subprocess.run([sys.executable, '-c', install.SETUP_NATIVE_KEY_CODE, str(directory)],
                                    input='1' * 64, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, '')

    def fixture(self):
        agents = {'owner-agent': {'tools': {'alsoAllow': ['existing_tool']}}, 'other-agent': {}}
        bindings = [{'agentId': 'owner-agent', 'match': {'channel': 'whatsapp', 'accountId': '*',
                    'peer': {'kind': 'direct', 'id': '+15555550123'}}}]
        return agents, bindings

    def test_selects_exact_existing_owner_without_expanding_shell_or_other_agent(self):
        agents, bindings = self.fixture()
        index, owner, entry, route, allow, field = install.setup_selection(agents, bindings, 'owner-agent')
        self.assertEqual((index, owner), ('owner-agent', '+15555550123'))
        self.assertEqual(allow, ['existing_tool', *install.SETUP_TOOLS])
        self.assertEqual(field, 'alsoAllow')
        self.assertEqual(route, {'enabled': True, 'mode': 'targets', 'agentFilter': ['owner-agent'],
                                'targets': [{'channel': 'whatsapp', 'to': owner}]})
        self.assertEqual(entry, {})
        self.assertEqual(agents['other-agent'], {})
        repeated = install.setup_selection(agents, bindings, 'owner-agent', current_approval=route)
        self.assertEqual(repeated[3], route)

    def test_direct_owner_approval_route_is_not_limited_to_whatsapp(self):
        agents, _ = self.fixture()
        bindings = [{'agentId': 'owner-agent', 'match': {'channel': 'telegram',
                    'peer': {'kind': 'direct', 'id': '123456789'}}}]
        result = install.setup_selection(agents, bindings, 'owner-agent')
        self.assertEqual(result[1], '123456789')
        self.assertEqual(result[3]['targets'], [{'channel': 'telegram', 'to': '123456789'}])

    def test_existing_allowlist_is_extended_without_conflicting_also_allow(self):
        field, names = install.setup_tool_policy({'allow': ['existing'], 'deny': ['exec']})
        self.assertEqual(field, 'allow')
        self.assertEqual(names, ['existing', *install.SETUP_TOOLS])
        with self.assertRaisesRegex(install.InstallerError, 'invalid agent tool policy'):
            install.setup_tool_policy({'allow': ['existing'], 'alsoAllow': ['different']})

    def test_rejects_ambiguous_missing_or_group_binding_without_guessing_owner(self):
        agents, bindings = self.fixture()
        for bad in ([], [*bindings, {'agentId': 'owner-agent', 'match': {'channel': 'whatsapp',
                     'peer': {'kind': 'direct', 'id': '+15555550124'}}}],
                    [{'agentId': 'owner-agent', 'match': {'channel': 'whatsapp', 'peer': {'kind': 'group', 'id': 'private'}}}],
                    [{'agentId': 'owner-agent', 'match': {'channel': 'whatsapp'}}]):
            with self.assertRaisesRegex(install.InstallerError, 'unambiguous direct owner'):
                install.setup_selection(agents, bad, 'owner-agent')

    def test_preserves_foreign_approval_routes_owner_and_enabled_authority(self):
        agents, bindings = self.fixture()
        for entry in ({'enabled': True}, {'config': {'owner': '+15555550124'}},
                      {'config': {'summaryMemoryEnabled': True}}, {'config': {'approvalTransportQualified': True}}):
            with self.assertRaises(install.InstallerError):
                install.setup_selection(agents, bindings, 'owner-agent', entry)
        with self.assertRaisesRegex(install.InstallerError, 'preserve the existing'):
            install.setup_selection(agents, bindings, 'owner-agent', current_approval={'enabled': True, 'mode': 'both'})

    def test_environment_has_no_expansion_duplicate_keys_or_unsafe_values(self):
        self.assertEqual(install.setup_environment(b'# template\nSECRETARY_WRITES_ENABLED=false\n'), {'SECRETARY_WRITES_ENABLED': 'false'})
        for data in (b'KEY=$(id)', b'KEY=one\nKEY=two', b'KEY="value"', b'export KEY=value', b'KEY=x y'):
            with self.assertRaisesRegex(install.InstallerError, 'environment needs explicit'):
                install.setup_environment(data)

    def test_private_publication_rejects_link_modes_and_keeps_original(self):
        with tempfile.TemporaryDirectory(prefix='ciel-setup-test-') as temporary:
            path = Path(temporary).resolve() / 'environment'
            install.setup_write(path, b'fixture', os.geteuid(), os.getegid())
            self.assertEqual(path.read_bytes(), b'fixture')
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            path.chmod(0o644)
            with self.assertRaisesRegex(install.InstallerError, 'unsafe existing'):
                install.setup_write(path, b'replacement', os.geteuid(), os.getegid())
            self.assertEqual(path.read_bytes(), b'fixture')
            path.unlink()
            path.symlink_to('/etc/passwd')
            with self.assertRaisesRegex(install.InstallerError, 'symlinked release paths'):
                install.setup_write(path, b'replacement', os.geteuid(), os.getegid())


if __name__ == '__main__':
    unittest.main()
