// Actual locked SDK claiming hooks + real Rust bus/SQLite; host authority/delivery are synthetic.
import { test, after } from 'node:test';
import { createHmac } from 'node:crypto';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { permissionHttpFixture } from './helpers/permission-http-fixture.mjs';
import { permissionCoreFixture } from './helpers/permission-core-fixture.mjs';
import { PermissionControllerError, NativePermissionConversation, registerNativePermissionConversation } from '../dist/index.js';

const state = await mkdtemp(join(tmpdir(), 'ciel-permission-sdk-'));
const saved = new Map(['OPENCLAW_STATE_DIR', 'OPENCLAW_CONFIG_PATH'].map(key => [key, process.env[key]]));
process.env.OPENCLAW_STATE_DIR = state;
process.env.OPENCLAW_CONFIG_PATH = join(state, 'config.json');
await writeFile(process.env.OPENCLAW_CONFIG_PATH, JSON.stringify({ plugins: { enabled: false }, logging: { level: 'silent' } }));
after(async () => {
  for (const [key, value] of saved) { if (value === undefined) delete process.env[key]; else process.env[key] = value; }
  await rm(state, { recursive: true, force: true });
});
async function sdkRoot() {
  let path = dirname(fileURLToPath(import.meta.resolve('openclaw/plugin-sdk/plugin-entry')));
  for (let depth = 0; depth < 5; depth++, path = dirname(path)) {
    try {
      const pkg = JSON.parse(await readFile(join(path, 'package.json'), 'utf8'));
      if (pkg.name === 'openclaw') { assert.equal(pkg.version, '2026.10.7'); return path; }
    } catch (error) { if (error?.code !== 'ENOENT') throw error; }
  }
  throw new Error('Pinned SDK root missing');
}
const root = await sdkRoot(), load = name => import(pathToFileURL(join(root, 'dist', name)).href);
const registrySdk = await load('registry-BwDJiK-z.mjs');
const hookSdk = await load('hooks-DJ64650m.mjs');
const lifecycle = await load('registry-lifecycle-C978THT2.mjs');
const manifest = JSON.parse(await readFile(new URL('../openclaw.plugin.json', import.meta.url), 'utf8'));
const logger = { info() {}, warn() {}, debug() {}, error(message) { throw new Error(message); } };
function deferred() { let resolve; const promise = new Promise(done => { resolve = done; }); return { promise, resolve }; }
function route() { return { host: 'fixture-host', channel: 'test', account: 'account', conversation: 'private', private: true }; }
function nativeContext(core, message = { id: 'objective', sender: 'owner', text: 'Manage my spreadsheet', replyTo: null }, language = 'en') {
  const authority = { current: true, owner: true }, abort = new AbortController();
  const context = {
    invocation: {
      agentId: 'agent', sessionKey: 'agent:owner', sessionId: 'incarnation', requesterSenderId: 'owner',
      get senderIsOwner() { return authority.owner; },
      assertInvocationCurrent() { if (!authority.current) throw new Error('SYNTHETIC_RETIRED'); },
    },
    binding: core.binding, route: route(), message, language, signal: abort.signal,
  };
  return { context, authority, abort };
}
function fixture(core, controller = core.controller, transport) {
  const config = { plugins: { enabled: true, allow: ['secretary-tools'], entries: { 'secretary-tools': { enabled: true } } } };
  const builder = registrySdk.t({ logger, runtime: { config: { current: () => config }, gateway: { isAvailable: () => false } }, coreGatewayMethodNames: [], activateGlobalSideEffects: false });
  const source = fileURLToPath(new URL('../dist/index.js', import.meta.url));
  const record = { ...manifest, source, rootDir: dirname(dirname(source)), origin: 'workspace', format: 'bundle', enabled: true, status: 'loaded', toolNames: [], hookNames: [], commandNames: [], gatewayMethods: [], cliRegistrars: [], serviceIds: [] };
  builder.registry.plugins.push(record);
  const api = builder.createApi(record, { config, pluginConfig: { owner: 'owner' }, registrationMode: 'full' });
  const contexts = new Map(), sent = [];
  const host = {
    async capture(event) { return contexts.get(event.messageId); },
    async sendSummary(context, text, signal) {
      signal.throwIfAborted();
      const messageId = `summary-${sent.length + 1}`;
      sent.push({ messageId, text, route: context.route });
      return { state: 'sent', messageId };
    },
  };
  const dependency = transport === undefined ? { controller } : { transport };
  const flow = registerNativePermissionConversation(api, { binding: core.binding, hostId: 'fixture-host', ...dependency, host });
  let downstream = 0;
  api.on('before_dispatch', () => { downstream++; }, { priority: -1000 });
  const runner = hookSdk.t(builder.registry, { logger });
  assert.equal(builder.registry.diagnostics.length, 0, JSON.stringify(builder.registry.diagnostics));
  function run(native) {
    contexts.set(native.context.message.id, native.context);
    return runner.runBeforeDispatch({ content: native.context.message.text, messageId: native.context.message.id, senderId: native.context.message.sender, isGroup: false, channel: 'test' }, { channelId: 'test', accountId: 'account', conversationId: 'private', sessionKey: 'agent:owner', messageId: native.context.message.id, senderId: native.context.message.sender });
  }
  return { api, flow, host, runner, sent, contexts, run, downstream: () => downstream, close() { lifecycle.T(builder.registry); } };
}
function intent(core, requestId = 'native-proposal', options = {}) { return { requestId, resourceId: core.resource.resource_id, scope: { tabs: { kind: 'all' }, actions: ['read', 'literal_write', 'formula_write'] }, ...options }; }
function reply(core, id, text, replyTo = 'summary-1', language = 'en') { return nativeContext(core, { id, sender: 'owner', text, replyTo }, language); }
async function using(run) {
  const core = await permissionCoreFixture();
  try { await run(core); } finally { await core.close(); }
}

test('native proposal completes without owner wait, then actual SDK consumes English approval and shows exact expiry', { timeout: 30000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const proposal = await f.flow.propose(nativeContext(core).context, intent(core));
    assert.equal(proposal.status, 'sent');
    assert.equal(f.sent.length, 1);
    assert.match(f.sent[0].text, /All current and future tabs/);
    assert.match(f.sent[0].text, /Reply directly to this message with approve or deny\./);
    assert.doesNotMatch(f.sent[0].text, new RegExp(proposal.proposalId));
    assert.equal(core.calls.filter(call => call.action === 'decide').length, 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    const result = await f.run(reply(core, 'decision', 'approve'));
    assert.equal(result.handled, true);
    assert.match(result.text, /Permission active/);
    assert.match(result.text, /Runtime: not ready/);
    const status = await core.controller.inspect(core.resource.resource_id);
    assert.match(result.text, new RegExp(new Date(status.grant.expires_at * 1000).toISOString().slice(0, 19)));
    assert.equal(f.downstream(), 0);
    assert.equal(f.sent.length, 1);
  } finally { f.close(); }
}));

