import { test } from 'node:test';
import { spawnSync } from 'node:child_process';
import assert from 'node:assert/strict';
import { readFile, mkdtemp, realpath, mkdir, writeFile, chmod, rename, symlink, link, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import entry from '../../plugins/secretary-tools/dist/index.js';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { join } from 'node:path';
import { __cielTestRegistry as createRegistry } from './node_modules/openclaw/dist/loader-runtime-load-Bx6UTjpr.mjs';
import { createHookRunner, setActiveRegistry, clearActiveRegistry } from './sdk-exports.mjs';
import { resolveCommandAuthorizationAsync } from 'openclaw/plugin-sdk/command-auth-native';
import { registerNativePermissionConversation } from '../../plugins/secretary-tools/dist/index.js';
import { permissionHttpFixture } from '../../plugins/secretary-tools/test/helpers/permission-http-fixture.mjs';

const owner = '+15555550123';
const selectedRoute = { host: 'fixture-host', channel: 'whatsapp', account: 'default', conversation: owner, private: true };
const manifest = JSON.parse(await readFile(new URL('../../plugins/secretary-tools/openclaw.plugin.json', import.meta.url), 'utf8'));
const logger = { info() {}, warn() {}, debug() {}, error(message) { throw new Error(message); } };
function registry(core, version = '2026.12.3', pluginConfig = { owner }) {
  const config = { commands: { ownerAllowFrom: [owner] }, plugins: { enabled: true, allow: ['secretary-tools'], entries: {
    'secretary-tools': { enabled: true, config: pluginConfig },
  } } };
  const builder = createRegistry({ logger, runtime: { version, config: { current: () => config }, gateway: { isAvailable: async () => false } }, coreGatewayMethodNames: [], activateGlobalSideEffects: false });
  const source = fileURLToPath(new URL('../../plugins/secretary-tools/dist/index.js', import.meta.url));
  const record = { ...manifest, source, rootDir: fileURLToPath(new URL('../../plugins/secretary-tools/', import.meta.url)), origin: 'workspace', format: 'bundle', enabled: true, status: 'loaded', toolNames: [], hookNames: [], commandNames: [], gatewayMethods: [], cliRegistrars: [], serviceIds: [], services: [] };
  builder.registry.plugins.push(record);
  const api = builder.createApi(record, { config, pluginConfig, registrationMode: 'full' });
  const options = { binding: core.binding, hostId: 'fixture-host', transport: core.transport,
    sdk12: { routes: [selectedRoute], language: 'en' } };
  return { api, config, options, builder, registry: builder.registry, runner: createHookRunner(builder.registry, { logger, catchErrors: false }) };
}
function turn(body = 'allow', messageId = 'owner-reply', replyTo = 'platform-summary') {
  const state = { current: true, adopted: 0, processed: 0, idle: 0 };
  const abort = new AbortController();
  const delivered = [], queued = [], before = [];
  const event = { ctx: {
    Provider: 'whatsapp', OriginatingChannel: 'whatsapp', AccountId: 'default', OriginatingAccountId: 'default',
    OriginatingTo: owner, From: owner, To: '+15555550124', SenderId: owner, SenderE164: owner,
    ChatType: 'direct', SessionKey: 'agent:agent:owner', RawBody: body, MessageSid: messageId,
    ...(replyTo === null ? {} : { ReplyToId: replyTo }), CommandTurn: { kind: 'normal', source: 'message', authorized: false },
  }, sessionKey: 'agent:agent:owner', originatingChannel: 'whatsapp', originatingAccountId: 'default',
  originatingTo: owner, originatingChatType: 'direct', sendPolicy: 'allow', inboundAudio: false,
  shouldRouteToOriginating: false, shouldSendToolSummaries: false, shouldSendFullToolDetails: false };
  const context = {
    dispatchKind: 'agent', abortSignal: abort.signal,
    turnAdoption: {
      async adopt() { if (!state.current) throw new Error('SYNTHETIC_RETIRED'); state.adopted++; },
      assertCurrent() { if (!state.current) throw new Error('SYNTHETIC_RETIRED'); },
    },
    dispatcher: {
      appendBeforeDeliver(callback) { before.push(callback); },
      sendFinalReply(payload) { queued.push(payload); return true; },
      async waitForIdle() {
        for (const original of queued) {
          let payload = original;
          for (const callback of before) payload = await callback(payload, { kind: 'final' });
          if (payload !== null) delivered.push(payload);
        }
      },
    },
    recordProcessed() { state.processed++; }, markIdle() { state.idle++; },
  };
  return { event, context, state, abort, delivered, queued };
}
async function seed(core) {
  const proposed = await core.controller.propose({ request_id: 'proposal', resource_id: core.resource.resource_id,
    route: selectedRoute, scope: { tabs: { kind: 'all' }, actions: ['read'] }, renew: false, replace_pending: false });
  assert.equal(proposed.expires_at - proposed.created_at, 15 * 60);
  await core.controller.prepareDelivery(proposed.proposal_id);
  await core.controller.recordDelivery({ delivery_id: 'observed', proposal_id: proposed.proposal_id, route: selectedRoute,
    scope_digest: proposed.scope_digest, proposal_digest: proposed.proposal_digest, state: 'sent', message_id: 'platform-summary' });
}

test('SDK12 accepts one quoted approve for a 15-minute proposal without a typed ID', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    await seed(core);
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    assert.deepEqual(f.registry.diagnostics, []);
    const unrelated = turn('approve', 'wrong-quote', 'unrelated-prompt');
    await f.runner.runReplyDispatch(unrelated.event, unrelated.context);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
    const input = turn('approve');
    const result = await f.runner.runReplyDispatch(input.event, input.context);
    assert.equal(result?.handled, true);
    assert.equal(result.queuedFinal, true);
    assert.equal(input.state.adopted, 1);
    assert.equal(input.delivered.length, 1);
    assert.match(input.delivered[0].text, /Permission active/);
    const accepted = await core.controller.inspect(core.resource.resource_id);
    assert.equal(accepted.status, 'active');
    assert.equal(input.state.processed, 1);
    const replay = turn('approve');
    await f.runner.runReplyDispatch(replay.event, replay.context);
    assert.deepEqual((await core.controller.inspect(core.resource.resource_id)).grant, accepted.grant);
  } finally { await core.close(); }
});


