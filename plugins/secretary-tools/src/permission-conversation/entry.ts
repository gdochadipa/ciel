import type { AnyAgentTool, OpenClawPluginApi, OpenClawPluginToolContext } from 'openclaw/plugin-sdk/plugin-entry';
import { Type } from 'typebox';
import { isDeepStrictEqual } from 'node:util';
import { NativePermissionConversation } from './index.js';
import { readPermissionKey } from './key-file.js';
import { SdkPermissionHost } from './sdk-host.js';
import { notice } from './render.js';
import { admitPermissionContext } from './authority.js';
import {
  binding, identifier, intent, language, record, route, sameRoute, text,
  type PermissionActionContext, type PermissionBinding, type PermissionLanguage, type PermissionRoute,
} from './protocol.js';
import { permissionToolDescriptions, permissionToolNames, permissionToolSchemas, type PermissionToolName } from './tool-specs.js';

type Profile = { binding: PermissionBinding; hostId: string; keyFile: string; routes: PermissionRoute[]; language: PermissionLanguage; coreUrl?: string };
type Lifetime = { abort: AbortController; flow?: NativePermissionConversation };
const registrations = new WeakSet<OpenClawPluginApi>();
const incompatibleFlags = [
  'setupOnly', 'setupManagementEnabled', 'readOnlyRuntime', 'workspaceWriteRuntime', 'summaryMemoryEnabled',
  'taskToolsEnabled', 'taskTransportQualified', 'approvalTransportQualified', 'schedulerQualified',
];
function fail(code: string): never { throw new Error(code); }
function exact(value: unknown, allowed: string[]): Record<string, unknown> {
  const object = record(value);
  if (Object.keys(object).some(key => !allowed.includes(key))) fail('PERMISSION_INVALID_INPUT');
  return object;
}
function profile(config: Record<string, unknown>): Profile {
  if (incompatibleFlags.some(key => config[key] !== undefined && config[key] !== false)) fail('PERMISSION_INCOMPATIBLE_PROFILE');
  const value = exact(config.permissionConversation, ['enabled', 'agent', 'deployment', 'hostId', 'keyFile', 'routes', 'language']);
  if (value.enabled !== true || !Array.isArray(value.routes) || value.routes.length === 0 || value.routes.length > 8) fail('PERMISSION_CONFIGURATION_REQUIRED');
  const hostId = identifier(value.hostId);
  const routes = value.routes.map(input => {
    const selected = exact(input, ['channel', 'account', 'conversation']);
    return route({ ...selected, host: hostId, private: true });
  });
  if (routes.some((selected, index) => routes.slice(0, index).some(other => sameRoute(other, selected)))) fail('PERMISSION_CONFIGURATION_REQUIRED');
  if (config.coreUrl !== undefined && typeof config.coreUrl !== 'string') fail('PERMISSION_CONFIGURATION_REQUIRED');
  return { binding: binding({ owner: config.owner, agent: identifier(value.agent), deployment: identifier(value.deployment) }),
    hostId, keyFile: text(value.keyFile, 4096), routes, language: language(value.language), coreUrl: config.coreUrl };
}
async function workspaceRoots(api: OpenClawPluginApi, workspace: string | undefined): Promise<string[]> {
  if (workspace === undefined) fail('PERMISSION_WORKSPACE_REQUIRED');
  // Resolve entries, legacy lists and derived defaults through the pinned host API.
  const { listAgentIds, resolveAgentWorkspaceDir } = await import('openclaw/plugin-sdk/agent-runtime');
  const config = api.runtime.config.current();
  const ids: unknown = Reflect.apply(listAgentIds, undefined, [config]);
  if (!Array.isArray(ids) || ids.length === 0 || ids.length > 64) fail('PERMISSION_CONFIGURATION_REQUIRED');
  const roots = ids.map(id => text(Reflect.apply(resolveAgentWorkspaceDir, undefined, [config, identifier(id)]), 4096));
  return [...new Set([workspace, ...roots])];
}

function validateToolInput(name: PermissionToolName, input: unknown): Record<string, unknown> {
  if (name === 'ciel_permissions_status') {
    const args = exact(input, ['resourceIds']);
    if (!Array.isArray(args.resourceIds) || args.resourceIds.length > 8) fail('PERMISSION_INVALID_INPUT');
    const ids = args.resourceIds.map(identifier);
    if (new Set(ids).size !== ids.length) fail('PERMISSION_INVALID_INPUT');
    return { resourceIds: ids };
  }
  const selected = intent(input);
  const args = record(input);
  const scope = exact(args.scope, ['tabs', 'actions']);
  const tabs = exact(scope.tabs, ['kind', 'tabs']);
  if (tabs.kind === 'all' && tabs.tabs !== undefined) fail('PERMISSION_INVALID_INPUT');
  if (tabs.kind === 'selected' && Array.isArray(tabs.tabs)) for (const tab of tabs.tabs) exact(tab, ['sheet_id', 'range']);
  return selected;
}