test('Indonesian prompts/menu reuse current permission without UUID instructions or another approval', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const native = nativeContext(core, undefined, 'id');
    assert.equal((await f.flow.propose(native.context, intent(core))).status, 'sent');
    assert.match(f.sent[0].text, /Balas langsung pesan ini dengan setuju atau tidak\. Bisa juga approve atau deny\./);
    const result = await f.run(reply(core, 'decision', 'setuju', 'summary-1', 'id'));
    assert.match(result.text, /Izin aktif/);
    const decisions = core.calls.filter(call => call.action === 'decide').length;
    const menu = await f.flow.menu(native.context, [core.resource.resource_id]);
    assert.match(menu, /Resource & izin/);
    assert.match(menu, /Berlaku sampai/);
    assert.match(menu, /izin tersimpan/i);
    assert.doesNotMatch(menu, new RegExp(core.resource.resource_id));
    assert.equal(core.calls.filter(call => call.action === 'decide').length, decisions);
  } finally { f.close(); }
}));

test('unrelated text, negation, quoted words and another sender retain normal SDK fallthrough', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    for (const content of ['hello', 'do not allow', '> setuju', 'yes, but', 'allow\u200b']) {
      assert.equal(await f.runner.runBeforeDispatch({ content }, {}), undefined);
    }
    assert.equal(await f.runner.runBeforeDispatch({ content: 'yes', messageId: 'foreign' }, {}), undefined);
    assert.equal(core.calls.length, 0);
    assert.equal(f.downstream(), 6);
    const ordinary = await f.run(reply(core, 'ordinary', 'yes', null));
    assert.equal(ordinary, undefined);
    assert.equal(f.downstream(), 7);
  } finally { f.close(); }
}));

test('missing current/private/owner/deployment proof is consumed without any Core IO', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const mutations = [
      native => { native.authority.owner = undefined; },
      native => { native.authority.current = false; },
      native => { native.context.route.private = false; },
      native => { native.context.binding = { ...core.binding, deployment: 'foreign' }; },
      native => { native.abort.abort(); },
      native => { native.context.invocation.agentId = 'other-agent'; },
    ];
    for (const [index, mutate] of mutations.entries()) {
      const native = reply(core, `bad-${index}`, 'allow');
      mutate(native);
      assert.equal((await f.run(native)).handled, true);
    }
    assert.equal(core.calls.length, 0);
    assert.equal(f.downstream(), 0);
  } finally { f.close(); }
}));

test('unknown or failed host delivery cannot turn a later yes into permission', { timeout: 20000 }, async () => using(async core => {
  for (const state of ['unknown', 'failed']) {
    const f = fixture(core);
    try {
      f.host.sendSummary = async () => ({ state });
      assert.equal((await f.flow.propose(nativeContext(core).context, intent(core, state, { replacePending: true }))).status, 'unconfirmed');
      const result = await f.run(reply(core, `decision-${state}`, 'yes', null));
      assert.equal(result.handled, true);
      assert.match(result.text, /cannot be correlated/);
      assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    } finally { f.close(); }
  }
}));

test('a lost committed decision ACK is consumed; restart replay keeps the exact original grant', { timeout: 20000 }, async () => using(async core => {
  let dropAck = true;
  const controller = { ...core.controller, async decide(...args) { const value = await core.controller.decide(...args); if (dropAck) { dropAck = false; throw new Error('synthetic lost ACK'); } return value; } };
  const f = fixture(core, controller);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    const first = await f.run(reply(core, 'same-inbound', 'allow'));
    assert.equal(first.handled, true);
    assert.match(first.text, /cannot yet confirm/);
    const committed = await core.controller.inspect(core.resource.resource_id);
    assert.equal(committed.status, 'active');
    await core.restart();
    const replay = await f.run(reply(core, 'same-inbound', 'allow'));
    assert.match(replay.text, /Permission active/);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, committed.grant);
    assert.equal(f.downstream(), 0);
  } finally { f.close(); }
}));

test('durable send claim permits one summary across concurrent adapters and prevents resend after restart', { timeout: 20000 }, async () => using(async core => {
  const first = fixture(core), second = fixture(core);
  try {
    const proposed = await Promise.all([first.flow.propose(nativeContext(core).context, intent(core)), second.flow.propose(nativeContext(core).context, intent(core))]);
    assert.deepEqual(proposed.map(value => value.status).sort(), ['retained', 'sent']);
    assert.equal(first.sent.length + second.sent.length, 1);
    await core.restart();
    assert.equal((await second.flow.propose(nativeContext(core).context, intent(core))).status, 'retained');
    assert.equal(first.sent.length + second.sent.length, 1);
  } finally { first.close(); second.close(); }
}));

test('a lost preparation ACK never sends and never retries a possibly claimed summary', { timeout: 20000 }, async () => using(async core => {
  let lost = true;
  const controller = { ...core.controller, async prepareDelivery(...args) { const value = await core.controller.prepareDelivery(...args); if (lost) { lost = false; throw new Error('synthetic preparation ACK lost'); } return value; } };
  const f = fixture(core, controller);
  try {
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'unconfirmed');
    assert.equal(f.sent.length, 0);
    await core.restart();
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'retained');
    assert.equal(f.sent.length, 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('a lost delivery ACK does not resend; Core can still correlate its observed sent receipt', { timeout: 20000 }, async () => using(async core => {
  const controller = { ...core.controller, async recordDelivery(...args) { await core.controller.recordDelivery(...args); throw new Error('synthetic delivery ACK lost'); } };
  const f = fixture(core, controller);
  try {
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'unconfirmed');
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'retained');
    assert.equal(f.sent.length, 1);
    assert.match((await f.run(reply(core, 'decision', 'allow'))).text, /Permission active/);
  } finally { f.close(); }
}));

test('old cards and an unquoted reply cannot approve a replacement; denial resolves only its current summary', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core, 'old'));
    await f.flow.propose(nativeContext(core).context, intent(core, 'new', { replacePending: true }));
    assert.match((await f.run(reply(core, 'old-reply', 'allow', 'summary-1'))).text, /old proposal/);
    assert.match((await f.run(reply(core, 'unquoted', 'allow', null))).text, /cannot be correlated/);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    assert.match((await f.run(reply(core, 'current-denial', 'deny', 'summary-2'))).text, /Permission request denied/);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('concurrent duplicate messages share one controller decision; changed same-ID text cannot borrow it', { timeout: 20000 }, async () => using(async core => {
  const gate = deferred(), entered = deferred();
  let decisions = 0;
  const controller = { ...core.controller, async decide(...args) { decisions++; entered.resolve(); await gate.promise; return core.controller.decide(...args); } };
  const f = fixture(core, controller);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    const one = f.run(reply(core, 'same', 'allow'));
    await entered.promise;
    const two = f.run(reply(core, 'same', 'allow'));
    const changed = await f.run(reply(core, 'same', 'deny'));
    assert.equal(changed.handled, true);
    assert.match(changed.text, /cannot verify/);
    gate.resolve();
    const results = await Promise.all([one, two]);
    assert.deepEqual(results[0], results[1]);
    assert.match(results[0].text, /Permission active/);
    assert.equal(decisions, 1);
  } finally { gate.resolve(); f.close(); }
}));

