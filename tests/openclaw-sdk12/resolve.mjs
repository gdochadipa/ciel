import { registerHooks } from 'node:module';
import { mkdtempSync, rmSync, readFileSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
const sdk = realpathSync(fileURLToPath(new URL('./node_modules/openclaw/', import.meta.url)));
const pkg = JSON.parse(readFileSync(join(sdk, 'package.json'), 'utf8'));
if (pkg.version !== '2026.12.3') throw new Error('Exact SDK12 fixture required');
const state = mkdtempSync(join(tmpdir(), 'ciel-sdk12-host-'));
process.env.OPENCLAW_STATE_DIR = state;
process.env.OPENCLAW_CONFIG_PATH = join(state, 'config.json');
process.on('exit', () => rmSync(state, { recursive: true, force: true }));
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier.startsWith('openclaw/plugin-sdk/')) {
      return nextResolve(pathToFileURL(join(sdk, 'dist/plugin-sdk', specifier.slice('openclaw/plugin-sdk/'.length) + '.js')).href, context);
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    const result = nextLoad(url, context);
    if (url === pathToFileURL(join(sdk, 'dist/loader-runtime-load-Bx6UTjpr.mjs')).href) {
      const source = typeof result.source === 'string' ? result.source : Buffer.from(result.source).toString();
      if (source.split('function createPluginRegistry(').length !== 2) throw new Error('SDK factory anchor drifted');
      return { ...result, source: source + '\nexport { createPluginRegistry as __cielTestRegistry };\n' };
    }
    if (url === pathToFileURL(join(sdk, 'dist/openclaw-plugin-tools-DcNRT_0L.mjs')).href) {
      const source = typeof result.source === 'string' ? result.source : Buffer.from(result.source).toString();
      if (source.split('function resolveOpenClawPluginToolInputs(').length !== 2) throw new Error('SDK tool context anchor drifted');
      return { ...result, source: source + '\nexport { resolveOpenClawPluginToolInputs as __cielToolInputs };\n' };
    }
    if (process.env.CIEL_SDK12_DELAY_COLD_START === '1'
        && url === pathToFileURL(join(sdk, 'dist/channel-outbound-B9FQxl54.mjs')).href) {
      const source = typeof result.source === 'string' ? result.source : Buffer.from(result.source).toString();
      const anchor = 'createLazyRuntimeModule(()=>import(`./runtime-ChyN-d2A.mjs`))';
      if (source.split(anchor).length !== 2) throw new Error('SDK cold-load anchor drifted');
      return { ...result, source: source.replace(anchor,
        'createLazyRuntimeModule(async()=>{await new Promise(resolve=>setTimeout(resolve,4500));return import(`./runtime-ChyN-d2A.mjs`)})') };
    }
    return result;
  },
});
