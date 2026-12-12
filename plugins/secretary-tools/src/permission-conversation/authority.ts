import { bindNativeInvocation } from '../native-authority.js';
import { binding, language, route, text, type PermissionBinding, type PermissionNativeContext } from './protocol.js';

export type AdmittedPermissionContext = { context: PermissionNativeContext; check(): void; signal: AbortSignal };
export function admitPermissionContext(
  input: PermissionNativeContext, expected: PermissionBinding, hostId: string, operationSignal: AbortSignal,
): AdmittedPermissionContext {
  if (!(input.signal instanceof AbortSignal)) throw new Error('PERMISSION_NATIVE_AUTHORITY_REQUIRED');
  const native = bindNativeInvocation(input.invocation, input.signal);
  const capturedBinding = binding(input.binding);
  const capturedRoute = route(input.route);
  const signal = AbortSignal.any([input.signal, operationSignal]);
  const message = {
    id: text(input.message.id), sender: text(input.message.sender), text: input.message.text,
    replyTo: input.message.replyTo === null ? null : text(input.message.replyTo),
  };
  if (typeof message.text !== 'string' || Buffer.byteLength(message.text) > 8192) throw new Error('PERMISSION_NATIVE_AUTHORITY_REQUIRED');
  const captured: PermissionNativeContext = { invocation: native, binding: capturedBinding, route: capturedRoute, message, language: language(input.language), signal };
  const check = (): void => {
    signal.throwIfAborted();
    native.assertInvocationCurrent();
    if (native.senderIsOwner !== true || native.requesterSenderId !== expected.owner || native.agentId !== expected.agent
        || message.sender !== expected.owner || capturedBinding.owner !== expected.owner || capturedBinding.agent !== expected.agent
        || capturedBinding.deployment !== expected.deployment || capturedRoute.host !== hostId) {
      throw new Error('PERMISSION_OWNER_REQUIRED');
    }
  };
  check();
  return { context: captured, check, signal };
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
