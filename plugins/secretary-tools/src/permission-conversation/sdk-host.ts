import { createHash } from 'node:crypto';
import type { OpenClawPluginApi } from 'openclaw/plugin-sdk/plugin-entry';
import * as outbound from 'openclaw/plugin-sdk/channel-outbound';
import { resolveAgentIdFromSessionKey } from 'openclaw/plugin-sdk/routing';
import { admitPermissionAction } from './authority.js';
import {
  binding, record, route, sameRoute, text, decisionText, MAX_PERMISSION_SUMMARY_BYTES,
  type PermissionBinding, type PermissionConversationHost, type PermissionLanguage,
  type PermissionActionContext, type PermissionNativeContext, type PermissionRoute,
} from './protocol.js';
import type { NativePermissionConversation, NativePermissionReply } from './index.js';

export type SdkPermissionHostOptions = {
  routes: PermissionRoute[];
  language: PermissionLanguage;
  assertCurrent?: () => void;
};
type NativeFrame = {
  sdk: Record<string, unknown>; input: Record<string, unknown>;
  route: PermissionRoute; sessionKey: string; body: string; messageId: string; replyTo: string | null;
  signal: AbortSignal; deadline: AbortController; policyStamp?: string; retired: boolean; assertCurrent(): void; adopt(): Promise<void>; active: boolean;
};
const MAX_FRAMES = 64;
class UnrelatedOwner extends Error {}
function unavailable(): never { throw new Error('PERMISSION_HOST_UNAVAILABLE'); }
function field(...values: unknown[]): string {
  const present = values.filter(value => value !== undefined);
  if (present.length === 0) unavailable();
  const captured = text(present[0]);
  if (present.some(value => value !== captured)) unavailable();
  return captured;
}
function functionField(source: object, name: string): (...args: unknown[]) => unknown {
  const value: unknown = Reflect.get(source, name);
  if (typeof value !== 'function') unavailable();
  return (...args: unknown[]): unknown => Reflect.apply(value, source, args);
}
export class SdkPermissionHost implements PermissionConversationHost {
  private readonly expected: PermissionBinding;
  private readonly routes: PermissionRoute[];
  private readonly language: PermissionLanguage;
  private readonly frames = new WeakMap<object, NativeFrame>();
  private inflight = 0;
  private readonly assertConfigurationCurrent: () => void;
  private readonly sendBatch: (...args: unknown[]) => unknown;

  constructor(private readonly api: OpenClawPluginApi, private readonly hostId: string, options: SdkPermissionHostOptions, expected: PermissionBinding) {
    if (api.runtime.version !== '2026.12.3') throw new Error('PERMISSION_HOST_UNSUPPORTED');
    this.assertConfigurationCurrent = options.assertCurrent ?? (() => {});
    this.sendBatch = functionField(outbound, 'sendDurableMessageBatch');
    this.expected = binding(expected);
    if (!Array.isArray(options.routes) || options.routes.length === 0 || options.routes.length > 8
        || !['id', 'en'].includes(options.language)) unavailable();
    this.routes = options.routes.map(route);
    this.language = options.language;
    if (this.routes.some(value => value.host !== hostId)
        || this.routes.some((value, index) => this.routes.slice(0, index).some(other => sameRoute(other, value)))) unavailable();
  }