function channel(f, controls) {
  f.config.plugins.allow.push('whatsapp');
  f.config.plugins.entries.whatsapp = { enabled: true };
  f.config.channels = { whatsapp: { enabled: true, allowFrom: [owner] } };
  const record = { id: 'whatsapp', name: 'Synthetic WhatsApp', source: fileURLToPath(import.meta.url),
    rootDir: fileURLToPath(new URL('./', import.meta.url)), origin: 'workspace', format: 'bundle', enabled: true,
    status: 'loaded', toolNames: [], hookNames: [], commandNames: [], gatewayMethods: [], cliRegistrars: [], serviceIds: [], services: [], channelIds: [], channels: ['whatsapp'] };
  f.registry.plugins.push(record);
  const api = f.builder.createApi(record, { config: f.config, pluginConfig: {}, registrationMode: 'full' });
  api.registerChannel({ plugin: {
    id: 'whatsapp', meta: { id: 'whatsapp', label: 'Synthetic WhatsApp', selectionLabel: 'Synthetic WhatsApp', docsPath: '/synthetic', blurb: 'Local fixture' },
    capabilities: { chatTypes: ['direct'] },
    config: { listAccountIds: () => ['default'], resolveAccount: () => ({ accountId: 'default', enabled: true, configured: true }) },
    outbound: { deliveryMode: 'direct', textChunkLimit: 10000,
      sanitizeText({ text }) { controls.onPrepare?.(); return text; },
      resolveTarget: ({ to }) => ({ ok: true, to }),
      async sendText(context) {
        controls.sent.push({ to: context.to, text: context.text, accountId: context.accountId });
        if (controls.acknowledge) return controls.acknowledge(context.signal);
        if (controls.lose) throw new Error('Synthetic acknowledgement lost');
        return { channel: 'whatsapp', messageId: `platform-${controls.sent.length}` };
      },
    },
  } });
  assert.equal(f.registry.channels.length, 1);
  setActiveRegistry(f.registry);
}
function objectiveContext(core, f, native) {
  return { binding: core.binding, route: selectedRoute, language: 'en', signal: native.abort.signal,
    message: { id: native.event.ctx.MessageSid, sender: owner, text: native.event.ctx.RawBody, replyTo: null },
    authority: {
      kind: 'message', owner, agentId: 'agent', assertCurrent: () => native.context.turnAdoption.assertCurrent(),
      async revalidateOwner(signal) {
        signal.throwIfAborted();
        const policy = await resolveCommandAuthorizationAsync({ cfg: f.config, ctx: native.event.ctx, commandAuthorized: false });
        if (policy.senderIsOwner !== true || policy.senderId !== owner) throw new Error('SYNTHETIC_OWNER_REVOKED');
      },
    },
  };
}

test('SDK12 native proposal uses observed SDK platform IDs before accepting a reply', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  const f = registry(core);
  const controls = { sent: [], lose: false };
  try {
    channel(f, controls);
    const delayed = process.env.CIEL_SDK12_DELAY_COLD_START === '1';
    if (delayed) {
      // Only the delayed-runtime child isolates sender initialization from SQLite startup.
      // The ordinary first-send case still runs cold. Never drain or send to prime the worker.
      const { countPendingDeliveryQueueEntries } = await import('./node_modules/openclaw/dist/delivery-queue-sqlite--j-bhWE7.mjs');
      assert.equal(await countPendingDeliveryQueueEntries(['ciel-fixture'], process.env.OPENCLAW_STATE_DIR), 0);
    }
    const started = performance.now();
    const flow = await registerNativePermissionConversation(f.api, f.options);
    if (delayed) assert.ok(performance.now() - started >= 4400, 'sender initialization must await the injected 4500 ms delay');
    assert.equal(controls.sent.length, 0);
    const input = turn('Manage my money', 'objective', null);
    const status = await flow.propose(objectiveContext(core, f, input), { requestId: 'native-proposal', resourceId: core.resource.resource_id,
      scope: { tabs: { kind: 'all' }, actions: ['read'] }, renew: false, replacePending: false });
    assert.equal(status.status, 'sent');
    assert.equal(controls.sent.length, 1);
    assert.equal(controls.sent[0].to, owner);
    const retained = await core.controller.inspectProposal('native-proposal');
    assert.equal(retained.deliveries.some(item => item.state === 'sent' && item.message_id === 'platform-1'), true);
    const reply = turn('allow', 'native-allow', 'platform-1');
    const result = await f.runner.runReplyDispatch(reply.event, reply.context);
    assert.equal(result?.handled, true);
    assert.match(reply.delivered[0].text, /Permission active/);
  } finally { await clearActiveRegistry(f.registry); await core.close(); }
});


for (const failure of ['lost-ack', 'revoked-owner', 'retired-turn']) {
  test(`SDK12 ${failure} never promotes unknown delivery or resends the proposal`, { timeout: 30000 }, async () => {
    const core = await permissionHttpFixture({ owner });
    const f = registry(core);
    const controls = { sent: [], lose: failure === 'lost-ack' };
    try {
      channel(f, controls);
      const flow = await registerNativePermissionConversation(f.api, f.options);
      const input = turn('Manage money', 'failed-objective', null);
      if (failure === 'revoked-owner') controls.onPrepare = () => { f.config.commands.ownerAllowFrom = ['+15555550199']; };
      if (failure === 'retired-turn') controls.onPrepare = () => { input.state.current = false; };
      const native = objectiveContext(core, f, input);
      const intent = { requestId: 'failed-proposal', resourceId: core.resource.resource_id,
        scope: { tabs: { kind: 'all' }, actions: ['read'] }, renew: false, replacePending: false };
      assert.equal((await flow.propose(native, intent)).status, 'unconfirmed');
      assert.equal(controls.sent.length, failure === 'lost-ack' ? 1 : 0);
      const retained = await core.controller.inspectProposal('failed-proposal');
      assert.equal(retained.deliveries.some(item => item.state === 'sent'), false);
      assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'not_granted');
      const fresh = turn('Manage money', 'retry-objective', null);
      f.config.commands.ownerAllowFrom = [owner];
      assert.equal((await flow.propose(objectiveContext(core, f, fresh), intent)).status, 'retained');
      assert.equal(controls.sent.length, failure === 'lost-ack' ? 1 : 0);
    } finally { await clearActiveRegistry(f.registry); await core.close(); }
  });
}

