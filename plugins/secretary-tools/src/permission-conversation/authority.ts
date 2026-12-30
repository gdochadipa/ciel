import { bindNativeInvocation } from '../native-authority.js';
import { binding, language, route, text, type PermissionBinding, type PermissionActionContext, type PermissionNativeContext } from './protocol.js';

export type AdmittedPermissionAction = {
  context: PermissionActionContext; assertCurrent(): void; check(): Promise<void>; signal: AbortSignal;
};
function nativeRequired(): never { throw new Error('PERMISSION_NATIVE_AUTHORITY_REQUIRED'); }
export async function admitPermissionAction(
  input: PermissionActionContext, expected: PermissionBinding, hostId: string, operationSignal: AbortSignal,
): Promise<AdmittedPermissionAction> {
  if (!(input.signal instanceof AbortSignal)) nativeRequired();
  if (input.invocation !== undefined && input.authority !== undefined) nativeRequired();
  const capturedBinding = binding(input.binding);
  const capturedRoute = route(input.route);
  const signal = AbortSignal.any([input.signal, operationSignal]);
  const common = { binding: capturedBinding, route: capturedRoute, language: language(input.language), signal };
  let captured: PermissionActionContext;
  if (input.invocation !== undefined) {
    captured = { ...common, invocation: bindNativeInvocation(input.invocation, input.signal) };
  } else {
    const authority = input.authority;
    if (authority === undefined || authority.kind !== 'message' || typeof authority.assertCurrent !== 'function'
        || typeof authority.revalidateOwner !== 'function') nativeRequired();
    captured = { ...common, authority: {
      kind: 'message', owner: text(authority.owner), agentId: text(authority.agentId),
      assertCurrent: authority.assertCurrent.bind(authority), revalidateOwner: authority.revalidateOwner.bind(authority),
    } };
  }
  const assertCurrent = (): void => {
    signal.throwIfAborted();
    let owner: string | undefined;
    let agent: string | undefined;
    if (captured.invocation !== undefined) {
      captured.invocation.assertInvocationCurrent();
      if (captured.invocation.senderIsOwner !== true) throw new Error('PERMISSION_OWNER_REQUIRED');
      owner = captured.invocation.requesterSenderId;
      agent = captured.invocation.agentId;
    } else {
      captured.authority.assertCurrent();
      owner = captured.authority.owner;
      agent = captured.authority.agentId;
    }
    if (owner !== expected.owner || agent !== expected.agent
        || capturedBinding.owner !== expected.owner || capturedBinding.agent !== expected.agent
        || capturedBinding.deployment !== expected.deployment || capturedRoute.host !== hostId) {
      throw new Error('PERMISSION_OWNER_REQUIRED');
    }
  };
  const check = async (): Promise<void> => {
    assertCurrent();
    if (captured.authority !== undefined) await captured.authority.revalidateOwner(signal);
    assertCurrent();
  };
  await check();
  return { context: captured, check, assertCurrent, signal };
}

export type AdmittedPermissionContext = Omit<AdmittedPermissionAction, 'context'> & { context: PermissionNativeContext };
/** Replies require original inbound identity; proposal tools never invent one. */
export async function admitPermissionContext(
  input: PermissionNativeContext, expected: PermissionBinding, hostId: string, signal: AbortSignal,
): Promise<AdmittedPermissionContext> {
  const message = {
    id: text(input.message.id), sender: text(input.message.sender), text: input.message.text,
    replyTo: input.message.replyTo === null ? null : text(input.message.replyTo),
  };
  if (message.sender !== expected.owner || typeof message.text !== 'string' || Buffer.byteLength(message.text) > 8192) nativeRequired();
  const admitted = await admitPermissionAction(input, expected, hostId, signal);
  return { ...admitted, context: { ...admitted.context, message } };
}

/** The SDK hook timeout is longer than this deadline, so unknown work is consumed first. */
export async function withPermissionDeadline<T>(run: (signal: AbortSignal) => Promise<T>): Promise<T> {
  const abort = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const expired = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => {
      const error = new Error('PERMISSION_OUTCOME_UNKNOWN');
      abort.abort(error);
      reject(error);
    }, 4000);
  });
  try { return await Promise.race([run(abort.signal), expired]); }
  finally { clearTimeout(timer); }
}