test('a replayed accepted receipt after revocation reports current revoked consent', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    await f.run(reply(core, 'decision', 'allow'));
    await core.command({ action: 'revoke', resource_id: core.resource.resource_id });
    const replay = await f.run(reply(core, 'decision', 'allow'));
    assert.match(replay.text, /Permission revoked/);
    assert.doesNotMatch(replay.text, /Permission active/);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'revoked');
  } finally { f.close(); }
}));

test('revocation after a delayed decision ACK prevents success disclosure, with the Core outcome retained', { timeout: 20000 }, async () => using(async core => {
  const native = reply(core, 'decision', 'allow');
  const controller = { ...core.controller, async decide(...args) { const value = await core.controller.decide(...args); native.authority.current = false; return value; } };
  const f = fixture(core, controller);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    const result = await f.run(native);
    assert.equal(result.handled, true);
    assert.match(result.text, /cannot yet confirm/);
    assert.doesNotMatch(result.text, /Permission active/);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
  } finally { f.close(); }
}));

test('late host admission after adapter deadline cannot submit a decision or fall through to the model', { timeout: 12000 }, async () => using(async core => {
  const f = fixture(core), gate = deferred();
  try {
    f.host.capture = () => gate.promise;
    const result = await f.runner.runBeforeDispatch({ content: 'allow', messageId: 'late' }, {});
    assert.equal(result.handled, true);
    assert.match(result.text, /cannot verify/);
    gate.resolve(reply(core, 'late', 'allow').context);
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(core.calls.length, 0);
    assert.equal(f.downstream(), 0);
  } finally { gate.resolve(undefined); f.close(); }
}));

test('malformed or retargeted Core proposal cannot reach native delivery', { timeout: 20000 }, async () => using(async core => {
  const controller = { ...core.controller, async propose(...args) { const value = await core.controller.propose(...args); value.resource.definition.display_name = 'Changed after sealing'; return value; } };
  const f = fixture(core, controller);
  try {
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'unconfirmed');
    assert.equal(f.sent.length, 0);
    assert.equal(core.calls.filter(call => call.action === 'prepare_delivery').length, 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('SDK-only before_dispatch metadata is declined rather than manufactured into owner authority', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const event = { content: 'allow', senderId: 'owner', messageId: 'plain', isGroup: false, channel: 'test' };
    const context = { senderId: 'owner', messageId: 'plain', channelId: 'test', accountId: 'account', conversationId: 'private', sessionKey: 'agent:owner' };
    assert.equal(await f.runner.runBeforeDispatch(event, context), undefined);
    assert.equal(core.calls.length, 0);
    assert.equal(f.downstream(), 1);
    assert.throws(() => registerNativePermissionConversation(f.api, { binding: core.binding, hostId: 'fixture-host', controller: core.controller, host: f.host }), /PERMISSION_ALREADY_REGISTERED/);
  } finally { f.close(); }
}));

test('an identical active scope is reused without another proposal, prompt or expiry reset', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    await f.run(reply(core, 'first-decision', 'allow'));
    const first = await core.controller.inspect(core.resource.resource_id);
    const proposals = core.calls.filter(call => call.action === 'propose').length;
    const reused = await f.flow.propose(nativeContext(core).context, intent(core, 'new-objective'));
    assert.equal(reused.status, 'reused');
    assert.match(reused.text, /Permission active/);
    assert.equal(core.calls.filter(call => call.action === 'propose').length, proposals);
    assert.equal(f.sent.length, 1);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, first.grant);
    const renewal = await f.flow.propose(nativeContext(core).context, intent(core, 'explicit-renewal', { renew: true }));
    assert.equal(renewal.status, 'sent');
    assert.match(f.sent[1].text, /permission renewal/);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, first.grant);
    assert.match((await f.run(reply(core, 'renewed-decision', 'allow', 'summary-2'))).text, /Permission active/);
    const renewed = await core.controller.inspect(core.resource.resource_id);
    assert.notEqual(renewed.grant.grant_id, first.grant.grant_id);
    assert.equal(renewed.grant.renewed_from, first.grant.grant_id);
  } finally { f.close(); }
}));

test('owner fields cannot be injected through intent and a mutable caller scope cannot retarget the snapshot', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const native = nativeContext(core).context;
    for (const extra of [{ owner: 'someone-else' }, { decision: 'allow' }, { role: 'operator' }]) {
      await assert.rejects(f.flow.propose(native, { ...intent(core), ...extra }), /PERMISSION_INVALID_RESPONSE/);
    }
    assert.equal(core.calls.length, 0);
    const input = intent(core, 'snapshotted', { scope: { tabs: { kind: 'selected', tabs: [{ sheet_id: 0, range: 'A1:G1100' }] }, actions: ['read', 'literal_write'] } });
    const entered = deferred(), gate = deferred();
    const original = core.controller.inspect;
    core.controller.inspect = async (...args) => { entered.resolve(); await gate.promise; return original(...args); };
    const pending = f.flow.propose(native, input);
    await entered.promise;
    input.scope.tabs.tabs[0].range = 'Z1:Z2';
    input.scope.actions.push('clear');
    gate.resolve();
    const result = await pending;
    assert.equal(result.status, 'sent');
    assert.match(f.sent[0].text, /Tab 0: A1:G1100/);
    assert.doesNotMatch(f.sent[0].text, /Z1:Z2|Clear cells/);
  } finally { f.close(); }
}));

test('invalid send identity, wrong preparation binding and malformed consent never manufacture success', { timeout: 20000 }, async () => using(async core => {
  let mode = 'bad-send';
  const controller = {
    ...core.controller,
    async prepareDelivery(...args) {
      const value = await core.controller.prepareDelivery(...args);
      if (mode === 'bad-claim' && value.claimed === true) value.delivery.proposal_digest = '0'.repeat(64);
      return value;
    },
    async inspect(...args) {
      const value = await core.controller.inspect(...args);
      if (mode === 'bad-consent' && value.status === 'active') value.grant = null;
      return value;
    },
  };
  const f = fixture(core, controller);
  try {
    f.host.sendSummary = async () => ({ state: 'sent', messageId: '' });
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core, 'bad-send'))).status, 'unconfirmed');
    let status = await core.controller.inspectProposal('bad-send');
    assert.deepEqual(status.deliveries.map(value => value.state), ['unknown']);
    mode = 'bad-claim';
    let badClaimSends = 0;
    f.host.sendSummary = async () => { badClaimSends++; return { state: 'sent', messageId: 'should-not-send' }; };
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core, 'bad-claim', { replacePending: true }))).status, 'unconfirmed');
    assert.equal(badClaimSends, 0);
    assert.equal(f.sent.length, 0);
    mode = 'valid';
    f.host.sendSummary = async (_context, text) => { f.sent.push({ text }); return { state: 'sent', messageId: 'valid-summary' }; };
    await f.flow.propose(nativeContext(core).context, intent(core, 'valid', { replacePending: true }));
    mode = 'bad-consent';
    const result = await f.run(reply(core, 'decision', 'allow', 'valid-summary'));
    assert.equal(result.handled, true);
    assert.match(result.text, /cannot yet confirm/);
    assert.doesNotMatch(result.text, /Permission active/);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
    assert.equal(f.downstream(), 0);
  } finally { f.close(); }
}));