test('SDK12 plain yes without a pending proposal falls through after authenticated Core refusal', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    const input = turn('yes', 'ordinary-chat', null);
    assert.equal(await f.runner.runReplyDispatch(input.event, input.context), undefined);
    assert.equal(input.state.adopted, 1);
    assert.equal(input.queued.length, 0);
    assert.equal(input.state.processed, 0);
  } finally { await core.close(); }
});

for (const invalid of ['missing-custody', 'wire-context', 'group', 'foreign-agent', 'foreign-route', 'nonowner', 'unrelated-chat']) {
  test(`SDK12 ${invalid} cannot submit a Core decision`, { timeout: 30000 }, async () => {
    const core = await permissionHttpFixture({ owner });
    const original = globalThis.fetch;
    let posts = 0;
    try {
      const f = registry(core);
      await registerNativePermissionConversation(f.api, f.options);
      const input = turn();
      if (invalid === 'missing-custody') delete input.context.turnAdoption;
      if (invalid === 'wire-context') input.context = JSON.parse(JSON.stringify(input.context));
      if (invalid === 'group') input.event.ctx.ChatType = 'group';
      if (invalid === 'foreign-agent') { input.event.sessionKey = 'agent:foreign:owner'; input.event.ctx.SessionKey = input.event.sessionKey; }
      if (invalid === 'foreign-route') input.event.originatingTo = '+15555550199';
      if (invalid === 'nonowner') f.config.commands.ownerAllowFrom = ['+15555550199'];
      if (invalid === 'unrelated-chat') input.event.ctx.RawBody = 'Please explain this spreadsheet';
      globalThis.fetch = async (url, init) => { if (String(url).startsWith(core.url) && init?.method === 'POST') posts++; return original(url, init); };
      assert.equal(await f.runner.runReplyDispatch(input.event, input.context), undefined);
      assert.equal(posts, 0);
      assert.equal(input.state.adopted, 0);
      assert.equal(input.queued.length, 0);
    } finally { globalThis.fetch = original; await core.close(); }
  });
}

for (const retired of ['owner', 'custody', 'config']) {
  test(`SDK12 ${retired} retirement during Core challenge prevents POST and ordinary model fallback`, { timeout: 30000 }, async () => {
    const core = await permissionHttpFixture({ owner });
    const original = globalThis.fetch;
    let posts = 0;
    try {
      const f = registry(core);
      await registerNativePermissionConversation(f.api, f.options);
      const input = turn();
      globalThis.fetch = async (url, init) => {
        if (String(url).startsWith(core.url) && init?.method === 'POST') posts++;
        const response = await original(url, init);
        if (String(url).startsWith(core.url) && String(url).endsWith('/challenge')) {
          if (retired === 'owner') {
            f.config.commands.ownerAllowFrom = ['+15555550199'];
            f.config.commands.allowFrom = { whatsapp: ['*'] };
          } else if (retired === 'config') f.config.logging = { level: 'silent' };
          else input.state.current = false;
        }
        return response;
      };
      const result = await f.runner.runReplyDispatch(input.event, input.context);
      assert.equal(result?.handled, true);
      assert.equal(posts, 0);
      assert.equal(input.queued.length, 0);
    } finally { globalThis.fetch = original; await core.close(); }
  });
}

test('SDK12 registration rejects older host versions before binding hooks', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    const f = registry(core, '2026.10.7');
    assert.throws(() => registerNativePermissionConversation(f.api, f.options), { message: 'PERMISSION_HOST_UNSUPPORTED' });
    assert.equal(f.registry.typedHooks.length, 0);
  } finally { await core.close(); }
});


test('SDK12 owner bookkeeping failure cannot reopen a committed approval to model dispatch', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    await seed(core);
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    const input = turn();
    input.context.recordProcessed = () => { throw new Error('Synthetic host bookkeeping failure'); };
    const result = await f.runner.runReplyDispatch(input.event, input.context);
    assert.equal(result?.handled, true);
    assert.equal(input.state.idle, 1);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
  } finally { await core.close(); }
});

test('SDK12 reply custody invalidates when config changes during settled delivery', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    await seed(core);
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    const input = turn();
    const original = input.context.dispatcher.waitForIdle;
    input.context.dispatcher.waitForIdle = async () => {
      f.config.commands.ownerAllowFrom = ['+15555550199'];
      await original();
    };
    const result = await f.runner.runReplyDispatch(input.event, input.context);
    assert.equal(result?.handled, true);
    assert.equal(result.queuedFinal, false);
    assert.equal(input.delivered.length, 0);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
  } finally { await core.close(); }
});


test('SDK12 a stalled dispatcher is consumed before the hook timeout and late delivery is fenced', { timeout: 15000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  let release;
  try {
    await seed(core);
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    const input = turn();
    const original = input.context.dispatcher.waitForIdle;
    input.context.dispatcher.waitForIdle = async () => {
      await new Promise(resolve => { release = resolve; });
      await original();
    };
    const started = Date.now();
    const result = await f.runner.runReplyDispatch(input.event, input.context);
    assert.deepEqual(result, { handled: true, queuedFinal: false, counts: { tool: 0, block: 0, final: 0 } });
    assert.ok(Date.now() - started < 5800);
    assert.equal(input.state.processed, 1);
    assert.equal(input.state.idle, 1);
    assert.equal((await core.controller.inspect(core.resource.resource_id)).status, 'active');
    assert.equal(typeof release, 'function');
    release();
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(input.delivered.length, 0);
    assert.equal(input.state.processed, 1);
    assert.equal(input.state.idle, 1);
  } finally { release?.(); await core.close(); }
});

