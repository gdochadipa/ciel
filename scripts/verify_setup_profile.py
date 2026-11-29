#!/usr/bin/env python3
"""Linux-only real setup entry/protocol/restart checks, with synthetic private state."""
import ctypes
import hashlib
import hmac
import json
import os
from pathlib import Path
import sqlite3
import secrets
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parent.parent
KEY = secrets.token_hex(32)
OWNER = 'synthetic-owner'
AGENT = 'synthetic-agent'


def mac(*parts):
    return hmac.new(KEY.encode(), b''.join(parts), hashlib.sha256).hexdigest()


def protected_child():
    if ctypes.CDLL(None).prctl(38, 1, 0, 0, 0) != 0:  # PR_SET_NO_NEW_PRIVS
        os._exit(71)


class Profile:
    def __init__(self, binary, directory):
        self.binary, self.directory = binary, directory
        self.environment = {key: os.environ[key] for key in ('PATH', 'LANG', 'LC_ALL') if key in os.environ}
        self.environment.update(SECRETARY_SETUP_ENABLED='true', SECRETARY_SETUP_TOKEN=KEY,
                                SECRETARY_OWNER=OWNER, SECRETARY_SETUP_AGENT=AGENT,
                                SECRETARY_STATE_DIR=str(directory), SECRETARY_WRITES_ENABLED='false',
                                SECRETARY_WRITE_TASKS_ENABLED='false', SECRETARY_MOCK_MODE='false',
                                GOOGLE_APPLICATION_CREDENTIALS='/nonexistent/SYNTHETIC_MUST_NOT_READ')
        self.client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.process = None
        self.generation = None

    def start(self):
        self.process = subprocess.Popen([str(self.binary), 'service', 'setup'], env=self.environment,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                        preexec_fn=protected_child)
        for _ in range(60):
            if self.process.poll() is not None:
                raise AssertionError('synthetic setup process exited before authenticated readiness')
            try:
                with self.client.open('http://127.0.0.1:8787/v1/setup/challenge', timeout=0.2) as response:
                    hello = json.loads(response.read(4097))
                generation = hello['generation']
                assert str(uuid.UUID(generation)) == generation
                assert hmac.compare_digest(hello['proof'], mac(b'ciel.setup.server.v1\0', generation.encode(),
                                                               b'\0', OWNER.encode(), b'\0', AGENT.encode()))
                self.generation = generation
                return
            except (OSError, ValueError, KeyError, urllib.error.URLError):
                time.sleep(0.05)
        raise AssertionError('synthetic setup process proof unavailable')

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

    def command(self, command):
        nonce = str(uuid.uuid4())
        data = json.dumps({'generation': self.generation, 'nonce': nonce,
                           'agent_id': AGENT, 'command': command}, separators=(',', ':')).encode()
        request = urllib.request.Request('http://127.0.0.1:8787/v1/setup', data=data, method='POST',
                                         headers={'Content-Type': 'application/json',
                                                  'x-ciel-setup-proof': mac(b'ciel.setup.request.v1\0', data)})
        try:
            response = self.client.open(request, timeout=5)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            body = response.read(32769)
            assert len(body) <= 32768
            expected = mac(b'ciel.setup.response.v1\0', nonce.encode(), b'\0', str(response.status).encode(), b'\0', body)
            assert hmac.compare_digest(response.headers['x-ciel-setup-proof'], expected)
            return json.loads(body)

    def preview(self, alias):
        result = self.command({'action': 'preview', 'operation_id': str(uuid.uuid4()), 'selection': {
            'resources': [{'kind': 'document', 'alias': alias, 'id': 'synthetic-' + alias}]}})
        assert result['ok'] and result['data']['state'] == 'previewed'
        return result['data']

    def approve(self, preview, decision='approve'):
        result = self.command({'action': 'decide', 'operation_id': preview['operation_id'],
                               'preview_digest': preview['preview_digest'], 'decision': decision})
        assert result['ok'] and result['data']['state'] == ('approved' if decision == 'approve' else 'rejected')


