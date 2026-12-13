#!/usr/bin/env python3
"""Linux-only consent profile integration using synthetic private state and keys."""
import ctypes
import hashlib
import hmac
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import uuid

from verify_setup_profile import protected_child

ROOT = Path(__file__).resolve().parent.parent
ENTRY = ['service', 'permissions', '--adopt-ledger']
BINDING = {'owner': 'synthetic-owner', 'agent': 'synthetic-agent', 'deployment': 'fixture-deployment'}


class Profile:
    def __init__(self, binary, directory):
        self.binary, self.directory = binary, directory
        self.keys = {role: secrets.token_hex(32) for role in ('native', 'operator')}
        self.environment = {name: os.environ[name] for name in ('PATH', 'LANG', 'LC_ALL') if name in os.environ}
        self.environment.update(CIEL_PERMISSION_CONTROL_ENABLED='true', SECRETARY_OWNER=BINDING['owner'],
                                CIEL_PERMISSION_AGENT=BINDING['agent'], CIEL_PERMISSION_DEPLOYMENT=BINDING['deployment'],
                                CIEL_PERMISSION_TIMEZONE='UTC', SECRETARY_STATE_DIR=str(directory),
                                CIEL_PERMISSION_NATIVE_KEY=self.keys['native'], CIEL_PERMISSION_OPERATOR_KEY=self.keys['operator'],
                                GOOGLE_APPLICATION_CREDENTIALS='/nonexistent/SYNTHETIC_MUST_NOT_READ')
        self.client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.process = None
        self.generation = None

    def mac(self, role, *parts):
        return hmac.new(self.keys[role].encode(), b''.join(parts), hashlib.sha256).hexdigest()

    def start(self):
        self.process = subprocess.Popen([str(self.binary), *ENTRY], env=self.environment,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, preexec_fn=protected_child)
        for _ in range(60):
            assert self.process.poll() is None, 'permission fixture exited before authenticated readiness'
            try:
                for role in self.keys:
                    with self.client.open(f'http://127.0.0.1:8787/v1/permissions/{role}/challenge', timeout=0.2) as response:
                        assert response.headers['cache-control'] == 'no-store'
                        hello = json.loads(response.read(32769))
                    generation = hello['generation']
                    assert str(uuid.UUID(generation)) == generation
                    expected = self.mac(role, b'ciel.permission.server.v1\0', role.encode(), b'\0', generation.encode(),
                                        b'\0', BINDING['owner'].encode(), b'\0', BINDING['agent'].encode(),
                                        b'\0', BINDING['deployment'].encode())
                    assert hmac.compare_digest(hello['proof'], expected)
                    if role == 'native':
                        self.generation = generation
                    else:
                        assert generation == self.generation
                return
            except (OSError, ValueError, KeyError, urllib.error.URLError):
                time.sleep(0.05)
        raise AssertionError('permission fixture proof deadline exceeded')

    def stop(self):
        if self.process is not None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
            self.process.stderr.close()
            self.process = None

    def frame(self, command):
        return {'generation': self.generation, 'nonce': str(uuid.uuid4()), 'binding': BINDING, 'command': command}

    def request(self, role, frame):
        data = json.dumps(frame, separators=(',', ':')).encode()
        proof = self.mac(role, b'ciel.permission.request.v1\0', role.encode(), b'\0', data)
        request = urllib.request.Request(f'http://127.0.0.1:8787/v1/permissions/{role}', data=data, method='POST',
                                         headers={'Content-Type': 'application/json', 'x-ciel-permission-proof': proof})
        try:
            response = self.client.open(request, timeout=5)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            body = response.read(32769)
            assert len(body) <= 32768
            assert response.headers['cache-control'] == 'no-store'
            actual = response.headers.get('x-ciel-permission-proof')
            if response.status == 401:
                assert actual is None
            else:
                expected = self.mac(role, b'ciel.permission.response.v1\0', role.encode(), b'\0',
                                    self.generation.encode(), b'\0', frame['nonce'].encode(), b'\0',
                                    str(response.status).encode(), b'\0', body)
                assert actual is not None and hmac.compare_digest(actual, expected)
            return response.status, json.loads(body)

    def command(self, role, command):
        return self.request(role, self.frame(command))

    def reject(self, environment, code, protected=True):
        result = subprocess.run([str(self.binary), *ENTRY], env=environment, capture_output=True,
                                timeout=5, preexec_fn=protected_child if protected else None)
        assert result.returncode != 0 and result.stdout == b''
        assert result.stderr.strip() == code.encode(), 'unexpected sanitized startup error'