test('SDK12 refuses mixed host compositions before registering any hook', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    const f = registry(core);
    assert.throws(() => registerNativePermissionConversation(f.api, { ...f.options, host: {} }), { message: 'PERMISSION_CONFIGURATION_MISMATCH' });
    assert.equal(f.registry.typedHooks.length, 0);
  } finally { await core.close(); }
});

test('SDK12 retains 64 live frames and consumes overflow without evicting or reopening it', { timeout: 15000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  const original = globalThis.fetch;
  const pending = [];
  let challenges = 0, posts = 0, ready;
  const allEntered = new Promise(resolve => { ready = resolve; });
  try {
    const f = registry(core);
    await registerNativePermissionConversation(f.api, f.options);
    globalThis.fetch = (url, init) => {
      if (!String(url).startsWith(core.url)) return original(url, init);
      if (init?.method === 'POST') posts++;
      challenges++;
      if (challenges === 64) ready();
      return new Promise((_resolve, reject) => {
        init.signal.throwIfAborted();
        init.signal.addEventListener('abort', () => reject(init.signal.reason), { once: true });
      });
    };
    for (let index = 0; index < 64; index++) {
      const input = turn('allow', `pending-${index}`, null);
      pending.push(f.runner.runReplyDispatch(input.event, input.context));
    }
    await allEntered;
    const overflow = turn('allow', 'overflow', null);
    assert.deepEqual(await f.runner.runReplyDispatch(overflow.event, overflow.context),
      { handled: true, queuedFinal: false, counts: { tool: 0, block: 0, final: 0 } });
    assert.equal(challenges, 64);
    assert.equal(posts, 0);
    assert.equal(overflow.state.adopted, 0);
    assert.equal(overflow.state.processed, 1);
    assert.equal(overflow.state.idle, 1);
    for (const result of await Promise.all(pending)) assert.equal(result?.handled, true);
    assert.equal(posts, 0);
  } finally { await Promise.allSettled(pending); globalThis.fetch = original; await core.close(); }
});


test('SDK12 cold sender initialization completes before the proposal deadline starts', { timeout: 30000 }, () => {
  const environment = { ...process.env, CIEL_SDK12_DELAY_COLD_START: '1' };
  delete environment.NODE_TEST_CONTEXT;
  const child = spawnSync(process.execPath, ['--import', fileURLToPath(new URL('./resolve.mjs', import.meta.url)),
    '--test', '--test-name-pattern=^SDK12 native proposal uses observed SDK platform IDs', fileURLToPath(import.meta.url)], {
    env: environment, encoding: 'utf8', timeout: 25000, maxBuffer: 2 * 1024 * 1024,
  });
  assert.match(child.stdout, /SDK12 native proposal uses observed SDK platform IDs/);
  assert.match(child.stdout, /tests 1(?:\n|\r)/);
  assert.equal(child.status, 0, child.stdout + child.stderr);
});

test('SDK12 registration reserves the instance until sender initialization finishes', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  const original = globalThis.fetch;
  let coreRequests = 0;
  globalThis.fetch = (url, init) => {
    if (String(url).startsWith(core.url)) coreRequests++;
    return original(url, init);
  };
  try {
    const f = registry(core);
    const ready = registerNativePermissionConversation(f.api, f.options);
    assert.equal(f.registry.typedHooks.length, 0);
    assert.throws(() => registerNativePermissionConversation(f.api, f.options), { message: 'PERMISSION_ALREADY_REGISTERED' });
    await ready;
    assert.equal(f.registry.typedHooks.length, 1);
    assert.equal(coreRequests, 0);
  } finally { globalThis.fetch = original; await core.close(); }
});

test('SDK12 failed sender initialization leaves no decision hook or Core request', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  const original = globalThis.fetch;
  let coreRequests = 0;
  globalThis.fetch = (url, init) => {
    if (String(url).startsWith(core.url)) coreRequests++;
    return original(url, init);
  };
  try {
    const f = registry(core);
    f.config.plugins.enabled = false;
    await assert.rejects(registerNativePermissionConversation(f.api, f.options), { message: 'PERMISSION_HOST_UNAVAILABLE' });
    assert.equal(f.registry.typedHooks.length, 0);
    assert.equal(coreRequests, 0);
  } finally { globalThis.fetch = original; await core.close(); }
});


// These cases enter through the packaged default registration and its SDK service lifecycle.
async function stockEntry({ lose = false, prepare, prepareFiles, keyInsideOtherWorkspace = false, now } = {}) {
  const core = await permissionHttpFixture({ owner, now });
  const directory = await realpath(await mkdtemp(join(tmpdir(), 'ciel-stock-permission-')));
  const workspace = join(directory, 'workspace');
  const otherWorkspace = join(directory, 'other');
  await mkdir(workspace, { mode: 0o700 });
  await mkdir(otherWorkspace, { mode: 0o700 });
  const keyFile = join(keyInsideOtherWorkspace ? otherWorkspace : directory, 'native.key');
  await writeFile(keyFile, core.transport.key + '\n', { mode: 0o600 });
  const pluginConfig = { owner, coreUrl: core.transport.coreUrl, permissionConversation: {
    enabled: true, agent: core.binding.agent, deployment: core.binding.deployment, hostId: selectedRoute.host,
    keyFile, routes: [{ channel: selectedRoute.channel, account: selectedRoute.account, conversation: owner }], language: 'en',
  } };
  await prepareFiles?.({ keyFile, directory, pluginConfig });
  const f = registry(core, '2026.12.3', pluginConfig);
  f.config.agents = { defaults: { workspace }, entries: { agent: { workspace }, other: { workspace: otherWorkspace } } };
  const controls = { sent: [], lose };
  channel(f, controls);
  prepare?.(f, pluginConfig);
  let service;
  const close = async () => {
    try { await service?.stop?.({ config: f.config, workspaceDir: workspace, logger }); }
    finally { await clearActiveRegistry(f.registry); await core.close(); await rm(directory, { recursive: true, force: true }); }
  };
  try {
    entry.register(f.api);
    assert.deepEqual(f.registry.diagnostics, []);
    assert.deepEqual(f.registry.tools.flatMap(tool => tool.names).sort(), ['ciel_permissions_propose', 'ciel_permissions_status']);
    assert.equal(f.registry.services.length, 1);
    service = f.registry.services[0].service;
    const serviceContext = { config: f.config, workspaceDir: workspace, stateDir: join(directory, 'state'), logger };
    const current = { invocation: true, audience: true };
    const native = { agentId: core.binding.agent, sessionKey: 'agent:agent:owner', sessionId: 'stock-session',
      requesterSenderId: owner, senderIsOwner: true, workspaceDir: workspace,
      deliveryContext: { channel: 'whatsapp', accountId: 'default', to: owner },
      memoryAudience: { kind: 'owner-private', agentId: core.binding.agent }, inputProvenance: { kind: 'external_user' },
      assertInvocationCurrent() { if (!current.invocation) throw new Error('SYNTHETIC_RETIRED'); },
      assertMemoryAudienceCurrent() { if (!current.audience) throw new Error('SYNTHETIC_AUDIENCE_RETIRED'); },
    };
    const tool = (name, context = native) => f.registry.tools.find(tool => tool.names.includes(name)).factory(context);
    const execute = (name, input, context = native) => tool(name, context).execute('synthetic-call', input, new AbortController().signal);
    const intent = { requestId: 'stock-proposal', resourceId: core.resource.resource_id, scope: { tabs: { kind: 'all' }, actions: ['read'] } };
    return { core, f, controls, service, serviceContext, current, native, tool, execute, intent, keyFile, close };
  } catch (error) { await close(); throw error; }
}

