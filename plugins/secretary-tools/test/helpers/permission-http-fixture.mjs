import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { createHmac, randomUUID } from 'node:crypto';
const workspace = fileURLToPath(new URL('../../../../', import.meta.url));
let executable;
export async function permissionHttpFixture({ owner = 'owner' } = {}) {
  if (executable === undefined) {
    const build = spawnSync('cargo', ['test', '--offline', '--locked', '-p', 'secretary-core', '--test', 'permission_controller_fixture', '--no-run', '--message-format=json'], { cwd: workspace, encoding: 'utf8', timeout: 120000, maxBuffer: 4 * 1024 * 1024 });
    if (build.status !== 0) throw new Error(build.stderr.slice(-2048));
    const artifacts = build.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line)).filter(event => event.reason === 'compiler-artifact' && event.target?.name === 'permission_controller_fixture' && typeof event.executable === 'string');
    if (artifacts.length !== 1) throw new Error('Expected one permission HTTP fixture');
    executable = artifacts[0].executable;
  }
  const child = spawn(executable, ['--ignored', '--exact', 'permission_controller_fixture', '--nocapture'], { cwd: workspace, env: { ...process.env, CIEL_PERMISSION_HTTP_FIXTURE: 'synthetic-only', CIEL_PERMISSION_HTTP_FIXTURE_OWNER: owner }, stdio: ['pipe', 'pipe', 'pipe'] });
  const lines = createInterface({ input: child.stdout });
  let stderr = '', readyResolve, readyReject, exitResolve;
  const ready = new Promise((resolve, reject) => { readyResolve = resolve; readyReject = reject; });
  const exited = new Promise(resolve => { exitResolve = resolve; });
  child.stderr.on('data', value => { stderr = (stderr + value.toString()).slice(-2048); });
  child.on('error', error => { readyReject(error); exitResolve({ error }); });
  child.on('exit', code => { readyReject(new Error(`HTTP fixture exited ${code}: ${stderr}`)); exitResolve({ code }); });
  lines.on('line', line => { const prefix = 'CIEL_PERMISSION_HTTP_FIXTURE '; const offset = line.indexOf(prefix); if (offset >= 0) readyResolve(JSON.parse(line.slice(offset + prefix.length))); });
  const timer = setTimeout(() => { readyReject(new Error('HTTP fixture startup deadline')); child.kill(); }, 10000);
  let initial;
  try { initial = await ready; } finally { clearTimeout(timer); }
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
    async close() {
      child.stdin.end('stop\n');
      const timer = setTimeout(() => child.kill(), 5000);
      try { const result = await exited; if (result.code !== 0) throw new Error('HTTP fixture shutdown failed'); }
      finally { clearTimeout(timer); lines.close(); }
    },
  };
}
