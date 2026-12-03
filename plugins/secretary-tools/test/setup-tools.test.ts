import {test,expect,spyOn} from 'bun:test';
import {createHmac,randomUUID} from 'node:crypto';
import {mkdtemp,realpath,writeFile,mkdir,chmod,symlink,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import type {OpenClawPluginToolContext} from 'openclaw/plugin-sdk/plugin-entry';
import {createSetupClient,type SetupClient,type SetupCommand} from '../src/setup-client';
import {SetupApprovals,executeSetupTool,setupToolResult} from '../src/setup-tools';

const secret='1'.repeat(64);
function mac(...parts:Array<string|Uint8Array>):string {const h=createHmac('sha256',secret);for(const part of parts)h.update(part);return h.digest('hex');}
function host(workspaceDir?:string):{context:OpenClawPluginToolContext<2>;revoke:()=>void} {
 let live=true;return {context:{workspaceDir,agentId:'agent',sessionKey:'owner-conversation',sessionId:'session',requesterSenderId:'owner',senderIsOwner:true,assertInvocationCurrent(){if(!live)throw Error('INVOCATION_EXPIRED');}},revoke(){live=false;}};
}
async function fixture() {
 const dir=await realpath(await mkdtemp(join(tmpdir(),'ciel-setup-key-')));await chmod(dir,0o700);
 const workspace=join(dir,'workspace');await mkdir(workspace,{mode:0o700});
 const key=join(dir,'setup.key');await writeFile(key,secret+'\n',{mode:0o600});
 const h=host(workspace),client=createSetupClient({owner:'owner',agent:'agent',keyFile:key},h.context,new AbortController().signal);
 return {dir,key,h,client,async cleanup(){await rm(dir,{recursive:true,force:true});}};
}
test('mutual proof verifies challenge and exact response without plaintext bearer secrets',async()=>{
 const f=await fixture(),generation=randomUUID(),requests:string[]=[];
 const fetch=spyOn(globalThis,'fetch').mockImplementation(async(url,init)=>{
  requests.push(String(url));
  if(String(url).endsWith('/challenge'))return Response.json({generation,proof:mac('ciel.setup.server.v1\0',generation,'\0','owner','\0','agent')});
  if(typeof init?.body!=='string')throw Error('fixture body');
  const value:unknown=JSON.parse(init.body);
  if(value===null||typeof value!=='object'||!('nonce' in value)||typeof value.nonce!=='string')throw Error('fixture nonce');
  expect(new Headers(init.headers).get('authorization')).toBeNull();
  expect(init.body.includes(secret)).toBe(false);
  expect(new Headers(init.headers).get('x-ciel-setup-proof')).toBe(mac('ciel.setup.request.v1\0',init.body));
  const bytes=JSON.stringify({ok:true,data:{profile:'setup_only'}});
  return new Response(bytes,{headers:{'x-ciel-setup-proof':mac('ciel.setup.response.v1\0',value.nonce,'\0','200','\0',bytes)}});
 });
 try{expect(await f.client.request({action:'status'})).toEqual({profile:'setup_only'});expect(requests.length).toBe(2);}finally{fetch.mockRestore();await f.cleanup();}
});
test('impersonating loopback listener receives no command when challenge proof is invalid',async()=>{
 const f=await fixture();const fetch=spyOn(globalThis,'fetch').mockResolvedValue(Response.json({generation:randomUUID(),proof:'0'.repeat(64)}));
 try{await expect(f.client.request({action:'status'})).rejects.toThrow('SETUP_AUTHENTICATION_FAILED');expect(fetch).toHaveBeenCalledTimes(1);}finally{fetch.mockRestore();await f.cleanup();}
});
test('authenticated request never accepts a forged response',async()=>{
 const f=await fixture(),generation=randomUUID();const fetch=spyOn(globalThis,'fetch').mockImplementation(async(url)=>String(url).endsWith('/challenge')?Response.json({generation,proof:mac('ciel.setup.server.v1\0',generation,'\0','owner','\0','agent')}):Response.json({ok:true,data:{state:'applied'}}));
 try{await expect(f.client.request({action:'status'})).rejects.toThrow('SETUP_AUTHENTICATION_FAILED');expect(fetch).toHaveBeenCalledTimes(2);}finally{fetch.mockRestore();await f.cleanup();}
});
test('unsafe or symlink key is rejected before network IO',async()=>{
 const f=await fixture(),fetch=spyOn(globalThis,'fetch').mockRejectedValue(Error('must not dispatch'));
 try{
  await chmod(f.key,0o644);await expect(f.client.request({action:'status'})).rejects.toThrow('SETUP_UNSAFE_KEY');
  await rm(f.key);await symlink('/etc/passwd',f.key);await expect(f.client.request({action:'status'})).rejects.toThrow('SETUP_UNSAFE_KEY');
  expect(fetch).not.toHaveBeenCalled();
 }finally{fetch.mockRestore();await f.cleanup();}
});
test('revoked authority after challenge stops authenticated dispatch',async()=>{
 const f=await fixture(),generation=randomUUID(),fetch=spyOn(globalThis,'fetch').mockImplementation(async()=>{f.h.revoke();return Response.json({generation,proof:mac('ciel.setup.server.v1\0',generation,'\0','owner','\0','agent')});});
 try{await expect(f.client.request({action:'status'})).rejects.toThrow('INVOCATION_EXPIRED');expect(fetch).toHaveBeenCalledTimes(1);}finally{fetch.mockRestore();await f.cleanup();}
});
test('foreign agent and missing host closure never gain a setup client',()=>{
 const options={owner:'owner',agent:'agent',keyFile:'/not-read'};
 expect(()=>createSetupClient(options,{...host().context,agentId:'other'},new AbortController().signal)).toThrow('OWNER_REQUIRED');
 expect(()=>createSetupClient(options,{senderIsOwner:true},new AbortController().signal)).toThrow('NATIVE_AUTHORITY_REQUIRED');
});
test('missing Sheets information returns questions before dispatch and gid zero remains valid',async()=>{
 let sends=0;const client:SetupClient={check(){},async request(command){sends++;return {command};}},h=host(),approvals=new SetupApprovals();
 const result=await executeSetupTool('ciel_setup_preview',{resources:[{kind:'spreadsheet',alias:'budget',url:'https://docs.google.com/spreadsheets/d/fixture/edit#gid=0'}]},h.context,client,approvals);
 expect(result.status).toBe('needs_input');expect(result.missing).toEqual([{resource_index:0,fields:['title','range']}]);expect(sends).toBe(0);
 await expect(executeSetupTool('ciel_setup_preview',{resources:[],actor:'other'},h.context,client,approvals)).rejects.toThrow('SETUP_INVALID_INPUT');expect(sends).toBe(0);
});

test('activation selects saved aliases without asking for permissions or publishing registration',async()=>{
 const commands:SetupCommand[]=[],h=host(),client:SetupClient={check(){},async request(command){commands.push(command);return {action:command.action};}};
 const result=await executeSetupTool('ciel_setup_preview',{activate:[{kind:'document',alias:'notes'}]},h.context,client,new SetupApprovals());
 expect(result.action).toBe('preview_activation');
 expect(commands).toHaveLength(1);
 expect(commands[0]).toMatchObject({action:'preview_activation',resources:[{kind:'document',alias:'notes'}]});
});

test('connection check returns only budgeted model text and confirmation uses a receipt ID',async()=>{
 const h=host(),check=randomUUID(),commands:SetupCommand[]=[],result={ok:true,data:{check_id:check,read_test:'passed',write_test:'not_checked'}};
 const wire={result,model_text:JSON.stringify(result)};
 const client:SetupClient={check(){},async request(command){commands.push(command);return command.action==='check_access'?wire:{action:command.action};}};
 const input={check:{kind:'document',alias:'notes'}};
 const checked=await executeSetupTool('ciel_setup_status',input,h.context,client,new SetupApprovals());
 expect(setupToolResult('ciel_setup_status',input,checked)).toEqual({content:[{type:'text',text:wire.model_text}],details:result});
 expect(setupToolResult('ciel_setup_status',input,{budget_stop:true,result:{ok:false,error:{code:'read_task_required'}},model_text:''}).content).toEqual([]);
 await executeSetupTool('ciel_setup_preview',{confirm_check:check},h.context,client,new SetupApprovals());
 expect(commands.map(command=>command.action)).toEqual(['check_access','preview_confirmation']);
});
test('native resolution waits for successful Core approval ACK before apply',async()=>{
 const id=randomUUID(),digest='a'.repeat(64),h=host(),approvals=new SetupApprovals(),events:string[]=[];
 let ack:(()=>void)|undefined;
 const barrier=new Promise<void>(resolve=>{ack=resolve;});
 const client:SetupClient={check:h.context.assertInvocationCurrent,async request(command:SetupCommand){
  events.push(command.action);
  if(command.action==='status')return {resource_kind:'registry',operation_id:id,preview_digest:digest,expires_at:new Date(Date.now()+60000).toISOString(),state:'previewed',before:null,after:{spreadsheets:[],documents:[{alias:'notes',id:'fixture',readable:true,writable:false}]}};
  if(command.action==='decide'){await barrier;return {operation_id:id,preview_digest:digest,state:'approved'};}
  return {operation_id:id,state:'applied'};
 }};
 const prompt=await approvals.prepare({operation_id:id},h.context,client);
 const resolution=prompt.onResolution('allow-once');await Promise.resolve();
 const applying=approvals.apply({operation_id:id},h.context,client);await Promise.resolve();
 expect(events).toEqual(['status','decide']);if(ack===undefined)throw Error('fixture ACK');ack();
 await resolution;expect((await applying).state).toBe('applied');expect(events).toEqual(['status','decide','apply']);
 await expect(approvals.apply({operation_id:id},h.context,client)).rejects.toThrow('SETUP_APPROVAL_REQUIRED');
});
test('denial, failed ACK and retired invocation cannot dispatch apply',async()=>{
 for(const failure of ['deny','failed','retired']){
  const h=host(),id=randomUUID(),digest='a'.repeat(64),approvals=new SetupApprovals(),events:string[]=[];
  const client:SetupClient={check:h.context.assertInvocationCurrent,async request(command){events.push(command.action);if(command.action==='status')return {resource_kind:'registry',operation_id:id,preview_digest:digest,expires_at:new Date(Date.now()+60000).toISOString(),state:'previewed',before:null,after:{spreadsheets:[],documents:[{alias:'notes',id:'fixture',readable:true,writable:false}]}};if(failure==='failed')throw Error('SETUP_OUTCOME_UNKNOWN');return {operation_id:id,preview_digest:digest,state:'rejected'};}};
  const prompt=await approvals.prepare({operation_id:id},h.context,client);
  if(failure==='retired')h.revoke();
  if(failure==='deny')await prompt.onResolution('deny');else await expect(prompt.onResolution('allow-once')).rejects.toThrow(failure==='failed'?'SETUP_OUTCOME_UNKNOWN':'INVOCATION_EXPIRED');
  await expect(approvals.apply({operation_id:id},h.context,client)).rejects.toThrow();expect(events.includes('apply')).toBe(false);
 }
});

test('applied replay is observation-only and needs no second owner decision',async()=>{
 const id=randomUUID(),h=host(),approvals=new SetupApprovals(),actions:string[]=[];
 const client:SetupClient={check:h.context.assertInvocationCurrent,async request(command){actions.push(command.action);return {operation_id:id,resource_kind:'registry',state:'applied'};}};
 expect(await approvals.prepare({operation_id:id},h.context,client)).toBeUndefined();
 expect((await approvals.apply({operation_id:id},h.context,client)).state).toBe('applied');
 expect(actions).toEqual(['status','status']);
});

test('incomplete native preparation cannot borrow an absent ACK entry',async()=>{
 const id=randomUUID(),h=host(),approvals=new SetupApprovals(),actions:string[]=[];
 let release:((value:Record<string,unknown>)=>void)|undefined;
 const status=new Promise<Record<string,unknown>>(resolve=>{release=resolve;});
 const client:SetupClient={check:h.context.assertInvocationCurrent,async request(command){actions.push(command.action);return status;}};
 const preparing=approvals.prepare({operation_id:id},h.context,client);
 await expect(approvals.apply({operation_id:id},h.context,client)).rejects.toThrow('SETUP_APPROVAL_PENDING');
 if(release===undefined)throw Error('fixture release');release({operation_id:id,resource_kind:'registry',state:'applied'});
 expect(await preparing).toBeUndefined();expect(actions).toEqual(['status']);
});

test('write activation is explicit and disposable probe identities are native generated',async()=>{
 const h=host(),approvals=new SetupApprovals();
 const client:SetupClient={check(){},async request(command){return {command};}};
 const activation=await executeSetupTool('ciel_setup_preview',{activate_write:{kind:'document',alias:'notes',tab_id:'t.0'}},h.context,client,approvals);
 expect(activation.command).toMatchObject({action:'preview_write_activation',resource:{kind:'document',alias:'notes'},tab_id:'t.0'});
 const consent=randomUUID();
 const probe=await executeSetupTool('ciel_setup_preview',{test_write:{activation_id:consent,change:{kind:'document',document:'notes',tab_id:'t.0',find:'Disposable',replacement:'Verified'}}},h.context,client,approvals);
 expect(probe.command).toMatchObject({action:'preview_write_probe',activation_id:consent,change:{kind:'document',document:'notes',tab_id:'t.0',action:'replace_text',fields:{find:'Disposable',replacement:'Verified'}}});
});