test('SDK12 stock entry proposes, accepts original owner reply and exposes durable status without execution', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.ok, false);
    await x.service.start(x.serviceContext);
    const proposed = await x.execute('ciel_permissions_propose', x.intent);
    assert.equal(proposed.details.status, 'sent');
    assert.equal(proposed.details.execution_ready, false);
    assert.equal(x.controls.sent.length, 1);
    const wrong = turn('approve', 'stock-wrong', 'wrong-prompt');
    await x.f.runner.runReplyDispatch(wrong.event, wrong.context);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    const reply = turn('approve', 'stock-owner-reply', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(reply.event, reply.context)).handled, true);
    const active = await x.core.controller.inspect(x.core.resource.resource_id);
    assert.equal(active.status, 'active');
    const replay = turn('approve', 'stock-owner-reply', 'platform-1');
    await x.f.runner.runReplyDispatch(replay.event, replay.context);
    assert.deepEqual((await x.core.controller.inspect(x.core.resource.resource_id)).grant, active.grant);
    const status = await x.execute('ciel_permissions_status', { resourceIds: [x.core.resource.resource_id] });
    assert.equal(status.details.ok, true);
    assert.equal(status.details.execution_ready, false);
    assert.match(status.details.text, /Permission active/);
    assert.equal((await x.execute('ciel_permissions_propose', { ...x.intent, requestId: 'stock-reuse' })).details.status, 'reused');
    assert.equal(x.controls.sent.length, 1);
  } finally { await x.close(); }
});


test('SDK12 stock entry deny and unrelated ingress never activate permission', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'sent');
    for (const change of [
      input => { input.event.ctx.SenderId = input.event.ctx.SenderE164 = input.event.ctx.From = '+15555550199'; },
      input => { input.event.ctx.OriginatingTo = input.event.originatingTo = '+15555550199'; },
      input => { input.event.ctx.ChatType = 'group'; },
      input => { input.event.ctx.ReplyToId = 'foreign-prompt'; },
    ]) {
      const input = turn('approve', 'stock-invalid-owner', 'platform-1');
      change(input);
      await x.f.runner.runReplyDispatch(input.event, input.context);
      assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    }
    const denied = turn('deny', 'stock-deny', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(denied.event, denied.context)).handled, true);
    assert.match(denied.delivered[0].text, /denied|declined|rejected/i);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    const late = turn('approve', 'stock-after-deny', 'platform-1');
    await x.f.runner.runReplyDispatch(late.event, late.context);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    assert.equal(x.controls.sent.length, 1);
  } finally { await x.close(); }
});

const workerStallCase = 'SDK12 stock entry never resends after the first worker open exceeds the proposal deadline';
test(workerStallCase, { timeout: 30000 }, async () => {
  const preload = fileURLToPath(new URL('./stall-first-worker.mjs', import.meta.url));
  if (!process.execArgv.includes(preload)) {
    // A fresh process keeps this fault out of other cases and starts with a cold SDK.
    const env = { ...process.env };
    delete env.NODE_TEST_CONTEXT;
    const child = spawnSync(process.execPath, [
      '--import', fileURLToPath(new URL('./resolve.mjs', import.meta.url)), '--import', preload,
      '--test', '--test-name-pattern=^' + workerStallCase + '$', fileURLToPath(import.meta.url),
    ], { env, encoding: 'utf8', timeout: 25000, maxBuffer: 2 * 1024 * 1024 });
    assert.equal(child.status, 0, child.stdout + child.stderr);
    assert.ok(child.stdout.includes(workerStallCase));
    assert.match(child.stdout, /pass 1(?:\n|\r)/);
    return;
  }

  const gate = globalThis.__cielWorkerGate;
  const x = await stockEntry();
  const propose = async () => (await x.execute('ciel_permissions_propose', x.intent)).details.status;
  try {
    await x.service.start(x.serviceContext);
    assert.equal(gate.opens, 0);
    assert.equal(await propose(), 'unconfirmed');
    assert.equal(gate.opens, 1);
    assert.equal(gate.opened, false);
    assert.equal(gate.finished, false);
    assert.equal(x.controls.sent.length, 0);
    assert.equal(gate.signal.aborted, true);
    assert.equal(gate.signal.reason.message, 'PERMISSION_OUTCOME_UNKNOWN');
    const original = await x.core.controller.inspectProposal(x.intent.requestId);
    assert.deepEqual(original.deliveries.map(item => [item.state, item.message_id]), [['unknown', null]]);
    assert.equal(await propose(), 'retained');

    gate.release.resolve();
    await gate.settled.promise;
    assert.equal(gate.opened, true);
    assert.equal(await propose(), 'retained');
    await x.service.stop(x.serviceContext);
    await x.core.restart();
    await x.service.start(x.serviceContext);
    assert.equal(await propose(), 'retained');
    assert.equal(gate.calls, 1);
    assert.equal(x.controls.sent.length, 0);
    assert.deepEqual(await x.core.controller.inspectProposal(x.intent.requestId), original);
    assert.equal((await x.core.controller.inspect(x.intent.resourceId)).status, 'not_granted');
  } finally {
    gate.release.resolve();
    await x.close();
  }
});