test('the decision barrier bounds concurrent work and releases entries after unknown outcomes', { timeout: 20000 }, async () => using(async core => {
  const gate = deferred(), entered = deferred();
  let held = true, decisions = 0;
  const controller = {
    ...core.controller,
    async decide(...args) {
      decisions++;
      if (held) {
        if (decisions === 64) entered.resolve();
        await gate.promise;
        throw new Error('Synthetic transport outcome unknown');
      }
      return core.controller.decide(...args);
    },
  };
  const f = fixture(core, controller);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    const pending = Array.from({ length: 64 }, (_, index) => f.run(reply(core, `held-${index}`, 'allow')));
    await entered.promise;
    const overflow = await f.run(reply(core, 'overflow', 'allow'));
    assert.equal(overflow.handled, true);
    assert.match(overflow.text, /processing permission replies/);
    assert.equal(decisions, 64);
    gate.resolve();
    for (const result of await Promise.all(pending)) {
      assert.equal(result.handled, true);
      assert.match(result.text, /cannot yet confirm/);
    }
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    held = false;
    assert.match((await f.run(reply(core, 'after-drain', 'allow'))).text, /Permission active/);
    assert.equal(decisions, 65);
    assert.equal(f.downstream(), 0);
  } finally { gate.resolve(); f.close(); }
}));

test('menu selections are bounded, unique and read-only, including an empty selection', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const native = nativeContext(core).context;
    assert.match(await f.flow.menu(native, []), /No resources in this selection/);
    for (const selection of [null, [core.resource.resource_id, core.resource.resource_id], Array.from({ length: 9 }, (_, index) => `resource-${index}`)]) {
      await assert.rejects(f.flow.menu(native, selection), /PERMISSION_INVALID_RESPONSE/);
    }
    assert.equal(core.calls.length, 0);
    assert.equal(f.sent.length, 0);
    const menu = await f.flow.menu(native, [core.resource.resource_id]);
    assert.match(menu, /Permission not granted/);
    assert.deepEqual(core.calls.map(value => value.action), ['inspect']);
  } finally { f.close(); }
}));