/** Register synchronously; host service startup owns key custody and sender initialization. */
export function registerPermissionEntry(api: OpenClawPluginApi): void {
  if (registrations.has(api)) fail('PERMISSION_ALREADY_REGISTERED');
  const selected = profile(api.pluginConfig ?? {});
  // Host settings can include fractional numbers outside the Core digest format.
  const initialConfig = structuredClone(api.runtime.config.current());
  let retired = false;
  let lifetime: Lifetime | undefined;
  const check = (): void => {
    if (!retired) {
      try {
        if (isDeepStrictEqual(api.runtime.config.current(), initialConfig)) return;
      } catch {
        // Loss of currentness requires fresh registration, even if settings revert.
      }
      retired = true;
      lifetime?.abort.abort();
    }
    fail('PERMISSION_CONFIGURATION_CHANGED');
  };
  const host = new SdkPermissionHost(api, selected.hostId, { routes: selected.routes, language: selected.language, assertCurrent: check }, selected.binding);
  const currentFlow = (): { flow: NativePermissionConversation; abort: AbortController } => {
    check();
    if (lifetime?.flow === undefined || lifetime.abort.signal.aborted) fail('PERMISSION_NOT_READY');
    return { flow: lifetime.flow, abort: lifetime.abort };
  };
  const nativeAction = (context: OpenClawPluginToolContext<2>, signal: AbortSignal): PermissionActionContext => {
    const active = currentFlow();
    const delivery = context.deliveryContext;
    const candidate = route({ host: selected.hostId, private: true, channel: delivery?.channel, account: delivery?.accountId, conversation: delivery?.to });
    const assertCurrent = (): void => {
      check();
      active.abort.signal.throwIfAborted();
      signal.throwIfAborted();
      context.assertInvocationCurrent();
      context.assertMemoryAudienceCurrent?.();
      const currentRoute = context.deliveryContext;
      if (lifetime?.flow !== active.flow || context.senderIsOwner !== true || context.requesterSenderId !== selected.binding.owner
          || context.agentId !== selected.binding.agent || context.memoryAudience?.kind !== 'owner-private'
          || context.memoryAudience.agentId !== selected.binding.agent || typeof context.assertMemoryAudienceCurrent !== 'function'
          || record(Reflect.get(context, 'inputProvenance')).kind !== 'external_user' || Reflect.get(context, 'backgroundRun') !== undefined
          || currentRoute?.channel !== candidate.channel || currentRoute.accountId !== candidate.account
          || currentRoute.to !== candidate.conversation || currentRoute.threadId !== undefined
          || !selected.routes.some(value => sameRoute(value, candidate))) fail('PERMISSION_OWNER_REQUIRED');
    };
    assertCurrent();
    // Tool intent has no inbound message ID. Only reply_dispatch may capture an owner decision.
    return { binding: selected.binding, route: candidate, language: selected.language, signal: AbortSignal.any([signal, active.abort.signal]),
      invocation: { ...context, get senderIsOwner() { return context.senderIsOwner; }, assertInvocationCurrent: assertCurrent } };
  };
  function tool(name: PermissionToolName, context: OpenClawPluginToolContext<2>): AnyAgentTool {
    const createdLifetime = lifetime;
    return { name, label: name, description: permissionToolDescriptions[name], parameters: Type.Unsafe(permissionToolSchemas[name]),
      async execute(_callId, input, signal) {
        try {
          if (signal === undefined) fail('PERMISSION_NATIVE_AUTHORITY_REQUIRED');
          if (createdLifetime === undefined || lifetime !== createdLifetime) fail('PERMISSION_NOT_READY');
          const native = nativeAction(context, signal);
          const args = validateToolInput(name, input);
          const { flow } = currentFlow();
          const value = name === 'ciel_permissions_propose' ? await flow.propose(native, args) : { text: await flow.menu(native, args.resourceIds) };
          native.invocation?.assertInvocationCurrent();
          const details = { ok: true, ...value, execution_ready: false };
          return { content: [{ type: 'text', text: JSON.stringify(details) }], details };
        } catch (error: unknown) {
          const code = error instanceof Error && /^PERMISSION_[A-Z_]+$/u.test(error.message) ? error.message : 'PERMISSION_UNAVAILABLE';
          const details = { ok: false, error: { code }, execution_ready: false };
          return { content: [{ type: 'text', text: JSON.stringify(details) }], details };
        }
      },
    };
  }
  for (const name of permissionToolNames) api.registerTool({ contextVersion: 2,
    create: context => context.agentId === selected.binding.agent ? tool(name, context) : null,
  }, { name });
  api.on('reply_dispatch', async (event, context) => {
    const active = lifetime;
    const flow = active?.flow;
    if (active !== undefined && flow !== undefined && !active.abort.signal.aborted && context.abortSignal instanceof AbortSignal) {
      return host.dispatch(flow, event, { ...context, abortSignal: AbortSignal.any([context.abortSignal, active.abort.signal]) });
    }
    // A startup failure is not consent and must not turn an owner reply into model approval.
    return host.dispatch({ async handle(event, context) {
      const signal = new AbortController().signal;
      const native = await host.capture(event, context, signal);
      if (native === undefined) return { handled: false };
      await admitPermissionContext(native, selected.binding, selected.hostId, signal);
      return { handled: true, text: notice('unavailable', selected.language) };
    } }, event, context);
  }, { registrationId: 'ciel-native-permission-conversation', priority: 1000, timeoutMs: 6000 });
  api.registerService({ id: 'ciel-permission-conversation', async start(context) {
    check();
    if (lifetime !== undefined && !lifetime.abort.signal.aborted) fail('PERMISSION_ALREADY_STARTED');
    const starting: Lifetime = { abort: new AbortController() };
    lifetime = starting;
    try {
      const key = await readPermissionKey(selected.keyFile, await workspaceRoots(api, context.workspaceDir));
      check();
      starting.abort.signal.throwIfAborted();
      await host.initializeSender();
      check();
      starting.abort.signal.throwIfAborted();
      starting.flow = new NativePermissionConversation({ binding: selected.binding, hostId: selected.hostId,
        transport: { coreUrl: selected.coreUrl, key }, host });
    } catch (error: unknown) { starting.abort.abort(); throw error; }
  }, stop() { lifetime?.abort.abort(); lifetime = undefined; } });
  registrations.add(api);
}
