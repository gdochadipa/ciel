import type { OpenClawPluginApi } from 'openclaw/plugin-sdk/plugin-entry';
import { randomUUID } from 'node:crypto';
import { SdkPermissionHost, type SdkPermissionHostOptions } from './sdk-host.js';
import { preparePermissionTransport, type PermissionTransportOptions } from './client.js';
import { canonicalDigest } from './digest.js';
import { admitPermissionAction, admitPermissionContext, withPermissionDeadline, type AdmittedPermissionAction, type AdmittedPermissionContext } from './authority.js';
import {
  binding, decisionText, delivery, identifier, inspection, intent, invalidResponse, proposal,
  proposalInspection, parseOwnerDecision, receipt, record, sameDeliveryProposal, sameRoute, text, PermissionControllerError,
  type ObservedPermissionSend, type OwnerReply, type PermissionBinding, type PermissionController,
  type PermissionConversationHost, type PermissionActionContext, type PermissionNativeContext, type PermissionProposal,
  type PermissionReceipt, type PermissionInspection, type PermissionResource, type PermissionScope, type ProposalRequest, type PermissionLanguage,
} from './protocol.js';
import { notice, renderInspection, renderMenu, renderProposal, renderReceipt } from './render.js';

type PermissionConnection = { controller: PermissionController; transport?: never }
  | { controller?: never; transport: PermissionTransportOptions };
type NativePermissionBase = { binding: PermissionBinding; hostId: string } & PermissionConnection;
export type NativePermissionOptions = NativePermissionBase & { host: PermissionConversationHost };
type SdkNativePermissionOptions = NativePermissionBase & { host?: never; sdk12: SdkPermissionHostOptions };
export type NativePermissionReply = { handled: false } | { handled: true; text: string };
export type NativePermissionProposal = { status: 'reused'; resourceId: string; text: string } | { status: 'sent' | 'retained' | 'unconfirmed'; proposalId: string; text: string };
type AdmittedAction = AdmittedPermissionAction & { controller: PermissionController };
type AdmittedConversation = AdmittedPermissionContext & { controller: PermissionController };
type InflightDecision = { digest: string; result: Promise<NativePermissionReply> };
const MAX_INFLIGHT_DECISIONS = 64;
const MAX_MENU_RESOURCES = 8;

function rawCandidate(event: unknown): string | undefined {
  if (event === null || typeof event !== 'object' || !('content' in event)) return undefined;
  return decisionText(event.content) ? event.content : undefined;
}
function scopeDigest(expected: PermissionBinding, resource: PermissionResource, scope: PermissionScope): string {
  return canonicalDigest({ domain: 'ciel.permission.scope.v1', binding: expected,
    physical_id: resource.definition.physical_id, principal: resource.definition.principal,
    epoch: resource.epoch, scope, rules_version: 1,
  });
}
function requireProposal(request: ProposalRequest, response: unknown, expected: PermissionBinding): PermissionProposal {
  const result = proposal(response);
  if (result.proposal_id !== request.request_id || result.resource.resource_id !== request.resource_id
      || !sameRoute(result.request.route, request.route) || canonicalDigest(result.request.scope) !== canonicalDigest(request.scope)
      || result.request.renew !== request.renew || result.request.replace_pending !== request.replace_pending) invalidResponse();
  const resourceDigest = canonicalDigest({ domain: 'ciel.permission.resource.v1', request: {
    binding: expected, physical_id: result.resource.definition.physical_id, principal: result.resource.definition.principal,
  } });
  if (result.resource.binding_digest !== resourceDigest || result.scope_digest !== scopeDigest(expected, result.resource, result.request.scope)) invalidResponse();
  return result;
}
function observed(input: unknown): ObservedPermissionSend {
  const value = record(input);
  if (value.state === 'sent') return { state: 'sent', messageId: text(value.messageId) };
  if (value.state === 'failed' || value.state === 'unknown') return { state: value.state };
  return invalidResponse();
}