test('SDK12 stock entry keeps a timed-out first send unknown after a late channel acknowledgement', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  const release = Promise.withResolvers();
  const acknowledged = Promise.withResolvers();
  let sendSignal;
  try {
    await x.service.start(x.serviceContext);
    // The worker must reach the channel within four seconds. Hold only the response past the deadline.
    x.controls.acknowledge = async signal => {
      sendSignal = signal;
      await release.promise;
      return {
        channel: 'whatsapp',
        get messageId() {
          // Wait for the SDK to consume the late acknowledgement before checking replay.
          acknowledged.resolve();
          return 'platform-1';
        },
      };
    };
    const propose = () => x.execute('ciel_permissions_propose', x.intent);
    const result = await propose();
    assert.equal(result.details.status, 'unconfirmed');
    assert.equal(x.controls.sent.length, 1);
    assert.equal(sendSignal.aborted, true);
    assert.equal(sendSignal.reason.message, 'PERMISSION_OUTCOME_UNKNOWN');
    const retained = await x.core.controller.inspectProposal(x.intent.requestId);
    assert.deepEqual(retained.deliveries.map(item => [item.state, item.message_id]), [['unknown', null]]);
    assert.equal((await propose()).details.status, 'retained');
    release.resolve();
    await acknowledged.promise;
    assert.equal((await propose()).details.status, 'retained');
    assert.equal(x.controls.sent.length, 1);
    assert.deepEqual(await x.core.controller.inspectProposal(x.intent.requestId), retained);
    assert.equal((await x.core.controller.inspect(x.intent.resourceId)).status, 'not_granted');
  } finally {
    release.resolve();
    await x.close();
  }
});

test('SDK12 stock entry lost acknowledgement persists unknown and restart never resends', { timeout: 30000 }, async () => {
  const x = await stockEntry({ lose: true });
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'unconfirmed');
    assert.equal(x.controls.sent.length, 1);
    const unknown = await x.core.controller.inspectProposal(x.intent.requestId);
    assert.equal(unknown.deliveries.some(value => value.state === 'sent'), false);
    assert.equal(unknown.deliveries.some(value => value.state === 'unknown'), true);
    await x.service.stop(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_status', { resourceIds: [x.core.resource.resource_id] })).details.ok, false);
    x.controls.lose = false;
    await x.core.restart();
    assert.deepEqual((await x.core.controller.inspectProposal(x.intent.requestId)), unknown);
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'retained');
    assert.equal(x.controls.sent.length, 1);
    const changed = { ...x.intent, scope: { tabs: { kind: 'all' }, actions: ['read', 'literal_write'] } };
    assert.notEqual((await x.execute('ciel_permissions_propose', changed)).details.status, 'sent');
    assert.deepEqual((await x.core.controller.inspectProposal(x.intent.requestId)).proposal, unknown.proposal);
    assert.equal(x.controls.sent.length, 1);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
  } finally { await x.close(); }
});

for (const invalid of ['owner', 'audience', 'retired', 'background', 'provenance', 'unstamped', 'route', 'model-authority', 'nested-unknown']) {
  test(`SDK12 stock entry rejects ${invalid} before Core or channel effects`, { timeout: 30000 }, async () => {
    const x = await stockEntry();
    const original = globalThis.fetch;
    let requests = 0;
    try {
      await x.service.start(x.serviceContext);
      globalThis.fetch = (url, init) => { if (String(url).startsWith(x.core.url)) requests++; return original(url, init); };
      const native = { ...x.native };
      let input = x.intent;
      if (invalid === 'owner') native.senderIsOwner = false;
      if (invalid === 'audience') x.current.audience = false;
      if (invalid === 'retired') x.current.invocation = false;
      if (invalid === 'background') native.backgroundRun = { sourceSessionKey: 'agent:agent:other' };
      if (invalid === 'unstamped') {
        // Use the pinned SDK's origin and route projection. Audience and invocation remain synthetic.
        const { __cielToolInputs } = await import('./node_modules/openclaw/dist/openclaw-plugin-tools-DcNRT_0L.mjs');
        const { context } = __cielToolInputs({ resolvedConfig: x.f.config, options: {
          agentSessionKey: native.sessionKey, workspaceDir: native.workspaceDir,
          agentChannel: 'whatsapp', agentTo: owner, agentAccountId: 'default',
          senderIsOwner: true, requesterSenderId: owner,
        } });
        assert.equal(context.inputProvenance, undefined);
        assert.equal(context.agentId, native.agentId);
        assert.deepEqual(context.deliveryContext, native.deliveryContext);
        native.inputProvenance = context.inputProvenance;
      }
      if (invalid === 'provenance') native.inputProvenance = { kind: 'internal_system' };
      if (invalid === 'route') native.deliveryContext = { ...native.deliveryContext, to: '+15555550199' };
      if (invalid === 'model-authority') input = { ...input, owner, senderIsOwner: true };
      if (invalid === 'nested-unknown') input = { ...input, scope: { ...input.scope, actor: owner } };
      const result = await x.execute('ciel_permissions_propose', input, native);
      assert.equal(result.details.ok, false);
      assert.equal(requests, 0);
      assert.equal(x.controls.sent.length, 0);
    } finally { globalThis.fetch = original; await x.close(); }
  });
}

test('SDK12 stock entry refuses a native key inside another configured agent workspace', { timeout: 30000 }, async () => {
  const x = await stockEntry({ keyInsideOtherWorkspace: true });
  try {
    await seed(x.core);
    await assert.rejects(x.service.start(x.serviceContext), { message: 'PERMISSION_UNSAFE_KEY' });
    assert.equal(x.controls.sent.length, 0);
    const input = turn('approve', 'stock-startup-failed', 'platform-summary');
    assert.equal((await x.f.runner.runReplyDispatch(input.event, input.context)).handled, true);
    assert.match(input.delivered[0].text, /cannot verify/i);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    const result = await x.execute('ciel_permissions_propose', x.intent);
    assert.equal(result.details.ok, false);
  } finally { await x.close(); }
});

