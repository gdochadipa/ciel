import { createHmac, randomUUID, timingSafeEqual } from 'node:crypto';
import { binding, record, PermissionControllerError, type PermissionBinding, type PermissionController } from './protocol.js';

export type PermissionTransportOptions = { coreUrl?: string; key: string };
const MAX_BYTES = 32 * 1024;
const UUID = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/u;
function fail(): never { throw new Error('PERMISSION_TRANSPORT_UNKNOWN'); }
function mac(key: string, ...parts: Array<string | Uint8Array>): string {
  const context = createHmac('sha256', key);
  for (const part of parts) context.update(part);
  return context.digest('hex');
}
function verify(actual: unknown, expected: string): void {
  if (typeof actual !== 'string' || !/^[a-f0-9]{64}$/u.test(actual)
      || !timingSafeEqual(Buffer.from(actual, 'hex'), Buffer.from(expected, 'hex'))) fail();
}
async function read(response: Response): Promise<Uint8Array> {
  if (response.body === null) fail();
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let length = 0;
  try {
    for (let count = 0; count <= MAX_BYTES; count++) {
      const chunk = await reader.read();
      if (chunk.done) return Buffer.concat(chunks, length);
      length += chunk.value.byteLength;
      if (length > MAX_BYTES) fail();
      chunks.push(chunk.value);
    }
    return fail();
  } finally { await reader.cancel(); }
}
function decode(bytes: Uint8Array): Record<string, unknown> {
  const value: unknown = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
  return record(value);
}
/** The captured key belongs only to trusted native composition, never model arguments. */
export function preparePermissionTransport(options: PermissionTransportOptions, configured: PermissionBinding): (revalidate: () => Promise<void>, assertCurrent: () => void) => PermissionController {
  const expected = binding(configured);
  const key = options.key;
  if (typeof key !== 'string' || !/^[a-f0-9]{64}$/u.test(key)) fail();
  let url: URL;
  try { url = new URL(options.coreUrl ?? 'http://127.0.0.1:8787'); }
  catch { return fail(); }
  if (url.protocol !== 'http:' || !['127.0.0.1', '[::1]'].includes(url.hostname)
      || url.pathname !== '/' || url.username !== '' || url.password !== '' || url.search !== '' || url.hash !== '') fail();
  return (revalidate, assertCurrent) => {
    async function request(command: unknown, signal: AbortSignal): Promise<unknown> {
      if (!(signal instanceof AbortSignal)) fail();
      const abort = AbortSignal.any([signal, AbortSignal.timeout(3000)]);
      const check = async (): Promise<void> => {
        abort.throwIfAborted();
        let onAbort: () => void = () => {};
        const interrupted = new Promise<never>((_resolve, reject) => {
          onAbort = () => reject(abort.reason);
          abort.addEventListener('abort', onAbort, { once: true });
        });
        try {
          await Promise.race([Promise.resolve().then(revalidate), interrupted]);
          abort.throwIfAborted();
          assertCurrent();
        } finally { abort.removeEventListener('abort', onAbort); }
      };
      try {
        abort.throwIfAborted();
        await check();
        abort.throwIfAborted();
        assertCurrent();
        const challenge = await fetch(new URL('/v1/permissions/native/challenge', url), { redirect: 'error', signal: abort });
        if (challenge.status !== 200) fail();
        const hello = decode(await read(challenge));
        abort.throwIfAborted();
        await check();
        abort.throwIfAborted();
        assertCurrent();
        if (typeof hello.generation !== 'string' || !UUID.test(hello.generation)) fail();
        verify(hello.proof, mac(key, 'ciel.permission.server.v1\0native\0', hello.generation, '\0', expected.owner, '\0', expected.agent, '\0', expected.deployment));
        const nonce = randomUUID();
        const body = JSON.stringify({ generation: hello.generation, nonce, binding: expected, command });
        if (Buffer.byteLength(body) > MAX_BYTES) fail();
        abort.throwIfAborted();
        await check();
        abort.throwIfAborted();
        assertCurrent();
        const response = await fetch(new URL('/v1/permissions/native', url), {
          method: 'POST', redirect: 'error', signal: abort,
          headers: { 'content-type': 'application/json', 'x-ciel-permission-proof': mac(key, 'ciel.permission.request.v1\0native\0', body) }, body,
        });
        const bytes = await read(response);
        abort.throwIfAborted();
        await check();
        abort.throwIfAborted();
        assertCurrent();
        verify(response.headers.get('x-ciel-permission-proof'), mac(key, 'ciel.permission.response.v1\0native\0', hello.generation, '\0', nonce, '\0', String(response.status), '\0', bytes));
        const result = decode(bytes);
        if (response.status === 200 && result.ok === true) return result.data;
        if (response.status >= 400 && result.ok === false) {
          const error = record(result.error);
          if (typeof error.code === 'string' && /^[a-z_]{1,100}$/u.test(error.code)) {
            if (error.code === 'permission_proposal_not_found' && response.status !== 404) fail();
            throw new PermissionControllerError(error.code);
          }
        }
        return fail();
      } catch (error: unknown) {
        if (error instanceof PermissionControllerError) throw error;
        return fail();
      }
    }
    return {
      propose: (input, signal) => request({ ...input, action: 'propose' }, signal),
      inspectProposal: (id, signal) => request({ action: 'inspect_proposal', proposal_id: id }, signal),
      prepareDelivery: (id, signal) => request({ action: 'prepare_delivery', proposal_id: id }, signal),
      recordDelivery: (input, signal) => request({ ...input, action: 'delivery' }, signal),
      decide: (input, signal) => request({ ...input, action: 'decide' }, signal),
      inspect: (id, signal) => request({ action: 'inspect', resource_id: id }, signal),
    };
  };
}