test('a valid Core proposal exceeding the channel summary limit is retained without truncated delivery', { timeout: 20000 }, async () => using(async core => {
  const resource = await core.command({ action: 'register', resource: {
    physical_id: 's'.repeat(256), principal: '\u200b'.repeat(85), alias: 'a'.repeat(100), display_name: '\u200b'.repeat(53),
  } });
  const f = fixture(core);
  try {
    const input = intent(core, 'large-summary', {
      resourceId: resource.resource_id,
      scope: {
        tabs: { kind: 'selected', tabs: Array.from({ length: 64 }, (_, index) => ({ sheet_id: 2147483647 - index, range: 'CV10000:CV10000' })) },
        actions: ['read', 'literal_write', 'formula_write', 'append', 'format', 'rename_tab', 'clear', 'delete_rows', 'delete_columns', 'delete_tab'],
      },
    });
    const result = await f.flow.propose(nativeContext(core, undefined, 'id').context, input);
    assert.equal(result.status, 'unconfirmed');
    assert.match(result.text, /terlalu panjang/);
    assert.equal(f.sent.length, 0);
    assert.equal(core.calls.filter(value => value.action === 'prepare_delivery').length, 0);
    const snapshot = await core.controller.inspectProposal('large-summary');
    assert.equal(snapshot.state, 'pending');
    assert.equal(snapshot.proposal.request.scope.tabs.tabs.length, 64);
    assert.deepEqual(snapshot.deliveries, []);
    assert.equal((await core.controller.inspect(resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('Core-approved ranges beyond 64 bytes remain inspectable and reusable without changing stored consent', { timeout: 20000 }, async () => using(async core => {
  const scope = { tabs: { kind: 'selected', tabs: [{ sheet_id: 0, range: `A${'0'.repeat(35)}1:G${'0'.repeat(35)}2` }] }, actions: ['read', 'literal_write'] };
  const proposal = await core.controller.propose({ request_id: 'existing-long-range', resource_id: core.resource.resource_id, route: route(), scope, renew: false, replace_pending: false });
  await core.controller.recordDelivery({ delivery_id: 'existing-delivery', proposal_id: proposal.proposal_id, route: route(), scope_digest: proposal.scope_digest, proposal_digest: proposal.proposal_digest, state: 'sent', message_id: 'existing-summary' });
  await core.controller.decide({ route: route(), sender: 'owner', message_id: 'existing-owner-reply', reply_to: 'existing-summary', text: 'allow' });
  const before = await core.controller.inspect(core.resource.resource_id);
  assert.equal(before.status, 'active');
  const f = fixture(core);
  try {
    const menu = await f.flow.menu(nativeContext(core).context, [core.resource.resource_id]);
    assert.ok(menu.includes(scope.tabs.tabs[0].range));
    const reused = await f.flow.propose(nativeContext(core).context, intent(core, 'another-objective', { scope }));
    assert.equal(reused.status, 'reused');
    assert.equal(f.sent.length, 0);
    await core.restart();
    assert.ok((await f.flow.menu(nativeContext(core).context, [core.resource.resource_id])).includes(scope.tabs.tabs[0].range));
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
  } finally { f.close(); }
}));

test('native reply normalization agrees with Core Unicode whitespace and retains original replay bytes', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    const answer = '\u0085ALLOW\u0085';
    const result = await f.run(reply(core, 'unicode-owner-reply', answer));
    assert.equal(result?.handled, true);
    assert.match(result.text, /Permission active/);
    const before = await core.controller.inspect(core.resource.resource_id);
    assert.equal(core.calls.find(value => value.action === 'decide').text, answer);
    await core.restart();
    assert.deepEqual(await f.run(reply(core, 'unicode-owner-reply', answer)), result);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
    const decisions = core.calls.filter(value => value.action === 'decide').length;
    assert.equal(await f.run(reply(core, 'bom', '\uFEFFallow')), undefined);
    assert.equal(core.calls.filter(value => value.action === 'decide').length, decisions);
  } finally { f.close(); }
}));

for (const [field, mutate] of [
  ['request digest', receipt => { receipt.request_digest = '0'.repeat(64); }],
  ['decision', receipt => { receipt.decision = 'deny'; }],
]) {
  test(`a mismatched ${field} cannot be reported as the original owner decision`, { timeout: 20000 }, async () => using(async core => {
    const controller = { ...core.controller, async decide(...args) { const value = await core.controller.decide(...args); mutate(value); return value; } };
    const f = fixture(core, controller);
    try {
      await f.flow.propose(nativeContext(core).context, intent(core));
      const result = await f.run(reply(core, 'owner-decision', 'allow'));
      assert.equal(result.handled, true);
      assert.match(result.text, /cannot yet confirm/);
      assert.doesNotMatch(result.text, /Permission active/);
      assert.equal(core.calls.filter(value => value.action === 'inspect_proposal').length, 0);
      assert.equal(f.downstream(), 0);
      assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
    } finally { f.close(); }
  }));
}

for (const [field, mutate] of [
  ['message identity', value => { value.message_id = 'different-summary'; }],
  ['delivery identity', value => { value.delivery_id = 'different-delivery'; }],
  ['proposal identity', value => { value.proposal_id = 'different-proposal'; }],
  ['scope digest', value => { value.scope_digest = '0'.repeat(64); }],
  ['proposal digest', value => { value.proposal_digest = '0'.repeat(64); }],
  ['route', value => { value.route.conversation = 'different-private-route'; }],
  ['state', value => { value.state = 'unknown'; }],
]) {
  test(`a changed delivery ACK ${field} remains unconfirmed and never resends`, { timeout: 20000 }, async () => using(async core => {
    const controller = { ...core.controller, async recordDelivery(...args) { const value = await core.controller.recordDelivery(...args); mutate(value); return value; } };
    const f = fixture(core, controller);
    try {
      assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'unconfirmed');
      assert.equal(f.sent.length, 1);
      assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'retained');
      assert.equal(f.sent.length, 1);
      const observed = (await core.controller.inspectProposal('native-proposal')).deliveries.filter(value => value.state === 'sent');
      assert.equal(observed.length, 1);
      assert.equal(observed[0].message_id, 'summary-1');
      assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    } finally { f.close(); }
  }));
}

test('invalid numeric tab identities are rejected before any controller IO while zero and the maximum stay valid', { timeout: 20000 }, async () => using(async core => {
  let attemptedIO = 0;
  const controller = {
    ...core.controller,
    async inspect(...args) { attemptedIO++; return core.controller.inspect(...args); },
    async propose(...args) {
      attemptedIO++;
      if (!Number.isInteger(args[0].scope.tabs.tabs[0].sheet_id)) throw new Error('Invalid input reached controller');
      return core.controller.propose(...args);
    },
  };
  const f = fixture(core, controller);
  try {
    for (const sheet_id of [NaN, Infinity, -Infinity, -1, 0.5, 2147483648, undefined, null, '0']) {
      const scope = { tabs: { kind: 'selected', tabs: [{ sheet_id, range: 'A1:B2' }] }, actions: ['read'] };
      await assert.rejects(f.flow.propose(nativeContext(core).context, intent(core, 'invalid-number', { scope })), /PERMISSION_INVALID_RESPONSE/);
      assert.equal(attemptedIO, 0);
      assert.equal(core.calls.length, 0);
      assert.equal(f.sent.length, 0);
    }
    const scope = { tabs: { kind: 'selected', tabs: [{ sheet_id: 2147483647, range: 'A1:B2' }, { sheet_id: 0, range: 'A1:B2' }] }, actions: ['read'] };
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core, 'valid-numbers', { scope }))).status, 'sent');
    const snapshot = await core.controller.inspectProposal('valid-numbers');
    assert.deepEqual(snapshot.proposal.request.scope.tabs.tabs.map(tab => tab.sheet_id), [0, 2147483647]);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('all Core whitespace code points work at reply edges, while embedded and non-whitespace text stays ordinary chat', { timeout: 20000 }, async () => using(async core => {
  const whitespace = ['\t', '\n', '\v', '\f', '\r', ' ', '\u0085', '\u00a0', '\u1680', ...Array.from({ length: 11 }, (_, index) => String.fromCodePoint(0x2000 + index)), '\u2028', '\u2029', '\u202f', '\u205f', '\u3000'];
  const f = fixture(core);
  try {
    for (const [index, edge] of whitespace.entries()) {
      await f.flow.propose(nativeContext(core).context, intent(core, `unicode-${index}`));
      const original = `${edge}DENY${edge}`;
      const result = await f.run(reply(core, `unicode-reply-${index}`, original, `summary-${index + 1}`));
      assert.equal(result.handled, true);
      assert.match(result.text, /Permission request denied/);
      assert.equal(core.calls.filter(value => value.action === 'decide').at(-1).text, original);
    }
    const decisions = core.calls.filter(value => value.action === 'decide').length;
    for (const [index, answer] of ['', '\u0085', '\uFEFFallow', 'allow\uFEFF', '\u200ballow', 'al\u0085low', 'allow please', '> allow'].entries()) {
      assert.equal(await f.run(reply(core, `not-a-decision-${index}`, answer)), undefined);
    }
    assert.equal(core.calls.filter(value => value.action === 'decide').length, decisions);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { f.close(); }
}));

test('Core labels containing BOM remain escaped display data and never change the native owner reply', { timeout: 20000 }, async () => using(async core => {
  await core.command({ action: 'register', resource: { ...core.resource.definition, display_name: '\uFEFFPersonal finance' } });
  const f = fixture(core);
  try {
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'sent');
    assert.doesNotMatch(f.sent[0].text, /\uFEFF/);
    assert.ok(f.sent[0].text.includes('feff'));
    assert.match((await f.run(reply(core, 'literal-allow', 'allow'))).text, /Permission active/);
  } finally { f.close(); }
}));

test('an oversized Core-approved range is a display-limit refusal that preserves the stored grant', { timeout: 20000 }, async () => using(async core => {
  const scope = { tabs: { kind: 'selected', tabs: [{ sheet_id: 0, range: `A${'0'.repeat(2046)}1:G${'0'.repeat(2046)}2` }] }, actions: ['read'] };
  const proposed = await core.controller.propose({ request_id: 'oversized-existing-range', resource_id: core.resource.resource_id, route: route(), scope, renew: false, replace_pending: false });
  await core.controller.recordDelivery({ delivery_id: 'oversized-delivery', proposal_id: proposed.proposal_id, route: route(), scope_digest: proposed.scope_digest, proposal_digest: proposed.proposal_digest, state: 'sent', message_id: 'oversized-summary' });
  await core.controller.decide({ route: route(), sender: 'owner', message_id: 'oversized-owner-reply', reply_to: 'oversized-summary', text: 'allow' });
  const before = await core.controller.inspect(core.resource.resource_id);
  assert.equal(before.status, 'active');
  const f = fixture(core);
  try {
    await assert.rejects(f.flow.menu(nativeContext(core).context, [core.resource.resource_id]), /PERMISSION_SUMMARY_TOO_LARGE/);
    assert.equal(f.sent.length, 0);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
  } finally { f.close(); }
}));

test('decision recognition enforces the exact raw-byte limit and declines missing or non-text content', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    for (const content of [undefined, null, 0, NaN, Infinity, false, {}, []]) {
      assert.equal(await f.runner.runBeforeDispatch({ content }, {}), undefined);
    }
    assert.equal(core.calls.length, 0);
    await f.flow.propose(nativeContext(core).context, intent(core));
    const atLimit = `${'\u0085'.repeat(61)} allow`;
    assert.equal(Buffer.byteLength(atLimit), 128);
    assert.match((await f.run(reply(core, 'at-limit', atLimit))).text, /Permission active/);
    const before = await core.controller.inspect(core.resource.resource_id);
    const decisions = core.calls.filter(value => value.action === 'decide').length;
    for (const [index, aboveLimit] of [`${' '.repeat(124)}allow`, `${'\u0085'.repeat(62)}allow`].entries()) {
      assert.equal(Buffer.byteLength(aboveLimit), 129);
      assert.equal(await f.run(reply(core, `above-limit-${index}`, aboveLimit)), undefined);
    }
    assert.equal(core.calls.filter(value => value.action === 'decide').length, decisions);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
  } finally { f.close(); }
}));