for (const drift of ['recipient', 'account', 'channel', 'thread', 'removed']) {
  test(`SDK12 stock entry blocks ${drift} route drift at final channel handoff`, { timeout: 30000 }, async () => {
    const x = await stockEntry();
    try {
      await x.service.start(x.serviceContext);
      let prepared = false;
      x.controls.onPrepare = () => {
        prepared = true;
        if (drift === 'recipient') x.native.deliveryContext.to = '+15555550199';
        if (drift === 'account') x.native.deliveryContext.accountId = 'other';
        if (drift === 'channel') x.native.deliveryContext.channel = 'telegram';
        if (drift === 'thread') x.native.deliveryContext.threadId = 'thread';
        if (drift === 'removed') delete x.native.deliveryContext.to;
      };
      const result = await x.execute('ciel_permissions_propose', x.intent);
      assert.equal(prepared, true);
      assert.equal(x.controls.sent.length, 0);
      assert.equal(result.details.error?.code, 'PERMISSION_OWNER_REQUIRED');
      const retained = await x.core.controller.inspectProposal(x.intent.requestId);
      assert.deepEqual(retained.deliveries.map(item => [item.state, item.message_id]), [['unknown', null]]);
    } finally { await x.close(); }
  });
}

test('SDK12 stock entry refreshes native currentness at the final channel handoff', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    await x.service.start(x.serviceContext);
    x.controls.onPrepare = () => { x.current.invocation = false; };
    const result = await x.execute('ciel_permissions_propose', x.intent);
    assert.equal(result.details.ok === false || result.details.status === 'unconfirmed', true);
    assert.equal(x.controls.sent.length, 0);
    const unknown = await x.core.controller.inspectProposal(x.intent.requestId);
    assert.equal(unknown.deliveries.some(value => value.state === 'unknown'), true);
    assert.equal(unknown.deliveries.some(value => value.state === 'sent'), false);
  } finally { await x.close(); }
});


for (const unsafe of ['mode', 'symlink', 'hardlink', 'malformed', 'oversized', 'parent']) {
  test(`SDK12 stock entry refuses ${unsafe} native key custody`, { timeout: 30000 }, async () => {
    const x = await stockEntry({ prepareFiles: async ({ keyFile, directory, pluginConfig }) => {
      if (unsafe === 'mode') await chmod(keyFile, 0o644);
      if (unsafe === 'symlink') { await rename(keyFile, keyFile + '.original'); await symlink(keyFile + '.original', keyFile); }
      if (unsafe === 'hardlink') await link(keyFile, keyFile + '.alias');
      if (unsafe === 'malformed') await writeFile(keyFile, 'z'.repeat(64));
      if (unsafe === 'oversized') await writeFile(keyFile, '1'.repeat(66));
      if (unsafe === 'parent') {
        const parent = join(directory, 'unsafe-parent');
        await mkdir(parent); await chmod(parent, 0o777);
        const relocated = join(parent, 'native.key');
        await rename(keyFile, relocated); pluginConfig.permissionConversation.keyFile = relocated;
      }
    } });
    try {
      await assert.rejects(x.service.start(x.serviceContext), { message: 'PERMISSION_UNSAFE_KEY' });
      assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.ok, false);
      assert.equal(x.controls.sent.length, 0);
    } finally { await x.close(); }
  });
}

test('SDK12 stock entry default profile keeps permission tools inactive', { timeout: 30000 }, async () => {
  const core = await permissionHttpFixture({ owner });
  try {
    const f = registry(core);
    entry.register(f.api);
    assert.equal(f.registry.tools.some(tool => tool.names.some(name => name.startsWith('ciel_permissions_'))), false);
    assert.equal(f.registry.typedHooks.some(hook => hook.hookName === 'reply_dispatch'), false);
    assert.equal(f.registry.services.some(service => service.id === 'ciel-permission-conversation'), false);
  } finally { await core.close(); }
});

for (const invalid of ['disabled', 'mixed']) {
  test(`SDK12 stock entry rejects ${invalid} permission profile at registration`, { timeout: 30000 }, async () => {
    await assert.rejects(stockEntry({ prepare(_fixture, config) {
      if (invalid === 'disabled') config.permissionConversation.enabled = false;
      if (invalid === 'mixed') config.readOnlyRuntime = true;
    } }), /PERMISSION_CONFIGURATION_REQUIRED|PERMISSION_INCOMPATIBLE_PROFILE/);
  });
}

test('SDK12 stock entry changed configuration consumes owner decision without grant', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'sent');
    x.f.config.commands.ownerAllowFrom.push('+15555550199');
    const input = turn('approve', 'stock-config-changed', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(input.event, input.context)).handled, true);
    assert.equal((await x.core.controller.inspect(x.core.resource.resource_id)).status, 'not_granted');
    assert.equal((await x.execute('ciel_permissions_status', { resourceIds: [x.core.resource.resource_id] })).details.ok, false);
    assert.equal(x.controls.sent.length, 1);
  } finally { await x.close(); }
});


test('SDK12 stock entry accepts fractional host settings outside the permission protocol', { timeout: 30000 }, async () => {
  const x = await stockEntry({ prepare(f) {
    f.config.agents.defaults.models = { 'synthetic/model': { params: { temperature: 0.5 } } };
  } });
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_status', { resourceIds: [x.core.resource.resource_id] })).details.ok, true);
  } finally { await x.close(); }
});

test('SDK12 stock entry restoring changed config cannot revive retired authority', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    await x.service.start(x.serviceContext);
    const retained = x.tool('ciel_permissions_propose');
    const propose = () => retained.execute('synthetic-retired', x.intent, new AbortController().signal);
    x.f.config.commands.ownerAllowFrom.push('+15555550199');
    assert.equal((await propose()).details.ok, false);
    x.f.config.commands.ownerAllowFrom.pop();
    assert.equal((await propose()).details.ok, false);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.ok, false);
    await assert.rejects(x.service.start(x.serviceContext), /PERMISSION_CONFIGURATION_CHANGED/);
    assert.equal(x.controls.sent.length, 0);
  } finally { await x.close(); }
});