  async initializeSender(): Promise<void> {
    const selected = this.routes[0];
    if (selected === undefined) unavailable();
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_resolve, reject) => {
      timer = setTimeout(() => {
        const error = new Error('PERMISSION_HOST_STARTUP_TIMEOUT');
        abort.abort(error);
        reject(error);
      }, 15000);
    });
    try {
      // Public SDK context construction loads its sender runtime without calling context.send.
      await Promise.race([Promise.resolve(functionField(outbound, 'withDurableMessageSendContext')({
        cfg: this.config(), channel: selected.channel, to: selected.conversation,
        accountId: selected.account, payloads: [], durability: 'best_effort', signal: abort.signal,
      }, async () => {})), expired]);
      abort.signal.throwIfAborted();
      this.config();
    } finally {
      clearTimeout(timer);
      abort.abort();
    }
  }

  private config(): unknown {
    this.assertConfigurationCurrent();
    const cfg = this.api.runtime.config.current();
    const plugins = record(record(cfg).plugins);
    const entry = record(record(plugins.entries)['secretary-tools']);
    if (plugins.enabled === false || entry.enabled === false || record(entry.config).owner !== this.expected.owner
        || (Array.isArray(plugins.allow) && !plugins.allow.includes('secretary-tools'))
        || (Array.isArray(plugins.deny) && plugins.deny.includes('secretary-tools'))) unavailable();
    return cfg;
  }

  private async owner(frame: NativeFrame, signal: AbortSignal): Promise<void> {
    signal.throwIfAborted();
    frame.assertCurrent();
    // SDK authorization requires Node APIs absent in legacy Bun verification; load it only here.
    const ownerPolicy = await import('openclaw/plugin-sdk/command-auth-native');
    signal.throwIfAborted();
    frame.assertCurrent();
    // Fixed admitted-owner symbols and OwnerAllowFrom snapshots must not bypass fresh policy.
    const ctx = frame.input;
    const cfg = this.config();
    const stamp = this.policyStamp(cfg);
    const authorized = record(await functionField(ownerPolicy, 'resolveCommandAuthorizationAsync')({ ctx, cfg, commandAuthorized: false }));
    signal.throwIfAborted();
    frame.assertCurrent();
    if (typeof authorized.senderIsOwner !== 'boolean') unavailable();
    if (authorized.senderIsOwner === false) throw new UnrelatedOwner();
    if (typeof authorized.senderId !== 'string' || typeof authorized.providerId !== 'string') unavailable();
    if (authorized.senderId !== this.expected.owner) throw new UnrelatedOwner();
    if (authorized.providerId !== frame.route.channel) unavailable();
    if (stamp !== this.policyStamp(this.config())) { frame.retired = true; unavailable(); }
    frame.policyStamp = stamp;
    frame.assertCurrent();
  }

  private policyStamp(config: unknown): string {
    // A private invalidation fence, never an authorization token or a logged config digest.
    return createHash('sha256').update(JSON.stringify(config)).digest('hex');
  }

  private frame(event: unknown, context: unknown): NativeFrame {
    const incoming = record(event);
    const sdk = record(context);
    const input = record(incoming.ctx);
    const turn = record(input.CommandTurn);
    if (sdk.dispatchKind !== 'agent' || incoming.sendPolicy !== 'allow' || input.ChatType !== 'direct'
        || turn.kind !== 'normal' || turn.source !== 'message'
        || (incoming.originatingChatType !== undefined && incoming.originatingChatType !== 'direct')) unavailable();
    const sessionKey = field(incoming.sessionKey, input.SessionKey);
    if (resolveAgentIdFromSessionKey(sessionKey) !== this.expected.agent) unavailable();
    const selected = route({ host: this.hostId, private: true,
      channel: field(incoming.originatingChannel, input.OriginatingChannel, input.Provider),
      account: field(incoming.originatingAccountId, input.OriginatingAccountId, input.AccountId),
      conversation: field(incoming.originatingTo, input.OriginatingTo),
    });
    if (!this.routes.some(value => sameRoute(value, selected))) unavailable();
    if (!(sdk.abortSignal instanceof AbortSignal)) unavailable();
    const custody = record(sdk.turnAdoption);
    const assertCustody = functionField(custody, 'assertCurrent');
    const adopt = functionField(custody, 'adopt');
    const deadline = new AbortController();
    const signal = AbortSignal.any([sdk.abortSignal, deadline.signal]);
    const body = input.RawBody;
    if (typeof body !== 'string' || Buffer.byteLength(body) > 8192) unavailable();
    const frame: NativeFrame = {
      sdk, input: Object.freeze(Object.fromEntries(['Provider', 'Surface', 'OriginatingChannel', 'AccountId', 'ChatType',
        'SenderId', 'SenderE164', 'From', 'To'].filter(key => input[key] !== undefined).map(key => [key, input[key]]))),
      route: selected, sessionKey, body,
      messageId: text(input.MessageSid), replyTo: input.ReplyToId === undefined ? null : text(input.ReplyToId),
      signal, deadline, active: true, retired: false,
      assertCurrent: () => {
        signal.throwIfAborted();
        if (!frame.active || frame.retired) unavailable();
        assertCustody();
        if (frame.policyStamp !== undefined && frame.policyStamp !== this.policyStamp(this.config())) {
          frame.retired = true;
          unavailable();
        }
      },
      adopt: async () => { await adopt(); },
    };
    frame.assertCurrent();
    return frame;
  }

  async capture(event: unknown, context: unknown, signal: AbortSignal): Promise<PermissionNativeContext | undefined> {
    if (context === null || typeof context !== 'object') return undefined;
    const frame = this.frames.get(context);
    if (frame === undefined || record(event).content !== frame.body) return undefined;
    try { await this.owner(frame, signal); }
    catch (error: unknown) { if (error instanceof UnrelatedOwner) return undefined; throw error; }
    frame.assertCurrent();
    await frame.adopt();
    frame.assertCurrent();
    return {
      binding: this.expected, route: frame.route, language: this.language,
      message: { id: frame.messageId, sender: this.expected.owner, text: frame.body, replyTo: frame.replyTo },
      signal: AbortSignal.any([frame.signal, signal]),
      authority: {
        kind: 'message', owner: this.expected.owner, agentId: this.expected.agent,
        assertCurrent: frame.assertCurrent, revalidateOwner: current => this.owner(frame, current),
      },
    };
  }

  async sendSummary(context: PermissionActionContext, summary: string, signal: AbortSignal): Promise<unknown> {
    if (Buffer.byteLength(summary) > MAX_PERMISSION_SUMMARY_BYTES || !this.routes.some(value => sameRoute(value, context.route))) unavailable();
    const admitted = await admitPermissionAction(context, this.expected, this.hostId, signal);
    await admitted.check();
    admitted.assertCurrent();
    // These SDK12.3 producer guards are version-pinned; recovery belongs to Ciel, not SDK resend.
    const result = record(await this.sendBatch({
      cfg: this.config(), channel: context.route.channel, to: context.route.conversation,
      accountId: context.route.account, payloads: [{ text: summary }], signal: admitted.signal,
      deliveryRetryOwner: 'caller', onDeliveryAttempt: admitted.check,
      onPlatformSendDispatch: admitted.check, assertDirectAdapterHandoff: admitted.assertCurrent,
    }));
    await admitted.check();
    admitted.assertCurrent();
    if (result.status !== 'sent' || !Array.isArray(result.results) || result.results.length === 0 || result.results.length > 64) return { state: 'unknown' };
    const results = result.results.map(record);
    if (results.some(value => value.channel !== context.route.channel || value.outcome === 'not_sent')) return { state: 'unknown' };
    const messageIds = results.map(value => text(value.messageId));
    const last = messageIds.at(-1);
    if (last === undefined) return { state: 'unknown' };
    return { state: 'sent', messageId: last };
  }

  private async deliverReply(frame: NativeFrame, result: NativePermissionReply): Promise<SdkDispatchResult | undefined> {
    if (!result.handled) return undefined;
    let queuedFinal = false;
    try {
      await this.owner(frame, frame.signal);
      frame.assertCurrent();
      const dispatcher = record(frame.sdk.dispatcher);
      functionField(dispatcher, 'appendBeforeDeliver')(async (payload: unknown): Promise<unknown> => {
        await this.owner(frame, frame.signal);
        frame.assertCurrent();
        return payload;
      });
      queuedFinal = functionField(dispatcher, 'sendFinalReply')({ text: result.text }) === true;
      await functionField(dispatcher, 'waitForIdle')();
      frame.assertCurrent();
    } catch { queuedFinal = false; }
    return handled(queuedFinal);
  }

  private finishDispatch(frame: NativeFrame): void {
    // Host bookkeeping failure must not reopen an already consumed owner decision.
    for (const [method, argument] of [['recordProcessed', 'completed'], ['markIdle', 'ciel-permission']]) {
      try { functionField(frame.sdk, method)(argument); }
      catch { this.api.logger.warn('Ciel permission host bookkeeping failed'); }
    }
  }

  async dispatch(conversation: Pick<NativePermissionConversation, 'handle'>, event: unknown, context: unknown): Promise<SdkDispatchResult | undefined> {
    let frame: NativeFrame;
    try {
      if (!decisionText(record(record(event).ctx).RawBody)) return undefined;
      frame = this.frame(event, context);
    } catch { return undefined; }
    if (this.inflight >= MAX_FRAMES) {
      frame.active = false;
      frame.deadline.abort();
      this.finishDispatch(frame);
      return handled(false);
    }
    const token = {};
    this.frames.set(token, frame);
    this.inflight++;
    const work = conversation.handle({ content: frame.body }, token)
      .then(result => this.deliverReply(frame, result))
      .catch(() => handled(false))
      .finally(() => { this.inflight--; });
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<SdkDispatchResult>(resolve => {
      timer = setTimeout(() => { frame.deadline.abort(); resolve(handled(false)); }, 5000);
    });
    try {
      const result = await Promise.race([work, timeout]);
      if (result?.handled === true) this.finishDispatch(frame);
      return result;
    }
    finally {
      clearTimeout(timer);
      frame.active = false;
      frame.deadline.abort();
      this.frames.delete(token);
    }
  }
}

type SdkDispatchResult = { handled: true; queuedFinal: boolean; counts: { tool: number; block: number; final: number } };
function handled(queuedFinal: boolean): SdkDispatchResult {
  return { handled: true, queuedFinal, counts: { tool: 0, block: 0, final: queuedFinal ? 1 : 0 } };
}
