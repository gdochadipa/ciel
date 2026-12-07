// Registration effects require one exact native owner decision, independent of activation.
import type {OpenClawPluginApi,OpenClawPluginToolContext} from 'openclaw/plugin-sdk/plugin-entry';
import {randomUUID} from 'node:crypto';
import {ApprovalAcknowledgements,type ApprovalDecision} from './approval-ack.js';
import {createSetupClient,setupRecord,SETUP_UUID,type SetupClient,type SetupActivationResource} from './setup-client.js';
import {prepareSetupTargets,type SetupTargetsResult} from './setup-targets.js';
import {prepareWriteSetup,writeSetupProperties,setupPreviewChoices} from './setup-write.js';
import {setupApprovalDescription} from './setup-preview.js';

export const setupToolNames=['ciel_setup_status','ciel_setup_preview','ciel_setup_apply'] as const;
export type SetupToolName=typeof setupToolNames[number];
export function isSetupTool(name:string):name is SetupToolName {return setupToolNames.some(tool=>tool===name);}
const text={type:'string',minLength:1,maxLength:100};
const permission={type:'string',enum:['read_only','read_write'],description:'Owner choice: read only, or read and edit. Omit to preserve a saved grant on the same target. Requests a grant; does not activate Google access.'};
const resource={oneOf:[
 {type:'object',required:['kind','alias','url'],properties:{kind:{const:'document'},alias:text,url:{type:'string',minLength:1,maxLength:2048},permission},additionalProperties:false},
 {type:'object',required:['kind','alias','url'],properties:{kind:{const:'spreadsheet'},alias:text,url:{type:'string',minLength:1,maxLength:2048},view:text,sheet_id:{type:'integer',minimum:0},title:text,range:{type:'string',minLength:1,maxLength:64},permission,writable_range:{type:'string',minLength:1,maxLength:64},create_tabs:{type:'boolean',description:'Separate owner-selected permission to create tabs; requires read_write.'}},additionalProperties:false},
]};
const removal={oneOf:[
 {type:'object',required:['kind','alias'],properties:{kind:{enum:['document','spreadsheet']},alias:text},additionalProperties:false},
 {type:'object',required:['kind','spreadsheet','view'],properties:{kind:{const:'view'},spreadsheet:text,view:text},additionalProperties:false},
]};
const operation={type:'string',pattern:SETUP_UUID.source};
const activation={oneOf:[
 {type:'object',required:['kind','alias'],properties:{kind:{const:'document'},alias:text},additionalProperties:false},
 {type:'object',required:['kind','alias'],properties:{kind:{const:'spreadsheet'},alias:text,view:text},additionalProperties:false},
]};
export const setupToolSchemas:Record<SetupToolName,Record<string,unknown>>={
 ciel_setup_status:{type:'object',properties:{operation_id:operation,cursor:{type:'string',minLength:1,maxLength:100},check:activation},not:{anyOf:[{required:['operation_id','cursor']},{required:['operation_id','check']},{required:['cursor','check']}]},additionalProperties:false},
 ciel_setup_preview:{type:'object',properties:{resources:{type:'array',minItems:1,maxItems:8,items:resource},remove:{type:'array',minItems:1,maxItems:8,items:removal},activate:{type:'array',minItems:1,maxItems:8,items:activation},confirm_check:operation,...writeSetupProperties},oneOf:setupPreviewChoices(),additionalProperties:false},
 ciel_setup_apply:{type:'object',required:['operation_id'],properties:{operation_id:operation},additionalProperties:false},
};
export const setupToolDescriptions:Record<SetupToolName,string>={
 ciel_setup_status:'Open the Resource & permissions menu: inspect saved Docs/Sheets permissions, test/activation status, next steps, or a previous registry operation_id. Reuse saved permissions; do not ask again unless changing their scope. Reconcile uncertain publication by inspection, never by resend. In admitted management, pass check with one saved alias/view for a budgeted read test. Setup-only cannot check Google.',
 ciel_setup_preview:'Prepare bounded registrations, permission changes or removals; reuse saved choices and ask only about ambiguity or expanded scope. Pass activate for separately approved read-only activation, preserving saved RW grants. On an independently admitted workspace runtime, activate_write requests conditional editing consent, test_write proposes one exact disposable cell/text edit, and confirm_write acknowledges observed success and activates that earlier scope. Test preview reads bounded source but never writes. Only literal grid updates and simple Docs replacement are supported; append, formulas, new tabs and structured actions remain unavailable through this profile. Pass confirm_check for a successful read-test acknowledgement. Do not mix preview purposes.',
 ciel_setup_apply:'Apply one exact registration, read activation request, conditional editing consent, disposable test or test acknowledgement after native owner allow-once and Core approval ACK. A disposable test may write once on an independently admitted workspace runtime. A successful-write acknowledgement completes only its earlier conditional editing scope. For uncertain outcomes inspect the same operation_id with status; never resend or replace an unresolved intent. Reminder, memory and native transport qualification remain separate.',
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
function activationTargets(value:unknown):SetupActivationResource[] {
 if(!Array.isArray(value)||value.length===0||value.length>8)fail('SETUP_INVALID_INPUT');
 const aliases=new Set<string>();
 return Array.from(value,(item:unknown):SetupActivationResource=>{
  const target=checkTarget(item);
  if(aliases.has(target.alias))fail('SETUP_INVALID_INPUT');aliases.add(target.alias);
  return target;
 });
}
function checkTarget(value:unknown):SetupActivationResource {
 const target=object(value),alias=name(target.alias);
 if(target.kind==='document'){keys(target,['kind','alias']);return {kind:'document',alias};}
 if(target.kind!=='spreadsheet')fail('SETUP_INVALID_INPUT');
 keys(target,['kind','alias','view']);
 return {kind:'spreadsheet',alias,...(target.view===undefined?{}:{view:name(target.view)})};
}
function compatibleTransports(config:Record<string,unknown>,workspace:boolean):boolean {
 const taskFlags=[config.taskToolsEnabled,config.taskTransportQualified,config.approvalTransportQualified];
 // Setup may coexist with qualified native tasks, but partial qualification
 // cannot become an alternate approval path. Core still admits each effect.
 return (taskFlags.every(flag=>flag===undefined||flag===false)||(workspace&&taskFlags.every(flag=>flag===true)))&&
  [config.schedulerQualified,config.summaryMemoryEnabled].every(flag=>flag===undefined||flag===false);
}
/** Validate configuration before reading a key or dispatching a setup command. */
export function setupToolClient(api:OpenClawPluginApi,context:OpenClawPluginToolContext,signal:AbortSignal|undefined):SetupClient {
 const c=api.pluginConfig??{};
 const setupOnly=c.setupOnly===true,management=c.setupManagementEnabled===true,workspace=c.workspaceWriteRuntime===true;
 if(!setupOnly&&!management)fail('SETUP_DISABLED');
 if((setupOnly&&management)||(management&&((c.readOnlyRuntime===true)===workspace))||(setupOnly&&(workspace||(c.readOnlyRuntime!==undefined&&c.readOnlyRuntime!==false))))fail('SETUP_INCOMPATIBLE_PROFILE');
 if(!compatibleTransports(c,workspace))fail('SETUP_INCOMPATIBLE_PROFILE');
 if(typeof c.owner!=='string'||typeof c.setupAgentId!=='string'||typeof c.setupKeyFile!=='string')fail('SETUP_CONFIGURATION_REQUIRED');
 const owner=c.owner,agent=c.setupAgentId,keyFile=c.setupKeyFile,coreUrl=c.coreUrl,channel=c.setupChannel??'whatsapp';
 if(typeof channel!=='string'||!/^[a-z][a-z0-9_-]{0,63}$/u.test(channel))fail('SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
 const client=createSetupClient({owner,agent,keyFile,coreUrl:typeof coreUrl==='string'?coreUrl:undefined},context,signal);
 const check=():void=>{
  client.check();
  if(typeof context.getRuntimeConfig!=='function')fail('SETUP_CURRENT_CONFIG_REQUIRED');
  const root=object(context.getRuntimeConfig()),plugins=object(root.plugins),entry=object(object(plugins.entries)['secretary-tools']),live=object(entry.config);
  if(plugins.enabled===false||(Array.isArray(plugins.deny)&&plugins.deny.includes('secretary-tools'))||(Array.isArray(plugins.allow)&&!plugins.allow.includes('secretary-tools')))fail('SETUP_CONFIGURATION_CHANGED');
  if(entry.enabled!==true||(live.setupOnly===true)!==setupOnly||(live.setupManagementEnabled===true)!==management||live.owner!==owner||live.setupAgentId!==agent||live.setupKeyFile!==keyFile||(live.coreUrl??'http://127.0.0.1:8787')!==(coreUrl??'http://127.0.0.1:8787')||(live.setupChannel??'whatsapp')!==channel)fail('SETUP_CONFIGURATION_CHANGED');
  if((live.workspaceWriteRuntime===true)!==workspace||(management&&((live.readOnlyRuntime===true)===workspace))||(setupOnly&&live.readOnlyRuntime!==undefined&&live.readOnlyRuntime!==false)||!compatibleTransports(live,workspace))fail('SETUP_INCOMPATIBLE_PROFILE');
  const route=object(object(root.approvals).plugin);
  if(route.enabled!==true||route.mode!=='targets'||!Array.isArray(route.agentFilter)||route.agentFilter.length!==1||route.agentFilter[0]!==agent||!Array.isArray(route.targets)||route.targets.length!==1)fail('SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
  const target=object(route.targets[0]);
  if(target.channel!==channel||target.to!==owner||target.threadId!==undefined)fail('SETUP_PRIVATE_APPROVAL_ROUTE_REQUIRED');
 };
 check();return {check,async request(command){check();if(command.action.startsWith('preview_write_')&&!workspace)fail('SETUP_WRITE_RUNTIME_REQUIRED');const result=await client.request(command);check();return result;}};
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
   const supported=p.resource_kind==='registry'||(p.write_probe!==undefined&&['google_docs','sheets_grid'].includes(String(p.resource_kind)));
   if(p.operation_id===id&&supported&&p.state==='applied'){entry.phase='applied';return undefined;}
   if(p.operation_id!==id||!supported||!['previewed','approved'].includes(String(p.state))||typeof p.preview_digest!=='string'||!/^[a-f0-9]{64}$/u.test(p.preview_digest)||typeof p.expires_at!=='string')fail('SETUP_PREVIEW_REQUIRED');
   const snapshot=JSON.stringify(p),digest=p.preview_digest,expiry=Date.parse(p.expires_at);
   if(Buffer.byteLength(snapshot)>32*1024||!Number.isFinite(expiry)||expiry<=Date.now())fail('SETUP_PREVIEW_REQUIRED');
   const description=setupApprovalDescription(p);
   const acknowledgement=this.acknowledgements.reserve(key,expiry,client.check,async decision=>{
    const result=await client.request({action:'decide',operation_id:id,preview_digest:digest,decision:decision==='allow-once'?'approve':'reject'});
    if(result.operation_id!==id||result.preview_digest!==digest||result.state!==(decision==='allow-once'?'approved':'rejected'))fail('SETUP_APPROVAL_REJECTED');
   });
   entry.phase='approval';
   const title=p.action==='request_write_activation'?'Authorize conditional Ciel editing':p.action==='confirm_write_check'?'Confirm write test and activate editing':p.write_probe!==undefined?'Approve disposable Ciel write test':p.action==='confirm_source_check'?'Confirm Ciel read-test result':p.action==='request_source_activation'?'Authorize Ciel read activation':'Approve Ciel resource registration';
   return {title,description,severity:'warning',allowedDecisions:['allow-once','deny'],timeoutMs:60000,onResolution:acknowledgement.onResolution};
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
  case 'ciel_setup_status':{
   keys(args,['operation_id','cursor','check']);
   if(args.check!==undefined){if(args.operation_id!==undefined||args.cursor!==undefined)fail('SETUP_INVALID_INPUT');return client.request({action:'check_access',resource:checkTarget(args.check)});}
   if(args.operation_id!==undefined){if(args.cursor!==undefined)fail('SETUP_INVALID_INPUT');return client.request({action:'status',operation_id:operationId(args.operation_id)});}
   if(args.cursor!==undefined&&(typeof args.cursor!=='string'||args.cursor.length===0||args.cursor.length>100))fail('SETUP_INVALID_INPUT');
   return client.request({action:'menu',...(typeof args.cursor==='string'?{cursor:args.cursor}:{})});
  }
  case 'ciel_setup_apply':return approvals.apply(input,context,client);
  case 'ciel_setup_preview':{
   keys(args,['resources','remove','activate','confirm_check','activate_write','test_write','confirm_write']);
   const write=prepareWriteSetup(args);if(write!==undefined)return client.request(write);
   if(args.confirm_check!==undefined){
    if(args.resources!==undefined||args.remove!==undefined||args.activate!==undefined)fail('SETUP_INVALID_INPUT');
    return client.request({action:'preview_confirmation',operation_id:randomUUID(),check_id:operationId(args.confirm_check)});
   }
   if(args.activate!==undefined){
    if(args.resources!==undefined||args.remove!==undefined)fail('SETUP_INVALID_INPUT');
    return client.request({action:'preview_activation',operation_id:randomUUID(),resources:activationTargets(args.activate)});
   }
   const remove=removals(args.remove);
   const prepared:SetupTargetsResult=args.resources===undefined?{status:'ready',resources:[]} : prepareSetupTargets({resources:args.resources});
   if(prepared.status==='needs_input')return prepared;
   if(prepared.resources.length+remove.length===0||prepared.resources.length+remove.length>8)fail('SETUP_INVALID_INPUT');
   return client.request({action:'preview',operation_id:randomUUID(),selection:{resources:prepared.resources,remove}});
  }
  default:{const unhandled:never=tool;throw new Error(`Unknown setup tool: ${unhandled}`);}
 }
}

export type SetupToolResult={content:Array<{type:'text';text:string}>;details:Record<string,unknown>};
/** Connection checks emit only the text settled against the existing read budget. */
export function setupToolResult(tool:SetupToolName,input:unknown,data:Record<string,unknown>):SetupToolResult {
 const args=object(input);
 if(tool==='ciel_setup_status'&&args.check!==undefined){
  if(!setupRecord(data.result)||typeof data.model_text!=='string'||Buffer.byteLength(data.model_text)>32*1024)fail('SETUP_INVALID_RESPONSE');
  if(data.budget_stop===true){
   if(data.result.ok!==false||Buffer.byteLength(data.model_text)>256)fail('SETUP_INVALID_RESPONSE');
  }else{
   if(data.budget_stop!==undefined&&data.budget_stop!==false)fail('SETUP_INVALID_RESPONSE');
   let parsed:unknown;try{parsed=JSON.parse(data.model_text);}catch{fail('SETUP_INVALID_RESPONSE');}
   if(JSON.stringify(parsed)!==JSON.stringify(data.result))fail('SETUP_INVALID_RESPONSE');
  }
  return {content:data.model_text.length===0?[]:[{type:'text',text:data.model_text}],details:data.result};
 }
 const result={ok:true,data};return {content:[{type:'text',text:JSON.stringify(result)}],details:result};
}
