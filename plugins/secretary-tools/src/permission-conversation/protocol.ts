import { canonicalDigest } from './digest.js';
import type { OpenClawPluginToolContext } from 'openclaw/plugin-sdk/plugin-entry';

export const MAX_PERMISSION_SUMMARY_BYTES = 4096;

export const permissionActions = [
  'read', 'literal_write', 'formula_write', 'append', 'format', 'create_tab',
  'rename_tab', 'clear', 'delete_rows', 'delete_columns', 'delete_tab',
] as const;
export type PermissionAction = typeof permissionActions[number];
export type PermissionLanguage = 'id' | 'en';
export type OwnerDecision = 'allow' | 'deny';
export type PermissionBinding = { owner: string; agent: string; deployment: string };
export type PermissionRoute = { host: string; channel: string; account: string; conversation: string; private: true };
export type PermissionScope = {
  tabs: { kind: 'all' } | { kind: 'selected'; tabs: Array<{ sheet_id: number; range: string }> };
  actions: PermissionAction[];
};
export type PermissionIntent = { requestId: string; resourceId: string; scope: PermissionScope; renew: boolean; replacePending: boolean };
export type ProposalRequest = {
  request_id: string; resource_id: string; route: PermissionRoute; scope: PermissionScope;
  renew: boolean; replace_pending: boolean;
};
export type PermissionResource = {
  resource_id: string; epoch: number; binding_digest: string;
  definition: { physical_id: string; principal: string; alias: string; display_name: string };
};
export type PermissionProposal = {
  proposal_id: string; timezone: string; resource: PermissionResource; request: ProposalRequest;
  scope_digest: string; proposal_digest: string; created_at: number; expires_at: number;
  expected_head: string | null; requires_reply: boolean;
};
export type PermissionDelivery = {
  delivery_id: string; proposal_id: string; route: PermissionRoute;
  scope_digest: string; proposal_digest: string;
  state: 'sent' | 'unknown' | 'failed'; message_id: string | null;
};
export type PermissionReceipt = {
  receipt_id: string; proposal_id: string; request_digest: string; decision: OwnerDecision;
  outcome: 'accepted' | 'denied' | 'expired' | 'stale' | 'ambiguous';
  grant_id: string | null; committed_at: number;
};
export type PermissionGrant = {
  grant_id: string; resource: PermissionResource; source_receipt_id: string; scope: PermissionScope;
  scope_digest: string; renewed_from: string | null; starts_at: number; expires_at: number;
  calendar_months: 3; timezone: string;
};
export type PermissionInspection = {
  resource: PermissionResource; grant: PermissionGrant | null;
  status: 'active' | 'expired' | 'revoked' | 'not_granted' | 'clock_invalid'; execution_ready: boolean;
};
export type ProposalInspection = {
  proposal: PermissionProposal; state: 'pending' | 'accepted' | 'denied' | 'expired' | 'cancelled';
  deliveries: PermissionDelivery[];
};
export type OwnerReply = {
  route: PermissionRoute; sender: string; message_id: string; reply_to: string | null; text: string;
};

/** This port is native-only. A model tool must never receive it or author its role. */
export interface PermissionController {
  propose(request: ProposalRequest, signal: AbortSignal): Promise<unknown>;
  inspectProposal(proposalId: string, signal: AbortSignal): Promise<unknown>;
  prepareDelivery(proposalId: string, signal: AbortSignal): Promise<unknown>;
  recordDelivery(delivery: PermissionDelivery, signal: AbortSignal): Promise<unknown>;
  decide(reply: OwnerReply, signal: AbortSignal): Promise<unknown>;
  inspect(resourceId: string, signal: AbortSignal): Promise<unknown>;
}

/** Host message custody is synchronous; current owner policy may require worker IO. */
export type PermissionMessageAuthority = {
  kind: 'message'; owner: string; agentId: string;
  assertCurrent(): void;
  revalidateOwner(signal: AbortSignal): Promise<void>;
};
/** Native closures come from trusted host composition, never JSON or model arguments. */
export type PermissionActionContext = {
  binding: PermissionBinding; route: PermissionRoute;
  language: PermissionLanguage; signal: AbortSignal;
} & ({ invocation: OpenClawPluginToolContext<2>; authority?: never }
  | { invocation?: never; authority: PermissionMessageAuthority });
export type PermissionNativeContext = PermissionActionContext & {
  message: { id: string; sender: string; text: string; replyTo: string | null };
};
export type ObservedPermissionSend = { state: 'sent'; messageId: string } | { state: 'unknown' | 'failed' };
/** Capture declines unrelated contexts and retains native custody plus current owner checks. */
export interface PermissionConversationHost {
  capture(event: unknown, context: unknown, signal: AbortSignal): Promise<PermissionNativeContext | undefined>;
  sendSummary(context: PermissionActionContext, text: string, signal: AbortSignal): Promise<unknown>;
}

