import { registerHooks } from 'node:module';
import { realpathSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { join } from 'node:path';

// Loaded only in the isolated worker-stall test process. Delay the SDK's first
// state worker open and observe completion without replacing the sender or Core.
const sdk = realpathSync(fileURLToPath(new URL('./node_modules/openclaw/dist/', import.meta.url)));
const worker = pathToFileURL(join(sdk, 'openclaw-state-worker-store-B12I27tj.mjs')).href;
const outbound = pathToFileURL(join(sdk, 'channel-outbound-B9FQxl54.mjs')).href;
globalThis.__cielWorkerGate = {
  opens: 0, opened: false, calls: 0, signal: undefined, finished: false,
  release: Promise.withResolvers(), settled: Promise.withResolvers(),
};

registerHooks({
  load(url, context, nextLoad) {
    const result = nextLoad(url, context);
    if (url !== worker && url !== outbound) return result;
    const source = Buffer.from(result.source).toString();
    const anchor = url === worker
      ? 'const i=await getOpenClawStateWorkerOwner().open(e,n);'
      : 'return await(await loadChannelMessageRuntimeModule()).sendDurableMessageBatchCore(omitDeprecatedMirror(e))';
    if (source.split(anchor).length !== 2) throw new Error('Pinned SDK worker-stall fixture anchor drifted');
    const instrumented = url === worker
      ? `if (++globalThis.__cielWorkerGate.opens === 1) await globalThis.__cielWorkerGate.release.promise;
         ${anchor}
         globalThis.__cielWorkerGate.opened = true;`
      : `const gate = globalThis.__cielWorkerGate;
         gate.calls++;
         gate.signal = e.signal;
         try { ${anchor} } finally { gate.finished = true; gate.settled.resolve(); }`;
    return { ...result, source: source.replace(anchor, instrumented) };
  },
});