test('range validation distinguishes the exact display boundary from malformed values before controller IO', { timeout: 20000 }, async () => using(async core => {
  const f = fixture(core);
  const scope = range => ({ tabs: { kind: 'selected', tabs: [{ sheet_id: 0, range }] }, actions: ['read'] });
  try {
    for (const range of [undefined, null, '', 0, [], {}]) {
      await assert.rejects(f.flow.propose(nativeContext(core).context, intent(core, 'bad-range', { scope: scope(range) })), /PERMISSION_INVALID_RESPONSE/);
      assert.equal(core.calls.length, 0);
    }
    const atLimit = `A${'0'.repeat(2045)}1:G${'0'.repeat(2046)}2`;
    assert.equal(Buffer.byteLength(atLimit), 4096);
    const result = await f.flow.propose(nativeContext(core).context, intent(core, 'display-boundary', { scope: scope(atLimit) }));
    assert.equal(result.status, 'unconfirmed');
    assert.match(result.text, /exceeds this channel limit/);
    const snapshot = await core.controller.inspectProposal('display-boundary');
    assert.equal(snapshot.proposal.request.scope.tabs.tabs[0].range, atLimit);
    assert.deepEqual(snapshot.deliveries, []);
    const calls = core.calls.length;
    await assert.rejects(f.flow.propose(nativeContext(core).context, intent(core, 'above-display-boundary', { scope: scope(`A0${atLimit.slice(1)}`) })), /PERMISSION_SUMMARY_TOO_LARGE/);
    assert.equal(core.calls.length, calls);
    assert.equal(f.sent.length, 0);
    assert.deepEqual(await core.controller.inspectProposal('display-boundary'), snapshot);
  } finally { f.close(); }
}));

test('each supported decision label reaches the same explicit Core outcome through the native SDK', { timeout: 20000 }, async () => {
  for (const [label, expectedStatus, expectedText] of [
    ['setuju', 'active', /Approval decision recorded/],
    ['allow', 'active', /Approval decision recorded/],
    ['approve', 'active', /Approval decision recorded/],
    ['yes', 'active', /Approval decision recorded/],
    ['tidak', 'not_granted', /Permission request denied/],
    ['deny', 'not_granted', /Permission request denied/],
    ['reject', 'not_granted', /Permission request denied/],
    ['no', 'not_granted', /Permission request denied/],
  ]) {
    await using(async core => {
      const f = fixture(core);
      try {
        await f.flow.propose(nativeContext(core).context, intent(core));
        const original = `\u0085${label.toUpperCase()}\u3000`;
        const result = await f.run(reply(core, 'label-owner-reply', original));
        assert.equal(result?.handled, true, label);
        assert.match(result.text, expectedText);
        assert.equal((await core.controller.inspect(core.resource.resource_id)).status, expectedStatus, label);
        assert.equal(core.calls.find(value => value.action === 'decide').text, original);
        assert.equal(f.downstream(), 0);
      } finally { f.close(); }
    });
  }
});


test('actual SDK owner conversation uses mutually authenticated HTTP Core without waiting for the owner', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  try {
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core))).status, 'sent');
    assert.equal(f.sent.length, 1);
    const result = await f.run(reply(core, 'http-owner-reply', 'allow'));
    assert.match(result.text, /Permission active/);
    assert.match(result.text, /Runtime: not ready/);
    const before = await core.controller.inspect(core.resource.resource_id);
    assert.deepEqual(await f.run(reply(core, 'http-owner-reply', 'allow')), result);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
    assert.equal((await f.flow.propose(nativeContext(core).context, intent(core, 'next-objective'))).status, 'reused');
    assert.equal(f.sent.length, 1);
    assert.equal(f.downstream(), 0);
  } finally { f.close(); await core.close(); }
});

