import { createHash } from 'node:crypto';

function canonical(value: unknown, depth: number): string {
  if (depth > 16) throw new Error('PERMISSION_INVALID_RESPONSE');
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return JSON.stringify(value);
  if (typeof value === 'number' && Number.isSafeInteger(value)) return JSON.stringify(value);
  if (Array.isArray(value) && value.length <= 128) return `[${value.map(item => canonical(item, depth + 1)).join(',')}]`;
  if (value !== null && typeof value === 'object') {
    const entries = Object.entries(value);
    if (entries.length > 64) throw new Error('PERMISSION_INVALID_RESPONSE');
    entries.sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
    return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonical(item, depth + 1)}`).join(',')}}`;
  }
  throw new Error('PERMISSION_INVALID_RESPONSE');
}

/** Matches Core's sorted serde_json Value encoding; this is integrity, not authentication. */
export function canonicalDigest(value: unknown): string {
  return createHash('sha256').update(canonical(value, 0)).digest('hex');
}
