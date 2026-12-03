// Write setup remains an exact native approval flow, separate from saved grants.
import {randomUUID} from 'node:crypto';
import {setupRecord,SETUP_UUID,type SetupCommand} from './setup-client.js';
function fail():never {throw new Error('SETUP_INVALID_INPUT');}
function object(value:unknown):Record<string,unknown>{if(!setupRecord(value))fail();return value;}
function keys(value:Record<string,unknown>,allowed:string[]):void{if(Object.keys(value).some(k=>!allowed.includes(k)))fail();}
function text(value:unknown,max=100):string{if(typeof value!=='string'||value.length===0||value.length>max||/[\u0000-\u001f]/u.test(value))fail();return value;}
function id(value:unknown):string{if(typeof value!=='string'||!SETUP_UUID.test(value))fail();return value;}
function alias(value:unknown):string{const name=text(value);if(!/^[A-Za-z0-9_-]+$/u.test(name))fail();return name;}
/** Generate provider-operation identity in native code, never from model input. */
export function prepareWriteSetup(args:Record<string,unknown>):SetupCommand|undefined{
 const selected=['activate_write','test_write','confirm_write'].filter(k=>args[k]!==undefined);
 if(selected.length===0)return undefined;
 if(selected.length!==1||Object.keys(args).some(k=>!selected.includes(k)))fail();
 const operation_id=randomUUID();
 if(args.confirm_write!==undefined)return {action:'preview_write_confirmation',operation_id,probe_id:id(args.confirm_write)};
 if(args.activate_write!==undefined){
  const target=object(args.activate_write);keys(target,['kind','alias','view','tab_id']);
  if(target.kind==='document'&&target.view===undefined)return {action:'preview_write_activation',operation_id,resource:{kind:'document',alias:alias(target.alias)},tab_id:text(target.tab_id)};
  if(target.kind==='spreadsheet'&&target.tab_id===undefined)return {action:'preview_write_activation',operation_id,resource:{kind:'spreadsheet',alias:alias(target.alias),view:alias(target.view)}};
  fail();
 }
 const test=object(args.test_write);keys(test,['activation_id','change']);const activation_id=id(test.activation_id),change=object(test.change);
 if(change.kind==='document'){
  keys(change,['kind','document','tab_id','find','replacement']);
  return {action:'preview_write_probe',operation_id,activation_id,change:{kind:'document',operation_id,document:alias(change.document),tab_id:text(change.tab_id),action:'replace_text',fields:{find:text(change.find,64),replacement:text(change.replacement,64)}}};
 }
 if(change.kind==='grid'){
  keys(change,['kind','spreadsheet','view','range','value']);
  return {action:'preview_write_probe',operation_id,activation_id,change:{kind:'grid',operation_id,spreadsheet:alias(change.spreadsheet),view:alias(change.view),action:'update',fields:{range:text(change.range,64),values:[[text(change.value,64)]]}}};
 }
 fail();
}
/** Render the complete action and scope, rejecting oversized approval displays. */
export function writeApprovalDescription(p:Record<string,unknown>):string|undefined{
 if(p.action!=='request_write_activation'&&p.action!=='confirm_write_check'&&p.write_probe===undefined)return undefined;
 const failResponse=():never=>{throw new Error('SETUP_INVALID_RESPONSE');};
 const metadata=p.write_probe===undefined?object(p.fields):object(p.write_probe);
 const target=object(metadata.target),resource=object(target.resource);
 if(typeof target.physical_id!=='string'||!['grid_update','docs_replace'].includes(String(target.family))||typeof resource.alias!=='string')failResponse();
 const location=`${resource.kind} ${resource.alias}${typeof resource.view==='string'?`/${resource.view}`:''}; file ${target.physical_id}; ${target.family==='docs_replace'?`tab ${String(target.tab_id)}`:`gid ${String(target.sheet_id)}; area ${String(target.write_area)}`}`;
 let action:string;
 if(p.action==='request_write_activation'){
  const after=object(p.after);
  if(p.resource_kind!=='registry'||after.activate_after_success!==true||JSON.stringify(after.target)!==JSON.stringify(target))failResponse();
  action='Activate editing in this scope only after observed test success and owner confirmation. No write now.';
 }else if(p.action==='confirm_write_check'){
  const before=object(p.before),after=object(p.after);
  if(p.resource_kind!=='registry'||before.write_activation!=='awaiting_confirmation'||after.write_activation!=='active'||before.probe_id!==metadata.probe_id||JSON.stringify(before.target)!==JSON.stringify(target)||JSON.stringify(after.target)!==JSON.stringify(target))failResponse();
  action=`Confirm observed test ${String(metadata.probe_id)} passed AND activate editing in this scope. No new Google write.`;
 }else{
  if(p.resource_kind!=='google_docs'&&p.resource_kind!=='sheets_grid')failResponse();
  action=`Disposable test only; leave result in place. ${JSON.stringify({action:p.action,fields:p.fields,...(p.resource_kind==='sheets_grid'?{before:p.before,after:p.after}:{})})}`;
 }
 const description=`${action}\n${location}\nDigest ${String(p.preview_digest)}`;
 if(description.length>512)throw new Error('SETUP_APPROVAL_PREVIEW_TOO_LARGE');return description;
}

const nameSchema={type:'string',minLength:1,maxLength:100};
const shortText={type:'string',minLength:1,maxLength:64};
/** Exact bounded model inputs; provider operation IDs remain native-only. */
export const writeSetupProperties:Record<string,unknown>={
 activate_write:{oneOf:[
  {type:'object',required:['kind','alias','tab_id'],properties:{kind:{const:'document'},alias:nameSchema,tab_id:nameSchema},additionalProperties:false},
  {type:'object',required:['kind','alias','view'],properties:{kind:{const:'spreadsheet'},alias:nameSchema,view:nameSchema},additionalProperties:false},
 ]},
 test_write:{type:'object',required:['activation_id','change'],properties:{activation_id:{type:'string',pattern:SETUP_UUID.source},change:{oneOf:[
  {type:'object',required:['kind','document','tab_id','find','replacement'],properties:{kind:{const:'document'},document:nameSchema,tab_id:nameSchema,find:shortText,replacement:shortText},additionalProperties:false},
  {type:'object',required:['kind','spreadsheet','view','range','value'],properties:{kind:{const:'grid'},spreadsheet:nameSchema,view:nameSchema,range:shortText,value:shortText},additionalProperties:false},
 ]}},additionalProperties:false},
 confirm_write:{type:'string',pattern:SETUP_UUID.source},
};
/** Each preview carries one purpose; registration may combine additions/removals. */
export function setupPreviewChoices():Record<string,unknown>[] {
 const groups=[['resources','remove'],['activate'],['confirm_check'],['activate_write'],['test_write'],['confirm_write']];
 return groups.map(group=>({anyOf:group.map(key=>({required:[key]})),not:{anyOf:groups.flat().filter(key=>!group.includes(key)).map(key=>({required:[key]}))}}));
}