test('SDK12 stock entry retained tools cannot regain authority after service restart', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  try {
    const preStart = x.tool('ciel_permissions_status');
    await x.service.start(x.serviceContext);
    const statusInput = { resourceIds: [x.core.resource.resource_id] };
    assert.equal((await preStart.execute('synthetic-prestart', statusInput, new AbortController().signal)).details.ok, false);
    const retained = x.tool('ciel_permissions_status');
    assert.equal((await retained.execute('synthetic-current', statusInput, new AbortController().signal)).details.ok, true);
    await x.service.stop(x.serviceContext);
    await x.service.start(x.serviceContext);
    assert.equal((await retained.execute('synthetic-stale', statusInput, new AbortController().signal)).details.ok, false);
    assert.equal((await x.execute('ciel_permissions_status', statusInput)).details.ok, true);
    assert.equal(x.controls.sent.length, 0);
  } finally { await x.close(); }
});


for (const elapsed of [899, 900]) {
  test(`SDK12 stock entry applies the exact fifteen-minute reply boundary at ${elapsed} seconds`, { timeout: 30000 }, async () => {
    const now = 1800000000;
    const x = await stockEntry({ now });
    try {
      await x.service.start(x.serviceContext);
      assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'sent');
      const snapshot = await x.core.controller.inspectProposal(x.intent.requestId);
      assert.equal(snapshot.proposal.created_at, now);
      assert.equal(snapshot.proposal.expires_at, now + 900);
      await x.core.setTime(now + elapsed);
      const input = turn('approve', `stock-boundary-${elapsed}`, 'platform-1');
      assert.equal((await x.f.runner.runReplyDispatch(input.event, input.context)).handled, true);
      const current = await x.core.controller.inspect(x.core.resource.resource_id);
      assert.equal(current.status, elapsed === 899 ? 'active' : 'not_granted');
      assert.match(input.delivered[0].text, elapsed === 899 ? /Permission active/ : /proposal expired/i);
      assert.equal(x.controls.sent.length, 1);
      await x.core.setTime(now + 901);
      const replay = turn('approve', `stock-boundary-${elapsed}`, 'platform-1');
      await x.f.runner.runReplyDispatch(replay.event, replay.context);
      assert.deepEqual((await x.core.controller.inspect(x.core.resource.resource_id)).grant, current.grant);
      assert.equal(x.controls.sent.length, 1);
    } finally { await x.close(); }
  });
}

test('SDK12 stock entry lost committed Core response replays the original receipt without another effect', { timeout: 30000 }, async () => {
  const x = await stockEntry();
  const original = globalThis.fetch;
  let committedReceipt, replayedReceipt;
  let decisions = 0;
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'sent');
    globalThis.fetch = async (url, init) => {
      const response = await original(url, init);
      if (String(url) === `${x.core.url}/v1/permissions/native` && init?.method === 'POST'
          && JSON.parse(init.body).command.action === 'decide') {
        decisions++;
        const envelope = await response.clone().json();
        assert.equal(envelope.ok, true);
        if (decisions === 1) {
          committedReceipt = envelope.data;
          throw new Error('Synthetic committed response lost');
        }
        replayedReceipt = envelope.data;
      }
      return response;
    };
    const input = turn('approve', 'stock-lost-core-response', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(input.event, input.context)).handled, true);
    assert.equal(decisions, 1);
    assert.match(input.delivered[0].text, /cannot yet confirm the decision outcome/i);
    const committed = await x.core.controller.inspect(x.core.resource.resource_id);
    assert.equal(committed.status, 'active');
    assert.equal(committedReceipt.outcome, 'accepted');
    const replay = turn('approve', 'stock-lost-core-response', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(replay.event, replay.context)).handled, true);
    assert.equal(decisions, 2);
    assert.deepEqual(replayedReceipt, committedReceipt);
    assert.deepEqual((await x.core.controller.inspect(x.core.resource.resource_id)).grant, committed.grant);
    assert.match(replay.delivered[0].text, /Permission active/);
    assert.equal(x.controls.sent.length, 1);
  } finally { globalThis.fetch = original; await x.close(); }
});

test('SDK12 stock entry replays permission after Core process and plugin restart on the same journal', { timeout: 30000 }, async () => {
  const x = await stockEntry({ now: 1800000000 });
  try {
    await x.service.start(x.serviceContext);
    assert.equal((await x.execute('ciel_permissions_propose', x.intent)).details.status, 'sent');
    const input = turn('approve', 'stock-core-restart', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(input.event, input.context)).handled, true);
    const committed = await x.core.controller.inspect(x.core.resource.resource_id);
    const originalProposal = await x.core.controller.inspectProposal(x.intent.requestId);
    const before = await (await fetch(`${x.core.url}/v1/permissions/native/challenge`)).json();
    const originalUrl = x.core.url;
    await x.service.stop(x.serviceContext);
    await x.core.restart();
    assert.equal(x.core.url, originalUrl);
    const after = await (await fetch(`${x.core.url}/v1/permissions/native/challenge`)).json();
    assert.notEqual(after.generation, before.generation);
    assert.deepEqual((await x.core.controller.inspect(x.core.resource.resource_id)).grant, committed.grant);
    assert.deepEqual(await x.core.controller.inspectProposal(x.intent.requestId), originalProposal);
    await x.service.start(x.serviceContext);
    const replay = turn('approve', 'stock-core-restart', 'platform-1');
    assert.equal((await x.f.runner.runReplyDispatch(replay.event, replay.context)).handled, true);
    assert.match(replay.delivered[0].text, /Permission active/);
    assert.deepEqual((await x.core.controller.inspect(x.core.resource.resource_id)).grant, committed.grant);
    assert.equal((await x.execute('ciel_permissions_propose', { ...x.intent, requestId: 'stock-after-core-restart' })).details.status, 'reused');
    assert.equal(x.controls.sent.length, 1);
  } finally { await x.close(); }
});
