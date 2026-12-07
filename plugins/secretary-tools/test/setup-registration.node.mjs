// Actual pinned SDK and built entry. No service or provider is contacted here.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import entry from '../dist/index.js';
import {getToolPluginMetadata} from 'openclaw/plugin-sdk/tool-plugin';
import {acceptanceHooks} from '../../../scripts/acceptance-hooks.mjs';
import {createHmac,randomUUID} from 'node:crypto';
import {mkdtemp,realpath,mkdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';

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

async function connectionFixture(activation,permissions,rebuild=false,ready=false) {
 const writeMode=activation?.startsWith('write_')===true;
 const grid=activation?.startsWith('grid_')===true;
 const namedGrid=activation==='grid_long_names';
 const activationTarget=grid?{kind:'spreadsheet',alias:namedGrid?'personal_finance':'budget',view:namedGrid?'transaksi':'overview'}:{kind:'document',alias:'notes'};
 const directory=await realpath(await mkdtemp(join(tmpdir(),'ciel-sdk-source-check-')));
 const workspace=join(directory,'workspace'),keyFile=join(directory,'setup.key');
 await mkdir(workspace,{mode:0o700});
 const key='2'.repeat(64);await writeFile(keyFile,key+'\n',{mode:0o600});
 const proof=(...parts)=>{const h=createHmac('sha256',key);for(const part of parts)h.update(part);return h.digest('hex');};
 const checkId=randomUUID(),generation=randomUUID(),events=[],hooks=acceptanceHooks(),tools=new Map();
 const pluginConfig={owner:'owner',readOnlyRuntime:!writeMode,...(writeMode?{workspaceWriteRuntime:true}:{}),...(ready?{taskToolsEnabled:true,taskTransportQualified:true,approvalTransportQualified:true}:{}),setupManagementEnabled:true,setupAgentId:'selected',setupChannel:'telegram',setupKeyFile:keyFile};
 const config={plugins:{entries:{'secretary-tools':{enabled:true,config:pluginConfig}}},approvals:{plugin:{enabled:true,mode:'targets',agentFilter:['selected'],targets:[{channel:'telegram',to:'owner'}]}}};
 const context={agentId:'selected',workspaceDir:workspace,sessionKey:'private-owner',sessionId:'incarnation',...(rebuild?{runId:'synthetic-run'}:{}),requesterSenderId:'owner',senderIsOwner:true,getRuntimeConfig(){return config;},assertInvocationCurrent(){}};
 entry.register({pluginConfig,runtime:{gateway:{}},on:hooks.on,registerTool(factory,options){tools.set(options.name,factory.create(context));if(rebuild)tools.set(options.name,factory.create(context));}});
 const abort=new AbortController(),originalFetch=globalThis.fetch;
 const savedTokens={core:process.env.SECRETARY_CORE_TOKEN,approval:process.env.SECRETARY_APPROVAL_TOKEN};
 if(ready){process.env.SECRETARY_CORE_TOKEN='synthetic-business';process.env.SECRETARY_APPROVAL_TOKEN='synthetic-native';}
 const taskId=randomUUID(),reservation=randomUUID(),readText='{"ok":true,"data":{"value":1e+20,"text":"é🙂"}}';
 const before={check_id:checkId,target:{resource:{kind:'document',alias:'notes'},physical_id:'synthetic-doc',definition:'a'.repeat(64)},checked_at:Math.floor(Date.now()/1000),read_test:'passed',write_test:'not_checked',source_fingerprint:'b'.repeat(64),error_code:null,owner_confirmation:'pending',confirmation_operation_id:null};
 let preview,stop=false,approve,started;
 const acknowledgement=new Promise(resolve=>{approve=resolve;});
 const decisionStarted=new Promise(resolve=>{started=resolve;});
 globalThis.fetch=async(input,init)=>{
  const url=new URL(String(input));assert.equal(url.origin,'http://127.0.0.1:8787');
  if(url.pathname.startsWith('/v1/read-budget/')||url.pathname==='/v1/tools/sheets_list'){
   events.push(url.pathname);assert.equal(new Headers(init.headers).get('authorization'),'Bearer synthetic-business');
   if(url.pathname==='/v1/read-budget/reserve')return Response.json(stop?{grant:null,model_text:''}:{grant:{id:reservation,rows:10,output_bytes:4096}});
   assert.equal(url.pathname,'/v1/tools/sheets_list');assert.equal(new Headers(init.headers).get('x-ciel-read-reservation'),reservation);
   return Response.json({result:JSON.parse(readText),model_text:readText},{headers:{'content-type':'application/vnd.ciel.read-budget+json','x-ciel-budgeted-result':'v1'}});
  }
  if(url.pathname==='/v1/write-tasks/native'){
   events.push(url.pathname);assert.equal(new Headers(init.headers).get('authorization'),'Bearer synthetic-native');
   const input=JSON.parse(init.body);assert.equal(input.action,'review');assert.equal(input.task_id,taskId);assert.equal(input.context.agent_id,'selected');
   return Response.json({ok:true,owner:'owner',data:{task_id:taskId,scope_digest:'d'.repeat(64),grant_revision:0,phase:'proposed',requires_confirmation:true}});
  }
  if(url.pathname.endsWith('/challenge'))return Response.json({generation,proof:proof('ciel.setup.server.v1\0',generation,'\0','owner','\0','selected')});
  assert.equal(url.pathname,'/v1/setup');assert.equal(typeof init.body,'string');
  assert.equal(new Headers(init.headers).get('x-ciel-setup-proof'),proof('ciel.setup.request.v1\0',init.body));
  const frame=JSON.parse(init.body),command=frame.command;events.push(command.action);
  let data;
  if(command.action==='check_access'){
   assert.deepEqual(command.resource,{kind:'document',alias:'notes'});
   const result=stop?{ok:false,error:{code:'read_task_required',retryable:false}}:{ok:true,data:before};
   data={result,model_text:stop?'':JSON.stringify(result),...(stop?{budget_stop:true}:{})};
  }else if(command.action==='preview_confirmation'){
   assert.equal(command.check_id,checkId);
   preview={resource_kind:'registry',action:'confirm_source_check',operation_id:command.operation_id,preview_digest:'c'.repeat(64),state:'previewed',expires_at:new Date(Date.now()+60000).toISOString(),before,after:{...before,owner_confirmation:'confirmed',confirmation_operation_id:command.operation_id}};
   data=preview;
  }else if(['preview_write_activation','preview_write_probe','preview_write_confirmation'].includes(command.action)){
   assert(writeMode);const target={resource:{kind:'document',alias:'notes'},tab_id:'t.0',sheet_id:null,write_area:null,physical_id:'synthetic-doc',definition:'a'.repeat(64),family:'docs_replace'};
   const activationId='11111111-1111-4111-8111-111111111111',probeId='22222222-2222-4222-8222-222222222222';
   preview={resource_kind:'registry',action:command.action==='preview_write_activation'?'request_write_activation':'confirm_write_check',operation_id:command.operation_id,preview_digest:'c'.repeat(64),state:'previewed',expires_at:new Date(Date.now()+60000).toISOString(),fields:{target,probe_id:probeId,activation_id:activationId}};
   if(command.action==='preview_write_activation'){assert.deepEqual(command.resource,target.resource);preview.before=null;preview.after={target,activate_after_success:true};}
   else if(command.action==='preview_write_confirmation'){assert.equal(command.probe_id,probeId);preview.before={probe_id:probeId,target,write_activation:'awaiting_confirmation'};preview.after={...preview.before,write_activation:'active'};}
   else{assert.equal(command.activation_id,activationId);assert.equal(command.change.operation_id,command.operation_id);preview={...preview,resource_kind:'google_docs',action:'replace_text',document:'notes',tab_id:'t.0',record_id:'synthetic-doc',fields:command.change.fields,before:{text:'Disposable\n'},after:{text:'Verified\n'},write_probe:{target,activation_id:activationId,operation_id:command.operation_id,confirmation_id:null}};}
   data=preview;
  }else if(command.action==='preview_activation'){
   assert.deepEqual(command.resources,[activationTarget]);
   const view={name:activationTarget.view??'overview',sheet_id:0,title:namedGrid?'Transaksi':'Data',kind:activation==='grid_structured'?'structured_tasks':'grid',range:namedGrid?'A1:G1100':'A1:D20',headers:{},merges:[],formulas:{},...(activation==='grid_write'?{writable_range:'A2:A2'}:{}),...(activation==='grid_schema'?{write_schema:{fields:{}}}:{})};
   const after=grid?{version:'v1',documents:[],spreadsheets:[{alias:activationTarget.alias,id:'x'.repeat(44),readable:true,create_tabs:activation==='grid_tabs',views:[view]}]}:{version:'v1',spreadsheets:[],documents:[{alias:'notes',id:'synthetic-doc',readable:true,writable:activation==='legacy_writable'}]};
   preview={resource_kind:'registry',action:'request_source_activation',operation_id:command.operation_id,preview_digest:'c'.repeat(64),state:'previewed',expires_at:new Date(Date.now()+60000).toISOString(),before:null,after};
   if(activation!=='legacy_readonly')preview.saved_permissions=permissions===undefined?[{...activationTarget,view:activationTarget.view??null,permission:'read_write'}]:permissions;
   data=preview;
  }else if(command.action==='status')data=preview;
  else if(command.action==='decide'){
   assert.equal(command.preview_digest,preview.preview_digest);started();await acknowledgement;
   data={...preview,state:command.decision==='approve'?'approved':'rejected'};
  }else if(command.action==='apply')data={...preview,state:'applied',...(activation?{activation_requested:true}:{check_confirmed:true})};
  else throw Error('Unexpected synthetic command');
  const body=JSON.stringify({ok:true,data});
  return new Response(body,{headers:{'x-ciel-setup-proof':proof('ciel.setup.response.v1\0',frame.nonce,'\0','200','\0',body)}});
 };
 return {checkId,activationTarget,events,hooks,context,config,taskId,readText,signal:abort.signal,approve,decisionStarted,stop(){stop=true;},run(name,input){return tools.get(name).execute('synthetic',input,abort.signal);},async close(){globalThis.fetch=originalFetch;if(ready){for(const [key,value] of [['SECRETARY_CORE_TOKEN',savedTokens.core],['SECRETARY_APPROVAL_TOKEN',savedTokens.approval]]){if(value===undefined)delete process.env[key];else process.env[key]=value;}}await rm(directory,{recursive:true,force:true});}};
}

test('built SDK ready workspace composes setup approval and qualified native tasks',async()=>{
 const f=await connectionFixture('write_activation',undefined,false,true);
 try{
  const result=await f.run('ciel_setup_preview',{activate_write:{kind:'document',alias:'notes',tab_id:'t.0'}});
  assert.equal(result.details.ok,true,JSON.stringify(result.details));
  const params={operation_id:result.details.data.operation_id};
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert(hook.requireApproval,JSON.stringify(hook));
  const resolution=hook.requireApproval.onResolution('allow-once'),applying=f.run('ciel_setup_apply',params);
  await f.decisionStarted;assert(!f.events.includes('apply'));f.approve();await resolution;
  assert.equal((await applying).details.data.state,'applied');
  const inspected=await f.run('tasks_inspect',{task_id:f.taskId});
  assert.equal(inspected.details.ok,true,JSON.stringify(inspected.details));
  assert.equal(inspected.details.data.task_id,f.taskId);
  assert.deepEqual(f.events,['preview_write_activation','status','decide','apply','/v1/write-tasks/native']);
 }finally{await f.close();}
});

test('built SDK ready workspace retains exact budgeted reads and silent exhaustion',async()=>{
 const f=await connectionFixture('write_activation',undefined,false,true);
 try{
  const read=await f.run('sheets_list',{});
  assert.equal(read.details.ok,true,JSON.stringify(read.details));assert.deepEqual(read.content,[{type:'text',text:f.readText}]);
  f.stop();assert.deepEqual((await f.run('sheets_list',{})).content,[]);
  assert.deepEqual(f.events,['/v1/read-budget/reserve','/v1/tools/sheets_list','/v1/read-budget/reserve']);
 }finally{await f.close();}
});

test('built SDK ready setup rejects partial qualification and changed live authority',async()=>{
 const f=await connectionFixture('write_activation',undefined,false,true);
 try{
  const live=f.config.plugins.entries['secretary-tools'];
  for(const flag of ['taskToolsEnabled','taskTransportQualified','approvalTransportQualified']){
   live.config={...live.config,[flag]:false};
   assert.equal((await f.run('ciel_setup_status',{})).details.error.code,'SETUP_INCOMPATIBLE_PROFILE');
   live.config={...live.config,[flag]:true};
  }
  live.config={...live.config,owner:'someone-else'};
  assert.equal((await f.run('ciel_setup_status',{})).details.error.code,'SETUP_CONFIGURATION_CHANGED');
  assert.deepEqual(f.events,[]);
 }finally{await f.close();}
});

test('built SDK connection check emits only budget-settled text and preserves silent stops',async()=>{
 const f=await connectionFixture();try {
  const result=await f.run('ciel_setup_status',{check:{kind:'document',alias:'notes'}});
  assert.equal(result.details.ok,true,JSON.stringify(result.details));
  assert.equal(result.details.data.read_test,'passed');
  assert.equal(result.details.data.write_test,'not_checked');
  assert.equal(result.content.length,1);
  assert.deepEqual(JSON.parse(result.content[0].text),result.details);
  f.stop();const stopped=await f.run('ciel_setup_status',{check:{kind:'document',alias:'notes'}});
  assert.deepEqual(stopped.content,[]);assert.equal(stopped.details.error.code,'read_task_required');
  assert.deepEqual(f.events,['check_access','check_access']);
 } finally {await f.close();}
});

for(const rebuild of [false,true])test(`built SDK ${rebuild?'rebuilt catalogue':'single catalogue'} confirmation waits for its exact approval ACK`,async()=>{
 const f=await connectionFixture(undefined,undefined,rebuild);try {
  const result=await f.run('ciel_setup_preview',{confirm_check:f.checkId});
  assert.equal(result.details.ok,true,JSON.stringify(result.details));
  const params={operation_id:result.details.data.operation_id};
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert(hook.requireApproval,JSON.stringify(hook));
  assert.equal(hook.requireApproval.title,'Confirm Ciel read-test result');
  assert.match(hook.requireApproval.description,/read passed; write untested/);
  assert(hook.requireApproval.description.includes(f.checkId));
  const resolution=hook.requireApproval.onResolution('allow-once');
  const applying=f.run('ciel_setup_apply',params);
  await f.decisionStarted;
  assert.deepEqual(f.events,['preview_confirmation','status','decide']);
  assert.equal(f.events.includes('apply'),false);f.approve();await resolution;
  const applied=await applying;assert.equal(applied.details.data.check_confirmed,true);
  assert.deepEqual(f.events,['preview_confirmation','status','decide','apply']);
 } finally {await f.close();}
});

for(const mode of ['readonly','grid_readonly','grid_long_names'])test(`built SDK ${mode} activation explains read-only scope and preserves the approval ACK barrier`,async()=>{
 const f=await connectionFixture(mode);
 try {
  const result=await f.run('ciel_setup_preview',{activate:[f.activationTarget]});
  assert.equal(result.details.ok,true,JSON.stringify(result.details));
  const params={operation_id:result.details.data.operation_id};
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert(hook.requireApproval,JSON.stringify(hook));
  assert.match(hook.requireApproval.description,/Read-only activation/);
  assert.match(hook.requireApproval.description,/saved permissions unchanged/);
  assert.match(hook.requireApproval.description,/writes inactive\/untested/);
  assert.match(hook.requireApproval.description,mode==='readonly'?/Saved notes: Read and edit\./:mode==='grid_long_names'?/Saved personal_finance\/transaksi: Read and edit\./:/Saved budget\/overview: Read and edit\./);
  if(mode==='grid_long_names')assert(hook.requireApproval.description.includes('A1:G1100'));
  assert(hook.requireApproval.description.includes(mode==='readonly'?'synthetic-doc':'x'.repeat(44)));
  assert(hook.requireApproval.description.length<=512);
  const resolution=hook.requireApproval.onResolution('allow-once');
  const applying=f.run('ciel_setup_apply',params);
  await f.decisionStarted;
  assert.deepEqual(f.events,['preview_activation','status','decide']);
  f.approve();await resolution;
  assert.equal((await applying).details.data.activation_requested,true);
  assert.deepEqual(f.events,['preview_activation','status','decide','apply']);
 } finally {await f.close();}
});

for(const mode of ['legacy_writable','grid_tabs','grid_write','grid_schema','grid_structured'])test(`built SDK refuses ${mode} activation preview containing write grants`,async()=>{
 const f=await connectionFixture(mode);
 try {
  const result=await f.run('ciel_setup_preview',{activate:[f.activationTarget]});
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params:{operation_id:result.details.data.operation_id}},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert.equal(hook.block,true);
  assert.equal(hook.blockReason,'This activation preview includes write grants. Create a fresh read-only activation preview; saved permissions and historical approvals are unchanged.');
  assert.deepEqual(f.events,['preview_activation','status']);
 } finally {await f.close();}
});