def main():
    assert os.uname().sysname == 'Linux', 'this is the Linux setup runtime check'
    assert os.geteuid() != 0, 'run the full verifier as its non-root SDK user'
    binary = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug/secretary-core'
    assert binary.is_file(), 'cargo test must build the actual Core entry first'
    with tempfile.TemporaryDirectory(prefix='ciel-setup-profile-') as temporary:
        directory = Path(temporary).resolve()
        directory.chmod(0o700)
        profile = Profile(binary, directory)
        wrong = subprocess.run([str(binary)], env=profile.environment, capture_output=True, timeout=5)
        assert wrong.returncode and b'explicit service setup entry' in wrong.stderr
        invalid = dict(profile.environment, SECRETARY_WRITES_ENABLED='true')
        wrong = subprocess.run([str(binary), 'service', 'setup'], env=invalid, preexec_fn=protected_child,
                               capture_output=True, timeout=5)
        assert wrong.returncode and b'setup_incompatible_profile' in wrong.stderr
        try:
            profile.start()
            assert profile.command({'action': 'status'})['data']['provider_access'] is False
            denied = profile.preview('denied')
            profile.approve(denied, 'reject')
            assert profile.command({'action': 'apply', 'operation_id': denied['operation_id']})['error']['code'] == 'setup_approval_required'
            assert not (directory / 'registry.json').exists()
            selected = profile.preview('notes')
            profile.approve(selected)
            applied = profile.command({'action': 'apply', 'operation_id': selected['operation_id']})
            assert applied['data']['state'] == 'applied'
            inode = (directory / 'registry.json').stat().st_ino
            assert profile.command({'action': 'apply', 'operation_id': selected['operation_id']}) == applied
            assert (directory / 'registry.json').stat().st_ino == inode
            menu = profile.command({'action': 'menu'})['data']
            assert menu['menu']['resources'][0]['permission'] == 'read_only'
            activation = profile.command({'action': 'preview_activation', 'operation_id': str(uuid.uuid4()),
                                          'resources': [{'kind': 'document', 'alias': 'notes'}]})['data']
            assert activation['action'] == 'request_source_activation'
            profile.approve(activation)
            requested = profile.command({'action': 'apply', 'operation_id': activation['operation_id']})['data']
            assert requested['activation_requested'] is True and requested['business_tools_enabled'] is False
            assert (directory / 'registry.json').stat().st_ino == inode
            stale = profile.preview('old-approved')
            profile.approve(stale)
            lost = profile.preview('lost-completion')
            profile.approve(lost)
            with sqlite3.connect(directory / 'secretary.sqlite3') as db:
                db.execute("CREATE TRIGGER fixture_lost BEFORE UPDATE ON operations WHEN NEW.state='applied' BEGIN SELECT RAISE(ABORT,'synthetic'); END")
            unknown = profile.command({'action': 'apply', 'operation_id': lost['operation_id']})
            assert unknown['error']['code'] == 'setup_outcome_unknown'
            inode = (directory / 'registry.json').stat().st_ino
            profile.stop()
            with sqlite3.connect(directory / 'secretary.sqlite3') as db:
                db.execute('DROP TRIGGER fixture_lost')
            profile.start()
            rejected = profile.command({'action': 'apply', 'operation_id': stale['operation_id']})
            assert rejected['error']['code'] == 'setup_new_preview_required'
            observed = profile.command({'action': 'status', 'operation_id': lost['operation_id']})
            assert observed['data']['state'] == 'applied'
            assert (directory / 'registry.json').stat().st_ino == inode
            current = profile.command({'action': 'status'})
            assert len(current['data']['registry']['documents']) == 2
        finally:
            profile.stop()
    print('Linux synthetic setup profile: authenticated commands, denial, replay, lost completion and restart passed; no provider or live owner/UI qualification.')


if __name__ == '__main__':
    main()