test('authenticated HTTP no-proposal can fall through while a wrong native key cannot', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const good = fixture(core, undefined, core.transport);
  const bad = fixture(core, undefined, { ...core.transport, key: '2'.repeat(64) });
  try {
    assert.equal(await good.run(reply(core, 'ordinary-http', 'yes', null)), undefined);
    assert.equal(good.downstream(), 1);
    const result = await bad.run(reply(core, 'wrong-key', 'yes', null));
    assert.equal(result.handled, true);
    assert.match(result.text, /cannot yet confirm/);
    assert.equal(bad.downstream(), 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { good.close(); bad.close(); await core.close(); }
});

for (const mode of ['unsigned-404', 'changed-body', 'changed-proof', 'oversized-challenge']) {
  test(`HTTP ${mode} cannot manufacture a trusted no-proposal result`, { timeout: 30000 }, async () => {
    const core = await permissionHttpFixture();
    const f = fixture(core, undefined, core.transport);
    const original = globalThis.fetch;
    let posts = 0;
    try {
      globalThis.fetch = async (input, init) => {
        const url = String(input);
        if (url.startsWith(core.url) && url.endsWith('/challenge') && mode === 'oversized-challenge') return new Response('x'.repeat(32769));
        if (url.startsWith(core.url) && init?.method === 'POST') {
          posts++;
          if (mode === 'unsigned-404') return new Response(JSON.stringify({ ok: false, error: { code: 'permission_proposal_not_found' } }), { status: 404 });
          const response = await original(input, init);
          const body = await response.text();
          const headers = new Headers(response.headers);
          if (mode === 'changed-proof') headers.set('x-ciel-permission-proof', '0'.repeat(64));
          return new Response(mode === 'changed-body' ? `${body} ` : body, { status: response.status, headers });
        }
        return original(input, init);
      };
      const result = await f.run(reply(core, 'untrusted-no-proposal', 'yes', null));
      assert.equal(result?.handled, true);
      assert.match(result.text, /cannot yet confirm/);
      assert.equal(f.downstream(), 0);
      assert.equal(posts, mode === 'oversized-challenge' ? 0 : 1);
      globalThis.fetch = original;
      assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    } finally { globalThis.fetch = original; f.close(); await core.close(); }
  });
}

test('owner retirement during HTTP challenge prevents the subsequent native POST', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const native = reply(core, 'retired-before-post', 'allow');
  const original = globalThis.fetch;
  let posts = 0;
  try {
    globalThis.fetch = async (input, init) => {
      if (String(input).startsWith(core.url) && init?.method === 'POST') posts++;
      const response = await original(input, init);
      if (String(input).startsWith(core.url) && String(input).endsWith('/challenge')) native.authority.current = false;
      return response;
    };
    const result = await f.run(native);
    assert.equal(result.handled, true);
    assert.match(result.text, /cannot yet confirm/);
    assert.equal(posts, 0);
    assert.equal(f.downstream(), 0);
    globalThis.fetch = original;
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

test('a committed HTTP decision with lost response is inspected and explicitly replayed without renewing consent', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const original = globalThis.fetch;
  let lose = true, decisions = 0;
  try {
    await f.flow.propose(nativeContext(core).context, intent(core));
    globalThis.fetch = async (input, init) => {
      const response = await original(input, init);
      if (String(input).startsWith(core.url) && typeof init?.body === 'string' && JSON.parse(init.body).command.action === 'decide') {
        decisions++;
        if (lose) { lose = false; await response.arrayBuffer(); throw new Error('Synthetic lost HTTP response'); }
      }
      return response;
    };
    const first = await f.run(reply(core, 'same-http-owner-reply', 'allow'));
    assert.match(first.text, /cannot yet confirm/);
    assert.equal(decisions, 1);
    const before = await core.controller.inspect(core.resource.resource_id);
    assert.equal(before.status, 'active');
    assert.match((await f.run(reply(core, 'same-http-owner-reply', 'allow'))).text, /Permission active/);
    assert.equal(decisions, 2);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, before.grant);
    assert.equal(f.sent.length, 1);
    assert.equal(f.downstream(), 0);
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

test('HTTP transport configuration rejects non-loopback and credential-bearing destinations before IO', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const original = globalThis.fetch;
  let requests = 0;
  try {
    globalThis.fetch = async (...args) => { requests++; return original(...args); };
    for (const coreUrl of ['https://127.0.0.1', 'http://localhost:8787', 'http://example.com', 'http://secret@127.0.0.1', 'http://127.0.0.1/?secret=value', 'not-a-url-with-secret']) {
      assert.throws(() => new NativePermissionConversation({ binding: core.binding, hostId: 'fixture-host', transport: { ...core.transport, coreUrl }, host: { async capture() {}, async sendSummary() { throw new Error('Unexpected send'); } } }), { message: 'PERMISSION_TRANSPORT_UNKNOWN' });
    }
    assert.equal(requests, 0);
  } finally { globalThis.fetch = original; await core.close(); }
});


function permissionMac(key, ...parts) {
  const context = createHmac('sha256', key);
  for (const part of parts) context.update(part);
  return context.digest('hex');
}

for (const size of [32768, 32769]) {
  for (const phase of ['challenge', 'response']) {
    test(`HTTP ${phase} enforces its byte boundary at ${size}`, { timeout: 30000 }, async () => {
      const core = await permissionHttpFixture();
      const f = fixture(core, undefined, core.transport);
      const original = globalThis.fetch;
      let posts = 0;
      try {
        globalThis.fetch = async (input, init) => {
          if (init?.method === 'POST') posts++;
          const response = await original(input, init);
          if (!String(input).startsWith(core.url)) return response;
          const selected = phase === 'challenge' ? String(input).endsWith('/challenge') : init?.method === 'POST';
          if (!selected) return response;
          const body = await response.text();
          const padded = body + ' '.repeat(size - Buffer.byteLength(body));
          const headers = new Headers(response.headers);
          if (phase === 'response') {
            const frame = JSON.parse(init.body);
            headers.set('x-ciel-permission-proof', permissionMac(core.transport.key,
              'ciel.permission.response.v1\0native\0', frame.generation, '\0', frame.nonce, '\0', String(response.status), '\0', padded));
          }
          return new Response(padded, { status: response.status, headers });
        };
        const result = await f.run(reply(core, 'byte-boundary', 'yes', null));
        if (size === 32768) {
          assert.equal(result, undefined);
          assert.equal(f.downstream(), 1);
        } else {
          assert.equal(result?.handled, true);
          assert.match(result.text, /cannot yet confirm/);
          assert.equal(f.downstream(), 0);
        }
        assert.equal(posts, phase === 'challenge' && size > 32768 ? 0 : 1);
      } finally { globalThis.fetch = original; f.close(); await core.close(); }
    });
  }
}

test('HTTP captured-response cannot turn a new owner reply into an authenticated result', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const original = globalThis.fetch;
  let captured, posts = 0, dispatched = 0;
  try {
    globalThis.fetch = async (input, init) => {
      if (!String(input).startsWith(core.url) || init?.method !== 'POST') return original(input, init);
      posts++;
      if (captured !== undefined) return new Response(captured.body, captured.options);
      const response = await original(input, init);
      dispatched++;
      captured = { body: await response.text(), options: { status: response.status, headers: new Headers(response.headers) } };
      return new Response(captured.body, captured.options);
    };
    assert.equal(await f.run(reply(core, 'first-authenticated-reply', 'yes', null)), undefined);
    assert.equal(f.downstream(), 1);
    const result = await f.run(reply(core, 'new-owner-reply', 'yes', null));
    assert.equal(result?.handled, true);
    assert.match(result.text, /cannot yet confirm/);
    assert.equal(posts, 2);
    assert.equal(dispatched, 1);
    assert.equal(f.downstream(), 1);
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

test('HTTP status proof is verified before classifying an ordinary Core error', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const original = globalThis.fetch;
  let posts = 0;
  try {
    await assert.rejects(f.flow.menu(nativeContext(core).context, ['missing']), error =>
      error instanceof PermissionControllerError && error.code === 'permission_resource_not_found');
    globalThis.fetch = async (input, init) => {
      const response = await original(input, init);
      if (!String(input).startsWith(core.url) || init?.method !== 'POST') return response;
      posts++;
      assert.equal(response.status, 404);
      return new Response(await response.text(), { status: 409, headers: new Headers(response.headers) });
    };
    await assert.rejects(f.flow.menu(nativeContext(core).context, ['missing']), { message: 'PERMISSION_TRANSPORT_UNKNOWN' });
    assert.equal(posts, 1);
    assert.equal(f.downstream(), 0);
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

for (const generation of ['AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA', 'urn:uuid:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa']) {
  test(`native HTTP rejects noncanonical generation ${generation.split(':')[0]}`, { timeout: 30000 }, async () => {
    const core = await permissionHttpFixture();
    const f = fixture(core, undefined, core.transport);
    const original = globalThis.fetch;
    let posts = 0;
    try {
      globalThis.fetch = async (input, init) => {
        if (init?.method === 'POST') posts++;
        if (String(input).startsWith(core.url) && String(input).endsWith('/challenge')) {
          const proof = permissionMac(core.transport.key, 'ciel.permission.server.v1\0native\0', generation,
            '\0', core.binding.owner, '\0', core.binding.agent, '\0', core.binding.deployment);
          return new Response(JSON.stringify({ generation, proof }));
        }
        return original(input, init);
      };
      const result = await f.run(reply(core, 'noncanonical-generation', 'yes', null));
      assert.equal(result?.handled, true);
      assert.equal(posts, 0);
      assert.equal(f.downstream(), 0);
    } finally { globalThis.fetch = original; f.close(); await core.close(); }
  });
}

test('HTTP empty chunks exhaust the finite read budget and release the reader before POST', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const original = globalThis.fetch;
  let chunks = 0, cancelled = 0, posts = 0;
  try {
    globalThis.fetch = async (_input, init) => {
      if (init?.method === 'POST') posts++;
      return new Response(new ReadableStream({
        pull(controller) { chunks++; controller.enqueue(new Uint8Array()); },
        cancel() { cancelled++; },
      }));
    };
    const result = await f.run(reply(core, 'empty-chunks', 'yes', null));
    assert.equal(result?.handled, true);
    assert.ok(chunks >= 32769 && chunks <= 32770, `Unexpected chunk count ${chunks}`);
    assert.equal(cancelled, 1);
    assert.equal(posts, 0);
    assert.equal(f.downstream(), 0);
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

test('HTTP transport deadline aborts a pending challenge before owner-hook deadline', { timeout: 10000 }, async () => {
  const core = await permissionHttpFixture();
  const f = fixture(core, undefined, core.transport);
  const original = globalThis.fetch;
  let requests = 0, captured;
  try {
    globalThis.fetch = async (_input, init) => {
      requests++;
      captured = init.signal;
      return new Promise((_resolve, reject) => {
        captured.throwIfAborted();
        captured.addEventListener('abort', () => reject(captured.reason), { once: true });
      });
    };
    const result = await f.run(reply(core, 'transport-deadline', 'yes', null));
    assert.equal(result?.handled, true);
    assert.equal(captured?.aborted, true);
    assert.equal(captured.reason.name, 'TimeoutError');
    assert.equal(requests, 1);
    assert.equal(f.downstream(), 0);
  } finally { globalThis.fetch = original; f.close(); await core.close(); }
});

function messageAuthorityContext(core, message = { id: 'message-objective', sender: 'owner', text: 'Manage money', replyTo: null }) {
  const native = nativeContext(core, message);
  delete native.context.invocation;
  let checks = 0;
  native.context.authority = {
    kind: 'message', owner: 'owner', agentId: 'agent',
    assertCurrent() { if (!native.authority.current) throw new Error('SYNTHETIC_RETIRED'); },
    async revalidateOwner(signal) { signal.throwIfAborted(); checks++; if (!native.authority.owner) throw new Error('SYNTHETIC_OWNER_REVOKED'); },
  };
  return { ...native, checks: () => checks };
}

test('async message authority can propose and approve through the existing SDK and Core journal', { timeout: 30000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const objective = messageAuthorityContext(core);
    assert.equal((await f.flow.propose(objective.context, intent(core))).status, 'sent');
    const reply = messageAuthorityContext(core, { id: 'async-owner-reply', sender: 'owner', text: 'allow', replyTo: 'summary-1' });
    const result = await f.run(reply);
    assert.equal(result?.handled, true);
    assert.match(result.text, /Permission active/);
    assert.ok(objective.checks() > 0);
    assert.ok(reply.checks() > 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).grant.calendar_months, 3);
  } finally { f.close(); }
}));


test('async owner checks recheck synchronous custody after the awaited policy result', { timeout: 30000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const input = messageAuthorityContext(core);
    const ready = deferred(), release = deferred();
    input.context.authority.revalidateOwner = async () => { ready.resolve(); await release.promise; };
    const result = f.flow.menu(input.context, [core.resource.resource_id]);
    await ready.promise;
    input.authority.current = false;
    release.resolve();
    await assert.rejects(result, /SYNTHETIC_RETIRED/);
    assert.equal(core.calls.length, 0);
  } finally { f.close(); }
}));

test('a non-settling async owner check remains inside the conversation deadline', { timeout: 10000 }, async () => using(async core => {
  const f = fixture(core);
  try {
    const input = messageAuthorityContext(core);
    input.context.authority.revalidateOwner = () => new Promise(() => {});
    await assert.rejects(f.flow.menu(input.context, [core.resource.resource_id]), { message: 'PERMISSION_OUTCOME_UNKNOWN' });
    assert.equal(core.calls.length, 0);
  } finally { f.close(); }
}));

for (const invalid of ['mixed-proof', 'missing-owner-check', 'foreign-owner', 'foreign-agent']) {
  test(`message authority ${invalid} cannot reach controller IO`, { timeout: 30000 }, async () => using(async core => {
    const f = fixture(core);
    try {
      const input = messageAuthorityContext(core);
      if (invalid === 'mixed-proof') input.context.invocation = nativeContext(core).context.invocation;
      if (invalid === 'missing-owner-check') delete input.context.authority.revalidateOwner;
      if (invalid === 'foreign-owner') input.context.authority.owner = 'foreign';
      if (invalid === 'foreign-agent') input.context.authority.agentId = 'foreign';
      await assert.rejects(f.flow.menu(input.context, [core.resource.resource_id]), /PERMISSION_(NATIVE_AUTHORITY_REQUIRED|OWNER_REQUIRED)/);
      assert.equal(core.calls.length, 0);
    } finally { f.close(); }
  }));
}

test('owner retirement between async validation and HTTP dispatch cannot send a late POST', { timeout: 30000 }, async () => {
  const original = globalThis.fetch;
  let latePosts = 0, retired = 0;
  try {
    for (let depth = 0; depth < 12; depth++) {
      const core = await permissionHttpFixture();
      const f = fixture(core, undefined, core.transport);
      const input = messageAuthorityContext(core);
      let armed = false;
      const revalidate = input.context.authority.revalidateOwner;
      input.context.authority.revalidateOwner = async signal => {
        await revalidate(signal);
        if (armed) {
          armed = false;
          const retire = remaining => queueMicrotask(() => {
            if (remaining > 0) retire(remaining - 1);
            else { input.authority.current = false; retired++; }
          });
          retire(depth);
        }
      };
      globalThis.fetch = async (url, init) => {
        if (init?.method === 'POST' && !input.authority.current) latePosts++;
        const response = await original(url, init);
        if (String(url).endsWith('/challenge')) armed = true;
        return response;
      };
      try { await f.flow.menu(input.context, [core.resource.resource_id]).catch(() => {}); }
      finally { globalThis.fetch = original; f.close(); await core.close(); }
    }
    assert.equal(retired, 12);
    assert.equal(latePosts, 0);
  } finally { globalThis.fetch = original; }
});

test('injected controller dispatch rechecks custody in the caller continuation', { timeout: 30000 }, async () => {
  let lateCalls = 0;
  for (let depth = 0; depth < 12; depth++) {
    await using(async core => {
      const input = messageAuthorityContext(core);
      let scheduled = false;
      const revalidate = input.context.authority.revalidateOwner;
      input.context.authority.revalidateOwner = async signal => {
        await revalidate(signal);
        if (!scheduled) {
          scheduled = true;
          const retire = remaining => queueMicrotask(() => {
            if (remaining > 0) retire(remaining - 1);
            else input.authority.current = false;
          });
          retire(depth);
        }
      };
      const controller = { ...core.controller, inspect(...args) {
        if (!input.authority.current) lateCalls++;
        return core.controller.inspect(...args);
      } };
      const f = fixture(core, controller);
      try { await f.flow.menu(input.context, [core.resource.resource_id]).catch(() => {}); }
      finally { f.close(); }
    });
  }
  assert.equal(lateCalls, 0);
});