/** Native composition owns authority and credentials; model arguments carry intent only. */
export class NativePermissionConversation {
  private readonly expected: PermissionBinding;
  private readonly hostId: string;
  private readonly controllerFor: (revalidate: () => Promise<void>, assertCurrent: () => void) => PermissionController;
  private readonly host: PermissionConversationHost;
  private readonly inflight = new Map<string, InflightDecision>();

  constructor(options: NativePermissionOptions) {
    this.expected = binding(options.binding);
    this.hostId = text(options.hostId);
    if (options.transport !== undefined) {
      if (options.controller !== undefined) throw new Error('PERMISSION_CONFIGURATION_MISMATCH');
      this.controllerFor = preparePermissionTransport(options.transport, this.expected);
    } else {
      const controller = options.controller;
      this.controllerFor = () => controller;
    }
    this.host = options.host;
  }

  private async admit(native: PermissionNativeContext, signal: AbortSignal): Promise<AdmittedConversation> {
    const admitted = await admitPermissionContext(native, this.expected, this.hostId, signal);
    return { ...admitted, controller: this.controllerFor(admitted.check, admitted.assertCurrent) };
  }

  private async admitAction(native: PermissionActionContext, signal: AbortSignal): Promise<AdmittedAction> {
    const admitted = await admitPermissionAction(native, this.expected, this.hostId, signal);
    return { ...admitted, controller: this.controllerFor(admitted.check, admitted.assertCurrent) };
  }

  /** Persist a send claim before host IO; retries inspect it instead of resending. */
  async propose(native: PermissionActionContext, input: unknown): Promise<NativePermissionProposal> {
    let prepared: { request: ProposalRequest; language: PermissionLanguage } | undefined;
    try {
      return await withPermissionDeadline(async signal => {
        const admitted = await this.admitAction(native, signal);
        const selected = intent(input);
        const request: ProposalRequest = {
          request_id: selected.requestId, resource_id: selected.resourceId, route: admitted.context.route,
          scope: selected.scope, renew: selected.renew, replace_pending: selected.replacePending,
        };
        prepared = { request, language: admitted.context.language };
        return this.proposeAdmitted(admitted, request);
      });
    } catch (error: unknown) {
      if (prepared === undefined) throw error;
      const kind = error instanceof Error && error.message === 'PERMISSION_SUMMARY_TOO_LARGE' ? 'too_large' : 'unknown_delivery';
      return { status: 'unconfirmed', proposalId: prepared.request.request_id, text: notice(kind, prepared.language) };
    }
  }

