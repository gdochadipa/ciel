import { spawn, spawnSync } from 'node:child_process';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { PermissionControllerError } from '../../dist/index.js';

const workspace = fileURLToPath(new URL('../../../../', import.meta.url));
let executable;
function fixtureExecutable() {
  if (executable !== undefined) return executable;
  const build = spawnSync('cargo', ['test', '--offline', '--locked', '-p', 'secretary-core', '--test', 'permission_conversation_fixture', '--no-run', '--message-format=json'], {
    cwd: workspace, encoding: 'utf8', timeout: 120000, maxBuffer: 4 * 1024 * 1024,
  });
  if (build.status !== 0) throw new Error(`Synthetic permission fixture build failed: ${build.stderr.slice(-4096)}`);
  const artifacts = build.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line)).filter(event => event.reason === 'compiler-artifact' && event.target?.name === 'permission_conversation_fixture' && typeof event.executable === 'string');
  if (artifacts.length !== 1) throw new Error('Expected exactly one permission fixture executable');
  executable = artifacts[0].executable;
  return executable;
}
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

export async function permissionCoreFixture() {
  const child = spawn(fixtureExecutable(), ['--ignored', '--exact', 'permission_conversation_fixture', '--nocapture'], {
    cwd: workspace, env: { ...process.env, CIEL_PERMISSION_CONVERSATION_FIXTURE: 'synthetic-only' }, stdio: ['pipe', 'pipe', 'pipe'],
  });
  const ready = deferred(), exited = deferred(), pending = [], calls = [];
  let stderr = '', closed = false;
  child.stderr.on('data', bytes => { stderr = (stderr + bytes.toString()).slice(-4096); });
  const lines = createInterface({ input: child.stdout });
  lines.on('line', line => {
    const prefix = 'CIEL_PERMISSION_FIXTURE ', offset = line.indexOf(prefix);
    if (offset < 0) return;
    const message = JSON.parse(line.slice(offset + prefix.length));
    if (message.kind === 'ready') { ready.resolve(message); return; }
    const entry = pending.shift();
    if (entry === undefined) throw new Error('Unexpected permission fixture frame');
    entry.signal?.removeEventListener('abort', entry.abort);
    if (entry.aborted) return;
    if (message.ok === true) entry.resolve(message.data);
    else if (typeof message.error?.code === 'string') entry.reject(new PermissionControllerError(message.error.code));
    else entry.reject(new Error('Malformed permission fixture response'));
  });
  child.on('error', error => { ready.reject(error); exited.reject(error); });
  child.on('exit', (code, signal) => {
    const error = new Error(`Synthetic permission fixture exited ${code ?? signal}: ${stderr}`);
    ready.reject(error);
    for (const entry of pending.splice(0)) {
      entry.signal?.removeEventListener('abort', entry.abort);
      entry.reject(error);
    }
    if (code === 0) exited.resolve(); else exited.reject(error);
  });
  let timer = setTimeout(() => { ready.reject(new Error('Permission fixture startup deadline')); child.kill(); }, 10000);
  let initial;
  try { initial = await ready.promise; }
  finally { clearTimeout(timer); }

  function request(frame, signal) {
    if (closed || pending.length >= 32) return Promise.reject(new Error('Permission fixture unavailable'));
    if (signal?.aborted === true) return Promise.reject(signal.reason);
    const entry = deferred();
    entry.signal = signal;
    entry.aborted = false;
    entry.abort = () => { entry.aborted = true; entry.reject(signal.reason); };
    signal?.addEventListener('abort', entry.abort, { once: true });
    pending.push(entry);
    child.stdin.write(`${JSON.stringify(frame)}\n`);
    return entry.promise;
  }
  function command(value, signal) { calls.push(value); return request({ kind: 'command', command: value }, signal); }
  const controller = {
    propose: (input, signal) => command({ action: 'propose', ...input }, signal),
    inspectProposal: (id, signal) => command({ action: 'inspect_proposal', proposal_id: id }, signal),
    prepareDelivery: (id, signal) => command({ action: 'prepare_delivery', proposal_id: id }, signal),
    recordDelivery: (input, signal) => command({ action: 'delivery', ...input }, signal),
    decide: (input, signal) => command({ action: 'decide', ...input }, signal),
    inspect: (id, signal) => command({ action: 'inspect', resource_id: id }, signal),
  };
  return {
    ...initial, controller, command, calls,
    restart: () => request({ kind: 'restart' }),
    async close() {
      if (closed) return;
      closed = true;
      child.stdin.end(`${JSON.stringify({ kind: 'quit' })}\n`);
      timer = setTimeout(() => child.kill(), 5000);
      try { await exited.promise; }
      finally { clearTimeout(timer); lines.close(); }
    },
  };
}