def configuration_checks(profile):
    cases = []
    for flag in ('SECRETARY_SETUP_ENABLED', 'SECRETARY_WRITES_ENABLED', 'SECRETARY_WRITE_TASKS_ENABLED', 'SECRETARY_MOCK_MODE'):
        for value in ('true', '', 'False'):
            cases.append((dict(profile.environment, **{flag: value}), 'permission_incompatible_profile'))
    for name in ('SECRETARY_CORE_TOKEN', 'SECRETARY_APPROVAL_TOKEN', 'SECRETARY_SETUP_TOKEN'):
        for key in profile.keys.values():
            cases.append((dict(profile.environment, **{name: key}), 'permission_distinct_keys_required'))
    for name in ('SECRETARY_OWNER', 'CIEL_PERMISSION_AGENT', 'CIEL_PERMISSION_DEPLOYMENT',
                 'CIEL_PERMISSION_TIMEZONE', 'SECRETARY_STATE_DIR', 'CIEL_PERMISSION_NATIVE_KEY', 'CIEL_PERMISSION_OPERATOR_KEY'):
        missing = dict(profile.environment)
        del missing[name]
        cases.append((missing, 'permission_configuration_required'))
    for size in (63, 65):
        cases.append((dict(profile.environment, CIEL_PERMISSION_NATIVE_KEY='a' * size), 'permission_authentication_failed'))
    cases.extend([
        (dict(profile.environment, CIEL_PERMISSION_CONTROL_ENABLED='false'), 'permission_profile_not_enabled'),
        (dict(profile.environment, CIEL_PERMISSION_OPERATOR_KEY=profile.keys['native']), 'permission_authentication_failed'),
        (dict(profile.environment, CIEL_PERMISSION_TIMEZONE='Not/A_Timezone'), 'permission_timezone_invalid'),
        (dict(profile.environment, SECRETARY_OWNER=''), 'permission_invalid_input'),
    ])
    if ctypes.CDLL(None).prctl(39, 0, 0, 0, 0) == 0:  # PR_GET_NO_NEW_PRIVS
        profile.reject(profile.environment, 'permission_protected_identity_required', protected=False)
    else:
        print('Unprotected-child refusal not exercised: inherited NoNewPrivileges cannot be unset.')
    for environment, code in cases:
        profile.reject(environment, code)
        assert not profile.directory.exists(), 'rejected configuration reached journal IO'


