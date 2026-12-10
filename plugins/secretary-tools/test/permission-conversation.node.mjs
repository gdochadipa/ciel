// Actual locked SDK claiming hooks + real Rust bus/SQLite; host authority/delivery are synthetic.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { permissionCoreFixture } from './helpers/permission-core-fixture.mjs';
import { registerNativePermissionConversation } from '../dist/index.js';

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
function fixture(core, controller = core.controller) {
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
  const flow = registerNativePermissionConversation(api, { binding: core.binding, hostId: 'fixture-host', controller, host });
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
    assert.match(f.sent[0].text, /allow \/ deny/);
    assert.doesNotMatch(f.sent[0].text, new RegExp(proposal.proposalId));
    assert.equal(core.calls.filter(call => call.action === 'decide').length, 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    const result = await f.run(reply(core, 'decision', ' ALLOW '));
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
    assert.match(f.sent[0].text, /setuju \/ tidak/);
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