for(const [name,permissions] of [
 ['null',null],['empty',[]],['oversized',Array(1025).fill({})],
 ['bad kind',[{kind:'other',alias:'notes',permission:'read_only'}]],
 ['bad alias',[{kind:'document',alias:'?',permission:'read_only'}]],
 ['bad permission',[{kind:'document',alias:'notes',permission:'editor'}]],
 ['missing view',[{kind:'spreadsheet',alias:'budget',permission:'read_only'}]],
 ['unexpected Doc view',[{kind:'document',alias:'notes',view:'other',permission:'read_only'}]],
])test(`built SDK refuses ${name} saved permission metadata before approval`,async()=>{
 const f=await connectionFixture('readonly',permissions);
 try {
  const result=await f.run('ciel_setup_preview',{activate:[f.activationTarget]});
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params:{operation_id:result.details.data.operation_id}},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert.equal(hook.block,true);
  assert.deepEqual(f.events,['preview_activation','status']);
 } finally {await f.close();}
});

for(const mode of ['legacy_readonly','saved_readonly'])test(`built SDK preserves ${mode} activation approvals`,async()=>{
 const f=await connectionFixture(mode,[{kind:'document',alias:'notes',view:null,permission:'read_only'}]);
 try {
  const result=await f.run('ciel_setup_preview',{activate:[f.activationTarget]});
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params:{operation_id:result.details.data.operation_id}},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert(hook.requireApproval,JSON.stringify(hook));
  if(mode==='saved_readonly')assert.match(hook.requireApproval.description,/Saved notes: Read only\./);
  assert.match(hook.requireApproval.description,/saved permissions unchanged/);
  assert.deepEqual(f.events,['preview_activation','status']);
 } finally {await f.close();}
});

