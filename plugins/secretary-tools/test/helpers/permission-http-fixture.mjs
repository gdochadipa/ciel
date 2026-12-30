import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { createHmac, randomUUID } from 'node:crypto';
import { mkdtemp, realpath, writeFile, rm, lstat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, isAbsolute } from 'node:path';
const workspace = fileURLToPath(new URL('../../../../', import.meta.url));
let compiledExecutable;
async function fixtureExecutable() {
  const supplied = process.env.CIEL_PERMISSION_HTTP_FIXTURE_BIN;
  if (supplied !== undefined) {
    if (!isAbsolute(supplied)) throw new Error('Absolute fixture executable required');
    const metadata = await lstat(supplied);
    if (!metadata.isFile() || (metadata.mode & 0o111) === 0) throw new Error('Regular executable fixture required');
    return supplied;
  }
  if (compiledExecutable === undefined) {
    const build = spawnSync('cargo', ['test', '--offline', '--locked', '-p', 'secretary-core', '--test', 'permission_controller_fixture', '--no-run', '--message-format=json'], { cwd: workspace, encoding: 'utf8', timeout: 120000, maxBuffer: 4 * 1024 * 1024 });
    if (build.status !== 0) throw new Error(build.stderr?.slice(-2048) ?? 'Fixture build failed');
    const artifacts = build.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line)).filter(event => event.reason === 'compiler-artifact' && event.target?.name === 'permission_controller_fixture' && typeof event.executable === 'string');
    if (artifacts.length !== 1) throw new Error('Expected one permission HTTP fixture');
    compiledExecutable = artifacts[0].executable;
  }
  return compiledExecutable;
}
function validTime(now) { return Number.isSafeInteger(now) && now > 0 && now <= 8640000000000; }
export async function permissionHttpFixture({ owner = 'owner', now } = {}) {
  if (now !== undefined && !validTime(now)) throw new Error('Invalid fixture time');
  const executable = await fixtureExecutable();
  const directory = await realpath(await mkdtemp(join(tmpdir(), 'ciel-permission-http-')));
  await writeFile(join(directory, '.ciel-permission-fixture'), 'synthetic-only\n', { mode: 0o600 });
  let initial, currentTime = now ?? Math.floor(Date.now() / 1000), active, closed = false, port = 0, nextId = 0;
  async function stopChild() {
    const previous = active;
    if (previous === undefined) return;
    active = undefined;
    previous.child.stdin.end('stop\n');
    const term = setTimeout(() => previous.child.kill('SIGTERM'), 1500);
    const kill = setTimeout(() => previous.child.kill('SIGKILL'), 3000);
    try {
      const result = await previous.exited;
      if (result.code !== 0) throw new Error('HTTP fixture shutdown failed');
    } finally { clearTimeout(term); clearTimeout(kill); previous.lines.close(); }
  }
  async function startChild() {
    const child = spawn(executable, ['--ignored', '--exact', 'permission_controller_fixture', '--nocapture'], {
      cwd: workspace, env: { ...process.env, CIEL_PERMISSION_HTTP_FIXTURE: 'synthetic-only',
        CIEL_PERMISSION_HTTP_FIXTURE_OWNER: owner, CIEL_PERMISSION_HTTP_FIXTURE_STATE: directory,
        CIEL_PERMISSION_HTTP_FIXTURE_PORT: String(port),
        CIEL_PERMISSION_HTTP_FIXTURE_NOW: String(currentTime) },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    const lines = createInterface({ input: child.stdout });
    let stderr = '', readyResolve, readyReject, exitResolve;
    const controls = new Map();
    const ready = new Promise((resolve, reject) => { readyResolve = resolve; readyReject = reject; });
    const exited = new Promise(resolve => { exitResolve = resolve; });
    active = { child, lines, exited, controls };
    child.stdin.on('error', error => { readyReject(error); for (const pending of controls.values()) pending.reject(error); });
    child.stderr.on('data', value => { stderr = (stderr + value.toString()).slice(-2048); });
    child.on('error', error => { readyReject(error); exitResolve({ error }); });
    child.on('exit', code => {
      const error = new Error(`HTTP fixture exited ${code}: ${stderr}`);
      readyReject(error);
      for (const pending of controls.values()) pending.reject(error);
      controls.clear();
      exitResolve({ code });
    });
    lines.on('line', line => {
      try {
        const controlPrefix = 'CIEL_PERMISSION_HTTP_FIXTURE_CONTROL ';
        const controlOffset = line.indexOf(controlPrefix);
        if (controlOffset >= 0) {
          const value = JSON.parse(line.slice(controlOffset + controlPrefix.length));
          const pending = controls.get(value.id);
          if (pending !== undefined) { controls.delete(value.id); pending.resolve(value); }
          return;
        }
        const prefix = 'CIEL_PERMISSION_HTTP_FIXTURE ';
        const offset = line.indexOf(prefix);
        if (offset >= 0) readyResolve(JSON.parse(line.slice(offset + prefix.length)));
      } catch (error) { readyReject(error); }
    });
    const timer = setTimeout(() => { readyReject(new Error('HTTP fixture startup deadline')); child.kill(); }, 10000);
    try {
      const next = await ready;
      if (!validTime(next.now)) throw new Error('Missing fixture clock');
      if (initial !== undefined && (next.url !== initial.url || JSON.stringify(next.binding) !== JSON.stringify(initial.binding)
          || JSON.stringify(next.resource) !== JSON.stringify(initial.resource))) throw new Error('Restart changed fixture identity');
      initial = next;
      currentTime = next.now;
      port = Number(new URL(next.url).port);
    } catch (error) { try { await stopChild(); } catch {} throw error; }
    finally { clearTimeout(timer); }
  }
  try { await startChild(); }
  catch (error) { await rm(directory, { recursive: true, force: true }); throw error; }
  const calls = [];
  const key = '1'.repeat(64);
  const mac = (...parts) => { const context = createHmac('sha256', key); for (const part of parts) context.update(part); return context.digest('hex'); };
  async function request(command, signal) {
    calls.push(command);
    signal = signal === undefined ? AbortSignal.timeout(5000) : AbortSignal.any([signal, AbortSignal.timeout(5000)]);
    const hello = await (await fetch(`${initial.url}/v1/permissions/native/challenge`, { signal })).json();
    const nonce = randomUUID();
    const body = JSON.stringify({ generation: hello.generation, nonce, binding: initial.binding, command });
    const response = await fetch(`${initial.url}/v1/permissions/native`, { method: 'POST', signal, headers: { 'content-type': 'application/json', 'x-ciel-permission-proof': mac('ciel.permission.request.v1\0native\0', body) }, body });
    const bytes = Buffer.from(await response.arrayBuffer());
    if (response.headers.get('x-ciel-permission-proof') !== mac('ciel.permission.response.v1\0native\0', hello.generation, '\0', nonce, '\0', String(response.status), '\0', bytes)) throw new Error('Fixture response authentication failed');
    const result = JSON.parse(bytes.toString('utf8'));
    if (!response.ok || result.ok !== true) throw new Error(result.error?.code ?? 'Fixture request failed');
    return result.data;
  }
  return {
    ...initial, calls, transport: { coreUrl: initial.url, key },
    controller: {
      inspect: (id, signal) => request({ action: 'inspect', resource_id: id }, signal),
      inspectProposal: (id, signal) => request({ action: 'inspect_proposal', proposal_id: id }, signal),
      propose: (input, signal) => request({ ...input, action: 'propose' }, signal),
      prepareDelivery: (id, signal) => request({ action: 'prepare_delivery', proposal_id: id }, signal),
      recordDelivery: (input, signal) => request({ ...input, action: 'delivery' }, signal),
    },
    async setTime(value) {
      if (!validTime(value) || value < currentTime || active === undefined || closed) throw new Error('Invalid fixture clock control');
      if (active.controls.size !== 0) throw new Error('Fixture control already pending');
      const selected = active;
      const id = ++nextId;
      let timer;
      const ack = new Promise((resolve, reject) => {
        selected.controls.set(id, { resolve, reject });
        timer = setTimeout(() => reject(new Error('Fixture clock control deadline')), 3000);
      });
      try {
        selected.child.stdin.write(JSON.stringify({ id, set_time: value }) + '\n');
        const result = await ack;
        if (result.now !== value) throw new Error('Fixture clock acknowledgement mismatch');
        currentTime = value;
      } catch (error) { try { await stopChild(); } catch {} throw error; }
      finally { clearTimeout(timer); selected.controls.delete(id); }
    },
    async restart() {
      if (closed) throw new Error('Fixture closed');
      await stopChild();
      await startChild();
    },
    async close() {
      if (closed) return;
      closed = true;
      try { await stopChild(); }
      finally { await rm(directory, { recursive: true, force: true }); }
    },
  };
}
