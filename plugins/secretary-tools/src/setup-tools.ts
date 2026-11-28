// Setup effect: only registered read access, under one exact native owner decision.
import type {OpenClawPluginApi,OpenClawPluginToolContext} from 'openclaw/plugin-sdk/plugin-entry';
import {randomUUID} from 'node:crypto';
import {ApprovalAcknowledgements,type ApprovalDecision} from './approval-ack.js';
import {createSetupClient,setupRecord,SETUP_UUID,type SetupClient} from './setup-client.js';
import {prepareSetupTargets,type SetupTargetsResult} from './setup-targets.js';
import {setupApprovalDescription} from './setup-preview.js';

export const setupToolNames=['ciel_setup_status','ciel_setup_preview','ciel_setup_apply'] as const;
export type SetupToolName=typeof setupToolNames[number];
export function isSetupTool(name:string):name is SetupToolName {return setupToolNames.some(tool=>tool===name);}
const text={type:'string',minLength:1,maxLength:100};
const resource={oneOf:[
 {type:'object',required:['kind','alias','url'],properties:{kind:{const:'document'},alias:text,url:{type:'string',minLength:1,maxLength:2048}},additionalProperties:false},
 {type:'object',required:['kind','alias','url'],properties:{kind:{const:'spreadsheet'},alias:text,url:{type:'string',minLength:1,maxLength:2048},view:text,sheet_id:{type:'integer',minimum:0},title:text,range:{type:'string',minLength:1,maxLength:64}},additionalProperties:false},
]};
const removal={oneOf:[
 {type:'object',required:['kind','alias'],properties:{kind:{enum:['document','spreadsheet']},alias:text},additionalProperties:false},
 {type:'object',required:['kind','spreadsheet','view'],properties:{kind:{const:'view'},spreadsheet:text,view:text},additionalProperties:false},
]};
const operation={type:'string',pattern:SETUP_UUID.source};
export const setupToolSchemas:Record<SetupToolName,Record<string,unknown>>={
 ciel_setup_status:{type:'object',properties:{operation_id:operation},additionalProperties:false},
 ciel_setup_preview:{type:'object',properties:{resources:{type:'array',minItems:1,maxItems:8,items:resource},remove:{type:'array',minItems:1,maxItems:8,items:removal}},anyOf:[{required:['resources']},{required:['remove']}],additionalProperties:false},
 ciel_setup_apply:{type:'object',required:['operation_id'],properties:{operation_id:operation},additionalProperties:false},
};
export const setupToolDescriptions:Record<SetupToolName,string>={
 ciel_setup_status:'Inspect Ciel setup-only profile or a previous registry operation_id. Reconcile uncertain publication by inspection, never by a new operation or resend. No secret/credential contents, Google access checks or production activation.',
 ciel_setup_preview:'Prepare up to eight explicit read-only Sheets/Docs registrations or removals. Supply owner-selected docs.google.com URLs and logical aliases. Sheets gid=0 is valid; provide a bounded A1 range and exact tab title. Missing gid/title/range returns needs_input; ask only missing questions. Returns exact immutable before/after registry, digest and operation_id. No provider calls or publication; URLs never grant write access.',
 ciel_setup_apply:'Apply one exact Ciel registry preview operation_id after native owner allow-once approval. Changed registry conflicts. On unknown/uncertain outcome use ciel_setup_status with the same operation_id; never create a replacement to retry. Changes registration only; does not enable Google writes, source runtime, reminders, memory or qualification.',
};
function fail(code:string):never {throw new Error(code);}
function object(value:unknown):Record<string,unknown> {if(!setupRecord(value))fail('SETUP_INVALID_INPUT');return value;}
function keys(value:Record<string,unknown>,allowed:string[]):void {if(Object.keys(value).some(key=>!allowed.includes(key)))fail('SETUP_INVALID_INPUT');}
function operationId(value:unknown):string {if(typeof value!=='string'||!SETUP_UUID.test(value))fail('SETUP_INVALID_OPERATION_ID');return value;}
function name(value:unknown):string {if(typeof value!=='string'||!/^[A-Za-z0-9_-]{1,100}$/u.test(value))fail('SETUP_INVALID_INPUT');return value;}
function removals(value:unknown):Record<string,string>[] {
 if(value===undefined)return [];
 if(!Array.isArray(value)||value.length===0||value.length>8)fail('SETUP_INVALID_INPUT');
 return Array.from(value,(item:unknown):Record<string,string>=>{
  const r=object(item);
  if(r.kind==='view'){keys(r,['kind','spreadsheet','view']);return {kind:'view',spreadsheet:name(r.spreadsheet),view:name(r.view)};}
  if(r.kind!=='document'&&r.kind!=='spreadsheet')fail('SETUP_INVALID_INPUT');
  keys(r,['kind','alias']);return {kind:r.kind,alias:name(r.alias)};
 });
}
/** Validate configuration before reading a key or dispatching a setup command. */
export function setupToolClient(api:OpenClawPluginApi,context:OpenClawPluginToolContext,signal:AbortSignal|undefined):SetupClient {
 const c=api.pluginConfig??{};
 if(c.setupOnly!==true)fail('SETUP_DISABLED');
 if([c.readOnlyRuntime,c.taskToolsEnabled,c.taskTransportQualified,c.approvalTransportQualified,c.schedulerQualified,c.summaryMemoryEnabled].some(flag=>flag!==undefined&&flag!==false))fail('SETUP_INCOMPATIBLE_PROFILE');
 if(typeof c.owner!=='string'||typeof c.setupAgentId!=='string'||typeof c.setupKeyFile!=='string')fail('SETUP_CONFIGURATION_REQUIRED');
 const owner=c.owner,agent=c.setupAgentId,keyFile=c.setupKeyFile,coreUrl=c.coreUrl;
 const client=createSetupClient({owner,agent,keyFile,coreUrl:typeof coreUrl==='string'?coreUrl:undefined},context,signal);
 const check=():void=>{
  client.check();
  if(typeof context.getRuntimeConfig!=='function')fail('SETUP_CURRENT_CONFIG_REQUIRED');
  const root=object(context.getRuntimeConfig()),plugins=object(root.plugins),entry=object(object(plugins.entries)['secretary-tools']),live=object(entry.config);
  if(plugins.enabled===false||(Array.isArray(plugins.deny)&&plugins.deny.includes('secretary-tools'))||(Array.isArray(plugins.allow)&&!plugins.allow.includes('secretary-tools')))fail('SETUP_CONFIGURATION_CHANGED');
  if(entry.enabled!==true||live.setupOnly!==true||live.owner!==owner||live.setupAgentId!==agent||live.setupKeyFile!==keyFile||(live.coreUrl??'http://127.0.0.1:8787')!==(coreUrl??'http://127.0.0.1:8787'))fail('SETUP_CONFIGURATION_CHANGED');
  if(['readOnlyRuntime','taskToolsEnabled','taskTransportQualified','approvalTransportQualified','schedulerQualified','summaryMemoryEnabled'].some(key=>live[key]!==undefined&&live[key]!==false))fail('SETUP_INCOMPATIBLE_PROFILE');
  const route=object(object(root.approvals).plugin);
  if(route.enabled!==true||route.mode!=='targets'||!Array.isArray(route.agentFilter)||route.agentFilter.length!==1||route.agentFilter[0]!==agent||!Array.isArray(route.targets)||route.targets.length!==1)fail('SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
  const target=object(route.targets[0]);
  if(target.channel!=='whatsapp'||target.to!==owner||target.threadId!==undefined)fail('SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
 };
 check();return {check,async request(command){check();const result=await client.request(command);check();return result;}};
}
type Pending={id:string;check:()=>void;phase:'preparing'|'approval'|'applied'|'consuming'};
export type SetupApproval={title:string;description:string;severity:'warning';allowedDecisions:Array<'allow-once'|'deny'>;timeoutMs:number;onResolution:(decision:ApprovalDecision)=>Promise<void>};
/** Native ACK barriers are transient ordering state; Core is durable authority. */
export class SetupApprovals {
 private readonly acknowledgements=new ApprovalAcknowledgements();
 private readonly pending=new Map<string,Pending>();
 private key(context:OpenClawPluginToolContext,id:string):string{return JSON.stringify([context.agentId,context.sessionKey,context.sessionId,id]);}
 async prepare(input:unknown,context:OpenClawPluginToolContext,client:SetupClient):Promise<SetupApproval|undefined> {
  const args=object(input);keys(args,['operation_id']);const id=operationId(args.operation_id),key=this.key(context,id);
  client.check();
  for(const [name,entry] of this.pending){try{entry.check();}catch{this.pending.delete(name);}}
  if(this.pending.has(key))fail('APPROVAL_PENDING');if(this.pending.size>=64)fail('APPROVAL_CAPACITY');
  const entry:Pending={id,check:client.check,phase:'preparing'};this.pending.set(key,entry);
  try {
   const p=await client.request({action:'status',operation_id:id});client.check();
   if(p.operation_id===id&&p.resource_kind==='registry'&&p.state==='applied'){entry.phase='applied';return undefined;}
   if(p.operation_id!==id||p.resource_kind!=='registry'||!['previewed','approved'].includes(String(p.state))||typeof p.preview_digest!=='string'||!/^[a-f0-9]{64}$/u.test(p.preview_digest)||typeof p.expires_at!=='string')fail('SETUP_PREVIEW_REQUIRED');
   const snapshot=JSON.stringify(p),digest=p.preview_digest,expiry=Date.parse(p.expires_at);
   if(Buffer.byteLength(snapshot)>32*1024||!Number.isFinite(expiry)||expiry<=Date.now())fail('SETUP_PREVIEW_REQUIRED');
   const description=setupApprovalDescription(p);
   const acknowledgement=this.acknowledgements.reserve(key,expiry,client.check,async decision=>{
    const result=await client.request({action:'decide',operation_id:id,preview_digest:digest,decision:decision==='allow-once'?'approve':'reject'});
    if(result.operation_id!==id||result.preview_digest!==digest||result.state!==(decision==='allow-once'?'approved':'rejected'))fail('SETUP_APPROVAL_REJECTED');
   });
   entry.phase='approval';
   return {title:'Approve Ciel resource registration',description,severity:'warning',allowedDecisions:['allow-once','deny'],timeoutMs:60000,onResolution:acknowledgement.onResolution};
  }catch(error:unknown){if(this.pending.get(key)===entry)this.pending.delete(key);throw error;}
 }
 async apply(input:unknown,context:OpenClawPluginToolContext,client:SetupClient):Promise<Record<string,unknown>> {
  const args=object(input);keys(args,['operation_id']);const id=operationId(args.operation_id),key=this.key(context,id),entry=this.pending.get(key);
  if(entry===undefined)fail('SETUP_APPROVAL_REQUIRED');entry.check();client.check();
  if(entry.phase==='applied'){
   this.pending.delete(key);const result=await client.request({action:'status',operation_id:id});
   if(result.operation_id!==id||result.state!=='applied')fail('SETUP_INVALID_RESPONSE');return result;
  }
  if(entry.phase!=='approval')fail('SETUP_APPROVAL_PENDING');
  entry.phase='consuming';
  await this.acknowledgements.wait(key,client.check);entry.check();this.pending.delete(key);
  return client.request({action:'apply',operation_id:id});
 }
}
/** One bounded command. Missing owner information is returned before privileged IO. */
export async function executeSetupTool(tool:SetupToolName,input:unknown,context:OpenClawPluginToolContext,client:SetupClient,approvals:SetupApprovals):Promise<Record<string,unknown>> {
 client.check();const args=object(input);
 switch(tool){
  case 'ciel_setup_status':{keys(args,['operation_id']);return client.request({action:'status',...(args.operation_id===undefined?{}:{operation_id:operationId(args.operation_id)})});}
  case 'ciel_setup_apply':return approvals.apply(input,context,client);
  case 'ciel_setup_preview':{
   keys(args,['resources','remove']);const remove=removals(args.remove);
   const prepared:SetupTargetsResult=args.resources===undefined?{status:'ready',resources:[]} : prepareSetupTargets({resources:args.resources});
   if(prepared.status==='needs_input')return prepared;
   if(prepared.resources.length+remove.length===0||prepared.resources.length+remove.length>8)fail('SETUP_INVALID_INPUT');
   return client.request({action:'preview',operation_id:randomUUID(),selection:{resources:prepared.resources,remove}});
  }
  default:{const unhandled:never=tool;throw new Error(`Unknown setup tool: ${unhandled}`);}
 }
}