for(const mode of ['write_activation','write_probe','write_confirmation'])test(`built SDK ${mode} discloses exact scope and waits for Core approval acknowledgement`,async()=>{
 const f=await connectionFixture(mode);
 try{
  const input=mode==='write_activation'?{activate_write:{kind:'document',alias:'notes',tab_id:'t.0'}}:mode==='write_probe'?{test_write:{activation_id:'11111111-1111-4111-8111-111111111111',change:{kind:'document',document:'notes',tab_id:'t.0',find:'Disposable',replacement:'Verified'}}}:{confirm_write:'22222222-2222-4222-8222-222222222222'};
  const preview=await f.run('ciel_setup_preview',input);assert.equal(preview.details.ok,true,JSON.stringify(preview.details));
  const params={operation_id:preview.details.data.operation_id};
  const hook=await f.hooks.beforeToolCall({toolName:'ciel_setup_apply',params},{...f.context,abortSignal:f.signal,requester:{senderId:'owner',senderIsOwner:true}});
  assert(hook.requireApproval,JSON.stringify(hook));assert(hook.requireApproval.description.length<=512);
  assert.match(hook.requireApproval.description,/synthetic-doc/);
  assert.match(hook.requireApproval.description,mode==='write_activation'?/after observed test success/:mode==='write_confirmation'?/AND activate editing/:/Disposable test only/);
  const ack=hook.requireApproval.onResolution('allow-once');await f.decisionStarted;
  let completed=false;const apply=f.run('ciel_setup_apply',params).then(result=>{completed=true;return result;});
  await new Promise(resolve=>setTimeout(resolve,10));assert.equal(completed,false);assert(!f.events.includes('apply'));
  f.approve();await ack;assert.equal((await apply).details.ok,true);
  assert.equal(f.events.filter(event=>event==='apply').length,1);
 }finally{await f.close();}
});
