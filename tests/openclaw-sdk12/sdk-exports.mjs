import * as hooks from './node_modules/openclaw/dist/hooks-4iS1Xxbe.mjs';
export const createHookRunner = Object.values(hooks).find(value => typeof value === 'function' && value.name === 'createHookRunner');
if (typeof createHookRunner !== 'function') throw new Error('Pinned SDK hook factory not found');
import * as runtime from './node_modules/openclaw/dist/runtime-BvoNjTSv.mjs';
export const setActiveRegistry = Object.values(runtime).find(value => typeof value === 'function' && value.name === 'setActivePluginRegistry');
export const clearActiveRegistry = Object.values(runtime).find(value => typeof value === 'function' && value.name === 'clearActivePluginRegistry');
if (typeof setActiveRegistry !== 'function' || typeof clearActiveRegistry !== 'function') throw new Error('Pinned SDK registry lifecycle missing');
