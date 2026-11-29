// Actual pinned SDK and built entry. No service or provider is contacted here.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import entry from '../dist/index.js';
import {getToolPluginMetadata} from 'openclaw/plugin-sdk/tool-plugin';
import {acceptanceHooks} from '../../../scripts/acceptance-hooks.mjs';

test('setup profile exposes only three v2 factories for the selected agent',async()=>{
 const names=['ciel_setup_status','ciel_setup_preview','ciel_setup_apply'];
 assert.equal(getToolPluginMetadata(entry).tools.length,36);
 const hooks=acceptanceHooks(),tools=new Map(),handlers=new Map();
 const pluginConfig={owner:'owner',setupOnly:true,setupAgentId:'selected',setupKeyFile:'/not-read'};
 const api={pluginConfig,on(name,handler){hooks.on(name,handler);handlers.set(name,handler);},registerTool(factory,options){tools.set(options.name,factory);},get runtime(){throw Error('Registration accessed runtime');}};
 entry.register(api);
 assert.deepEqual([...tools.keys()],names);
 assert.deepEqual(hooks.names().sort(),['before_reset','before_tool_call','session_end']);
 for(const factory of tools.values()){
  assert.equal(factory.contextVersion,2);
  assert.equal(factory.create({agentId:'other'}),null);
 }
 const context={agentId:'selected',sessionKey:'private-owner',sessionId:'incarnation',requesterSenderId:'owner',senderIsOwner:true,assertInvocationCurrent(){}};
 const tool=tools.get('ciel_setup_status').create(context);
 assert.equal((await tool.execute('test',{},new AbortController().signal)).details.error.code,'SETUP_CURRENT_CONFIG_REQUIRED');
 await handlers.get('before_reset')({},context);
 assert.equal((await tool.execute('test',{},new AbortController().signal)).details.error.code,'INVOCATION_EXPIRED');
 assert.deepEqual(await hooks.beforeToolCall({toolName:'docs_apply',params:{}},{}),{block:true,blockReason:'Setup profile forbids source, memory, task and reminder operations'});
});

test('setup requires unchanged current configuration and the exact private approval route',async()=>{
 const hooks=acceptanceHooks(),tools=new Map();
 const pluginConfig={owner:'owner',setupOnly:true,setupAgentId:'selected',setupKeyFile:'/not-read'};
 const config={plugins:{entries:{'secretary-tools':{enabled:true,config:pluginConfig}}},approvals:{plugin:{enabled:true,mode:'targets',agentFilter:['selected'],targets:[{channel:'whatsapp',to:'owner'}]}}};
 entry.register({pluginConfig,on:hooks.on,registerTool(factory,options){tools.set(options.name,factory);}});
 const context={agentId:'selected',workspaceDir:'/private/synthetic-workspace',sessionKey:'private-owner',sessionId:'incarnation',requesterSenderId:'owner',senderIsOwner:true,getRuntimeConfig(){return config;},assertInvocationCurrent(){}};
 const tool=tools.get('ciel_setup_status').create(context),signal=new AbortController().signal;
 assert.equal((await tool.execute('test',{},signal)).details.error.code,'SETUP_UNSAFE_KEY');
 config.approvals.plugin.targets.push({channel:'whatsapp',to:'someone-else'});
 assert.equal((await tool.execute('test',{},signal)).details.error.code,'SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
 config.approvals.plugin.targets.pop();config.plugins.entries['secretary-tools'].config={...pluginConfig,owner:'someone-else'};
 assert.equal((await tool.execute('test',{},signal)).details.error.code,'SETUP_CONFIGURATION_CHANGED');
});

test('managed readonly profile retains business factories and scopes setup to the owner agent',async()=>{
 const tools=new Map(),hooks=acceptanceHooks();
 const pluginConfig={owner:'owner',readOnlyRuntime:true,setupManagementEnabled:true,setupAgentId:'selected',setupChannel:'telegram',setupKeyFile:'/not-read'};
 const config={plugins:{entries:{'secretary-tools':{enabled:true,config:pluginConfig}}},approvals:{plugin:{enabled:true,mode:'targets',agentFilter:['selected'],targets:[{channel:'telegram',to:'owner'}]}}};
 entry.register({pluginConfig,on:hooks.on,registerTool(factory,options){tools.set(options.name,factory);}});
 assert.equal(tools.size,36);
 assert.equal(tools.get('ciel_setup_status').create({agentId:'other'}),null);
 const context={agentId:'selected',workspaceDir:'/private/synthetic-workspace',sessionKey:'private-owner',sessionId:'incarnation',requesterSenderId:'owner',senderIsOwner:true,getRuntimeConfig(){return config;},assertInvocationCurrent(){}};
 const tool=tools.get('ciel_setup_status').create(context);
 assert.equal((await tool.execute('test',{},new AbortController().signal)).details.error.code,'SETUP_UNSAFE_KEY');
 config.approvals.plugin.targets[0].channel='whatsapp';
 assert.equal((await tool.execute('test',{},new AbortController().signal)).details.error.code,'SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
});