  private async proposeAdmitted(admitted: AdmittedAction, request: ProposalRequest): Promise<NativePermissionProposal> {
    await admitted.check();
    admitted.assertCurrent();
    const existing = inspection(await admitted.controller.inspect(request.resource_id, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    if (existing.resource.resource_id !== request.resource_id) invalidResponse();
    if (!request.renew && !request.replace_pending && existing.status === 'active' && existing.grant !== null
        && existing.grant.scope_digest === scopeDigest(this.expected, existing.resource, request.scope)
        && canonicalDigest(existing.grant.scope) === canonicalDigest(request.scope)) {
      return { status: 'reused', resourceId: request.resource_id, text: renderInspection(existing, admitted.context.language) };
    }
    const proposed = requireProposal(request, await admitted.controller.propose(request, admitted.signal), this.expected);
    await admitted.check();
    admitted.assertCurrent();
    const summary = renderProposal(proposed, admitted.context.language);
    const claim = record(await admitted.controller.prepareDelivery(proposed.proposal_id, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    if (claim.claimed === false) return { status: 'retained', proposalId: proposed.proposal_id, text: notice('retained', admitted.context.language) };
    if (claim.claimed !== true) invalidResponse();
    const prepared = delivery(claim.delivery);
    if (!sameDeliveryProposal(prepared, proposed) || prepared.state !== 'unknown' || prepared.message_id !== null) invalidResponse();
    const sent = observed(await this.host.sendSummary(admitted.context, summary, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    await this.saveObservedSend(admitted, proposed, sent);
    await admitted.check();
    admitted.assertCurrent();
    return {
      status: sent.state === 'sent' ? 'sent' : 'unconfirmed', proposalId: proposed.proposal_id,
      text: sent.state === 'sent' ? summary : notice('unknown_delivery', admitted.context.language),
    };
  }

  private async saveObservedSend(admitted: AdmittedAction, proposed: PermissionProposal, sent: ObservedPermissionSend): Promise<void> {
    await admitted.check();
    admitted.assertCurrent();
    const record = {
      delivery_id: `observed-${randomUUID()}`, proposal_id: proposed.proposal_id, route: proposed.request.route,
      scope_digest: proposed.scope_digest, proposal_digest: proposed.proposal_digest,
      state: sent.state, message_id: sent.state === 'sent' ? sent.messageId : null,
    };
    const acknowledged = delivery(await admitted.controller.recordDelivery(record, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    if (canonicalDigest(acknowledged) !== canonicalDigest(record)) invalidResponse();
  }

  /** The host captures original inbound text/identity; unrelated chat is declined. */
  async handle(event: unknown, context: unknown): Promise<NativePermissionReply> {
    const candidate = rawCandidate(event);
    if (candidate === undefined) return { handled: false };
    let replyLanguage: 'id' | 'en' = 'en';
    let submitted = false;
    try {
      return await withPermissionDeadline(async signal => {
        const native = await this.host.capture(event, context, signal);
        signal.throwIfAborted();
        if (native === undefined) return { handled: false };
        const admitted = await this.admit(native, signal);
        replyLanguage = admitted.context.language;
        if (admitted.context.message.text !== candidate) throw new Error('PERMISSION_MESSAGE_MISMATCH');
        const reply: OwnerReply = {
          route: admitted.context.route, sender: admitted.context.message.sender,
          message_id: admitted.context.message.id, reply_to: admitted.context.message.replyTo, text: candidate,
        };
        const key = canonicalDigest([this.expected, reply.route, reply.message_id]);
        const digest = canonicalDigest(reply);
        const existing = this.inflight.get(key);
        if (existing !== undefined) {
          if (existing.digest !== digest) return { handled: true, text: notice('unavailable', replyLanguage) };
          submitted = true;
          const result = await existing.result;
          await admitted.check();
          admitted.assertCurrent();
          return result;
        }
        if (this.inflight.size >= MAX_INFLIGHT_DECISIONS) return { handled: true, text: notice('busy', replyLanguage) };
        const result = this.decide(admitted, reply, () => { submitted = true; });
        this.inflight.set(key, { digest, result });
        try { return await result; }
        finally { this.inflight.delete(key); }
      });
    } catch {
      return { handled: true, text: notice(submitted ? 'checking' : 'unavailable', replyLanguage) };
    }
  }

  private async decide(admitted: AdmittedConversation, reply: OwnerReply, markSubmitted: () => void): Promise<NativePermissionReply> {
    let decided: PermissionReceipt;
    try {
      await admitted.check();
      admitted.assertCurrent();
      markSubmitted();
      decided = receipt(await admitted.controller.decide(reply, admitted.signal));
      await admitted.check();
      admitted.assertCurrent();
      const expectedDecision = parseOwnerDecision(reply.text);
      if (decided.request_digest !== canonicalDigest({ domain: 'ciel.permission.reply.v1', request: reply }) || decided.decision !== expectedDecision) invalidResponse();
    } catch (error: unknown) {
      await admitted.check();
      admitted.assertCurrent();
      if (error instanceof PermissionControllerError && error.code === 'permission_proposal_not_found' && reply.reply_to === null) return { handled: false };
      throw error;
    }
    const snapshot = proposalInspection(await admitted.controller.inspectProposal(decided.proposal_id, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    if (snapshot.proposal.proposal_id !== decided.proposal_id || !sameRoute(snapshot.proposal.request.route, admitted.context.route)) invalidResponse();
    const current = inspection(await admitted.controller.inspect(snapshot.proposal.resource.resource_id, admitted.signal));
    await admitted.check();
    admitted.assertCurrent();
    if (current.resource.resource_id !== snapshot.proposal.resource.resource_id) invalidResponse();
    if (decided.outcome === 'accepted' && current.grant?.grant_id === decided.grant_id
        && (current.grant.scope_digest !== snapshot.proposal.scope_digest || current.grant.source_receipt_id !== decided.receipt_id)) invalidResponse();
    return { handled: true, text: renderReceipt(decided, current, admitted.context.language) };
  }

  /** Read a bounded selection; this menu never grants, revokes or renews permission. */
  async menu(native: PermissionActionContext, resourceIds: unknown): Promise<string> {
    return withPermissionDeadline(async signal => {
      const admitted = await this.admitAction(native, signal);
      if (!Array.isArray(resourceIds) || resourceIds.length > MAX_MENU_RESOURCES) invalidResponse();
      const ids = resourceIds.map(identifier);
      if (new Set(ids).size !== ids.length) invalidResponse();
      const values: PermissionInspection[] = [];
      for (const id of ids) {
        await admitted.check();
        admitted.assertCurrent();
        const value = inspection(await admitted.controller.inspect(id, admitted.signal));
        await admitted.check();
        admitted.assertCurrent();
        if (value.resource.resource_id !== id) invalidResponse();
        values.push(value);
      }
      return renderMenu(values, admitted.context.language);
    });
  }

}

const registrations = new WeakSet<OpenClawPluginApi>();
/** The caller supplies qualified ingress/delivery; SDK callback fields alone do not. */
export function registerNativePermissionConversation(api: OpenClawPluginApi, options: NativePermissionOptions): NativePermissionConversation;
export function registerNativePermissionConversation(api: OpenClawPluginApi, options: SdkNativePermissionOptions): Promise<NativePermissionConversation>;
export function registerNativePermissionConversation(api: OpenClawPluginApi, options: NativePermissionOptions | SdkNativePermissionOptions): NativePermissionConversation | Promise<NativePermissionConversation> {
  if (registrations.has(api)) throw new Error('PERMISSION_ALREADY_REGISTERED');
  if (api.id !== 'secretary-tools' || api.pluginConfig?.owner !== options.binding.owner) throw new Error('PERMISSION_CONFIGURATION_MISMATCH');
  if ('sdk12' in options && options.host !== undefined) throw new Error('PERMISSION_CONFIGURATION_MISMATCH');
  const sdkHost = 'sdk12' in options ? new SdkPermissionHost(api, options.hostId, options.sdk12, options.binding) : undefined;
  const host = sdkHost ?? options.host;
  if (host === undefined) throw new Error('PERMISSION_CONFIGURATION_MISMATCH');
  const conversation = new NativePermissionConversation({ ...options, host });
  if (sdkHost !== undefined) {
    registrations.add(api);
    return sdkHost.initializeSender().then(() => {
      api.on('reply_dispatch', (event, context) => sdkHost.dispatch(conversation, event, context), { registrationId: 'ciel-native-permission-conversation', priority: 1000, timeoutMs: 6000 });
      return conversation;
    });
  }
  api.on('before_dispatch', (event, context) => conversation.handle(event, context), { registrationId: 'ciel-native-permission-conversation', priority: 1000, timeoutMs: 6000 });
  registrations.add(api);
  return conversation;
}
export type { PermissionBinding, PermissionController, PermissionConversationHost, PermissionNativeContext, PermissionScope, ObservedPermissionSend, PermissionMessageAuthority } from './protocol.js';