/** Only an authenticated controller's exact no-proposal error may permit fallthrough. */
export class PermissionControllerError extends Error {
  constructor(readonly code: string) { super('PERMISSION_CONTROLLER_REJECTED'); }
}
export function invalidResponse(): never { throw new Error('PERMISSION_INVALID_RESPONSE'); }
function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}
export function record(value: unknown): Record<string, unknown> {
  if (!isRecord(value)) invalidResponse();
  return value;
}
function trimCoreWhitespace(value: string): string {
  // Rust str::trim uses White_Space; JavaScript trim additionally removes BOM.
  return value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
}
export function text(value: unknown, maximum = 256): string {
  if (typeof value !== 'string' || value.length === 0 || Buffer.byteLength(value) > maximum
      || trimCoreWhitespace(value) !== value || /\p{Cc}/u.test(value)) invalidResponse();
  return value;
}
export function identifier(value: unknown): string {
  const result = text(value, 100);
  if (!/^[A-Za-z0-9_-]+$/u.test(result)) invalidResponse();
  return result;
}
function digest(value: unknown): string {
  const result = text(value, 64);
  if (!/^[a-f0-9]{64}$/u.test(result)) invalidResponse();
  return result;
}
function boolean(value: unknown): boolean {
  if (typeof value !== 'boolean') invalidResponse();
  return value;
}
function integer(value: unknown, minimum: number, maximum = Number.MAX_SAFE_INTEGER): number {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < minimum || value > maximum) invalidResponse();
  return value;
}
function timestamp(value: unknown): number { return integer(value, 1, 8_640_000_000_000); }
function choice<T extends string>(value: unknown, values: readonly T[]): T {
  for (const candidate of values) { if (value === candidate) return candidate; }
  return invalidResponse();
}
export function language(value: unknown): PermissionLanguage { return choice(value, ['id', 'en']); }
export function binding(value: unknown): PermissionBinding {
  const object = record(value);
  return { owner: text(object.owner), agent: text(object.agent), deployment: text(object.deployment) };
}
export function route(value: unknown): PermissionRoute {
  const object = record(value);
  if (object.private !== true) invalidResponse();
  return { host: text(object.host), channel: text(object.channel), account: text(object.account), conversation: text(object.conversation), private: true };
}
function permissionRange(value: unknown): string {
  // Preserve Core's approved bytes; oversized ranges hit the channel display limit.
  if (typeof value === 'string' && Buffer.byteLength(value) > MAX_PERMISSION_SUMMARY_BYTES) {
    throw new Error('PERMISSION_SUMMARY_TOO_LARGE');
  }
  return text(value, MAX_PERMISSION_SUMMARY_BYTES);
}
export function scope(value: unknown): PermissionScope {
  const object = record(value);
  const tabs = record(object.tabs);
  if (!Array.isArray(object.actions) || object.actions.length === 0 || object.actions.length > permissionActions.length) invalidResponse();
  const actions = object.actions.map(item => choice(item, permissionActions));
  if (new Set(actions).size !== actions.length || !actions.includes('read')) invalidResponse();
  actions.sort((left, right) => permissionActions.indexOf(left) - permissionActions.indexOf(right));
  if (tabs.kind === 'all') return { tabs: { kind: 'all' }, actions };
  if (tabs.kind !== 'selected' || !Array.isArray(tabs.tabs) || tabs.tabs.length === 0 || tabs.tabs.length > 64 || actions.includes('create_tab')) invalidResponse();
  const selected = tabs.tabs.map(item => {
    const tab = record(item);
    return { sheet_id: integer(tab.sheet_id, 0, 2_147_483_647), range: permissionRange(tab.range) };
  });
  if (new Set(selected.map(tab => tab.sheet_id)).size !== selected.length) invalidResponse();
  selected.sort((left, right) => left.sheet_id - right.sheet_id);
  return { tabs: { kind: 'selected', tabs: selected }, actions };
}
export function intent(value: unknown): PermissionIntent {
  const object = record(value);
  if (Object.keys(object).some(key => !['requestId', 'resourceId', 'scope', 'renew', 'replacePending'].includes(key))) invalidResponse();
  return {
    requestId: identifier(object.requestId), resourceId: identifier(object.resourceId), scope: scope(object.scope),
    renew: object.renew === undefined ? false : boolean(object.renew),
    replacePending: object.replacePending === undefined ? false : boolean(object.replacePending),
  };
}
function resource(value: unknown): PermissionResource {
  const object = record(value);
  const definition = record(object.definition);
  return {
    resource_id: identifier(object.resource_id), epoch: integer(object.epoch, 0), binding_digest: digest(object.binding_digest),
    definition: {
      physical_id: text(definition.physical_id),
      principal: text(definition.principal),
      alias: identifier(definition.alias),
      display_name: text(definition.display_name, 160),
    },
  };
}
function nullableId(value: unknown): string | null { return value === null ? null : identifier(value); }
export function proposal(value: unknown): PermissionProposal {
  const object = record(value);
  const request = record(object.request);
  const result: PermissionProposal = {
    proposal_id: identifier(object.proposal_id), timezone: text(object.timezone), resource: resource(object.resource),
    request: {
      request_id: identifier(request.request_id),
      resource_id: identifier(request.resource_id),
      route: route(request.route),
      scope: scope(request.scope),
      renew: boolean(request.renew),
      replace_pending: boolean(request.replace_pending),
    },
    scope_digest: digest(object.scope_digest),
    proposal_digest: digest(object.proposal_digest),
    created_at: timestamp(object.created_at),
    expires_at: timestamp(object.expires_at),
    expected_head: nullableId(object.expected_head), requires_reply: boolean(object.requires_reply),
  };
  if (result.proposal_id !== result.request.request_id || result.resource.resource_id !== result.request.resource_id || result.expires_at <= result.created_at) invalidResponse();
  const { proposal_digest: expected, ...sealed } = result;
  if (canonicalDigest({ domain: 'ciel.permission.proposal.v1', proposal: sealed }) !== expected) invalidResponse();
  return result;
}
export function delivery(value: unknown): PermissionDelivery {
  const object = record(value);
  const result: PermissionDelivery = {
    delivery_id: identifier(object.delivery_id),
    proposal_id: identifier(object.proposal_id),
    route: route(object.route),
    scope_digest: digest(object.scope_digest),
    proposal_digest: digest(object.proposal_digest),
    state: choice(object.state, ['sent', 'unknown', 'failed']), message_id: object.message_id === null ? null : text(object.message_id),
  };
  if (result.state === 'sent' && result.message_id === null) invalidResponse();
  return result;
}
export function proposalInspection(value: unknown): ProposalInspection {
  const object = record(value);
  if (!Array.isArray(object.deliveries) || object.deliveries.length > 16) invalidResponse();
  const result: ProposalInspection = {
    proposal: proposal(object.proposal),
    state: choice(object.state, ['pending', 'accepted', 'denied', 'expired', 'cancelled']),
    deliveries: object.deliveries.map(delivery),
  };
  if (result.deliveries.some(item => !sameDeliveryProposal(item, result.proposal))) invalidResponse();
  return result;
}
export function receipt(value: unknown): PermissionReceipt {
  const object = record(value);
  const result: PermissionReceipt = {
    receipt_id: identifier(object.receipt_id), proposal_id: identifier(object.proposal_id), request_digest: digest(object.request_digest),
    decision: choice(object.decision, ['allow', 'deny']), outcome: choice(object.outcome, ['accepted', 'denied', 'expired', 'stale', 'ambiguous']),
    grant_id: nullableId(object.grant_id), committed_at: timestamp(object.committed_at),
  };
  if ((result.outcome === 'accepted') !== (result.grant_id !== null)) invalidResponse();
  return result;
}
function grant(value: unknown): PermissionGrant {
  const object = record(value);
  if (object.calendar_months !== 3) invalidResponse();
  const result: PermissionGrant = {
    grant_id: identifier(object.grant_id), resource: resource(object.resource), source_receipt_id: identifier(object.source_receipt_id),
    scope: scope(object.scope), scope_digest: digest(object.scope_digest), renewed_from: nullableId(object.renewed_from),
    starts_at: timestamp(object.starts_at), expires_at: timestamp(object.expires_at), calendar_months: 3, timezone: text(object.timezone),
  };
  if (result.expires_at <= result.starts_at || result.expires_at - result.starts_at > 93 * 86_400) invalidResponse();
  return result;
}
export function inspection(value: unknown): PermissionInspection {
  const object = record(value);
  const result: PermissionInspection = {
    resource: resource(object.resource),
    grant: object.grant === null ? null : grant(object.grant),
    status: choice(object.status, ['active', 'expired', 'revoked', 'not_granted', 'clock_invalid']),
    execution_ready: boolean(object.execution_ready),
  };
  if (result.status === 'active' && (
    result.grant === null || result.grant.resource.resource_id !== result.resource.resource_id
    || result.grant.resource.epoch !== result.resource.epoch
    || result.grant.resource.binding_digest !== result.resource.binding_digest
  )) invalidResponse();
  return result;
}
export function sameRoute(left: PermissionRoute, right: PermissionRoute): boolean {
  return left.host === right.host && left.channel === right.channel && left.account === right.account
    && left.conversation === right.conversation && left.private === right.private;
}
export function sameDeliveryProposal(item: PermissionDelivery, itemProposal: PermissionProposal): boolean {
  return item.proposal_id === itemProposal.proposal_id && item.proposal_digest === itemProposal.proposal_digest
    && item.scope_digest === itemProposal.scope_digest && sameRoute(item.route, itemProposal.request.route);
}
export function parseOwnerDecision(value: unknown): OwnerDecision | undefined {
  if (typeof value !== 'string' || Buffer.byteLength(value) > 128) return undefined;
  switch (trimCoreWhitespace(value).toLowerCase()) {
    case 'setuju':
    case 'allow':
    case 'approve':
    case 'yes':
      return 'allow';
    case 'tidak':
    case 'deny':
    case 'reject':
    case 'no':
      return 'deny';
    default:
      return undefined;
  }
}
export function decisionText(value: unknown): value is string {
  return parseOwnerDecision(value) !== undefined;
}