def consent_and_restart(profile):
    profile.start()
    status, created = profile.command('operator', {'action': 'register', 'resource': {
        'physical_id': 'fixture-sheet', 'principal': 'fixture-service', 'alias': 'money', 'display_name': 'Money'}})
    assert status == 200 and created['ok'] is True
    resource = created['data']['resource_id']
    route = {'host': 'fixture-host', 'channel': 'test', 'account': 'account', 'conversation': 'private', 'private': True}
    status, proposed = profile.command('native', {'action': 'propose', 'request_id': 'proposal', 'resource_id': resource,
                                                 'route': route, 'scope': {'tabs': {'kind': 'all'}, 'actions': ['read']}})
    assert status == 200 and proposed['ok'] is True
    proposed = proposed['data']
    status, prepared = profile.command('native', {'action': 'prepare_delivery', 'proposal_id': 'proposal'})
    assert status == 200 and prepared['data']['claimed'] is True
    status, sent = profile.command('native', {'action': 'delivery', 'delivery_id': 'observed', 'proposal_id': 'proposal',
                                             'route': route, 'scope_digest': proposed['scope_digest'],
                                             'proposal_digest': proposed['proposal_digest'], 'state': 'sent', 'message_id': 'summary'})
    assert status == 200 and sent['ok'] is True
    decision = {'action': 'decide', 'route': route, 'sender': BINDING['owner'], 'message_id': 'reply', 'reply_to': 'summary', 'text': 'allow'}
    status, receipt = profile.command('native', decision)
    assert status == 200 and receipt['data']['outcome'] == 'accepted'
    inspect = {'action': 'inspect', 'resource_id': resource}
    status, current = profile.command('native', inspect)
    assert status == 200 and current['data']['status'] == 'active'
    assert current['data']['execution_ready'] is False
    assert current['data']['grant']['calendar_months'] == 3
    status, forbidden = profile.command('operator', decision)
    assert (status, forbidden) == (403, {'ok': False, 'error': {'code': 'permission_role_forbidden'}})
    old = profile.frame(inspect)
    assert profile.request('native', old)[0] == 200
    assert profile.request('native', old)[0] == 401
    generation = profile.generation
    backups = list(profile.directory.glob('permission-before-v1-*.sqlite3'))
    assert len(backups) == 1
    profile.stop()
    profile.start()
    assert profile.generation != generation
    assert profile.request('native', old)[0] == 401
    assert profile.command('native', inspect) == (200, current)
    assert profile.command('native', decision) == (200, receipt)
    assert profile.command('native', inspect) == (200, current)
    assert list(profile.directory.glob('permission-before-v1-*.sqlite3')) == backups
    profile.stop()
    profile.reject(dict(profile.environment, CIEL_PERMISSION_AGENT='foreign'), 'permission_binding_mismatch')
    with sqlite3.connect(profile.directory / 'secretary.sqlite3') as db:
        assert db.execute('SELECT agent FROM permission_runtime_binding').fetchone() == (BINDING['agent'],)
        assert db.execute('SELECT count(*) FROM permission_grants').fetchone() == (1,)


def main():
    assert os.uname().sysname == 'Linux', 'this is the Linux permission runtime check'
    assert os.geteuid() != 0, 'run the verifier as its non-root SDK user'
    binary = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug/secretary-core'
    assert binary.is_file(), 'cargo test must build the real Core entry first'
    with socket.socket() as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        probe.bind(('127.0.0.1', 8787))
    with tempfile.TemporaryDirectory(prefix='ciel-permission-profile-') as temporary:
        root = Path(temporary).resolve()
        profile = Profile(binary, root / 'state')
        try:
            configuration_checks(profile)
            consent_and_restart(profile)
        finally:
            profile.stop()
        partial = root / 'partial'
        partial.mkdir(mode=0o700)
        with sqlite3.connect(partial / 'secretary.sqlite3') as db:
            db.execute('CREATE TABLE agentic_schema_versions (sentinel TEXT)')
            db.execute("INSERT INTO agentic_schema_versions VALUES ('retained')")
        invalid = Profile(binary, partial)
        invalid.reject(invalid.environment, 'permission_schema_mismatch')
        with sqlite3.connect(partial / 'secretary.sqlite3') as db:
            assert db.execute('SELECT sentinel FROM agentic_schema_versions').fetchone() == ('retained',)
            assert db.execute("SELECT count(*) FROM sqlite_master WHERE name='permission_runtime_binding'").fetchone() == (0,)
        assert list(partial.glob('permission-before-v1-*.sqlite3')) == []
        blocked = root / 'not-a-directory'
        blocked.write_text('retained')
        invalid = Profile(binary, blocked)
        invalid.reject(invalid.environment, 'journal_unavailable')
        assert blocked.read_text() == 'retained'
        invalid = Profile(binary, root / 'listener-unavailable')
        with socket.socket() as occupied:
            occupied.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            occupied.bind(('127.0.0.1', 8787))
            occupied.listen()
            invalid.reject(invalid.environment, 'permission_listener_unavailable')
        with sqlite3.connect(invalid.directory / 'secretary.sqlite3') as db:
            assert db.execute('SELECT agent FROM permission_runtime_binding').fetchone() == (BINDING['agent'],)
            assert db.execute('SELECT count(*) FROM permission_grants').fetchone() == (0,)
        assert len(list(invalid.directory.glob('permission-before-v1-*.sqlite3'))) == 1
    print('Linux synthetic permission profile: configuration refusal, consent, restart/replay and failed adoption passed; no provider or live host qualification.')


if __name__ == '__main__':
    main()
