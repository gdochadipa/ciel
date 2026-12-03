// The native module owns this fixed private channel; model inputs never carry keys.
import {createHmac,randomUUID,timingSafeEqual} from 'node:crypto';
import {constants} from 'node:fs';
import {open,lstat} from 'node:fs/promises';
import {isAbsolute,dirname,resolve,relative,sep} from 'node:path';
import type {OpenClawPluginToolContext} from 'openclaw/plugin-sdk/plugin-entry';
import {bindNativeInvocation} from './native-authority.js';

export type SetupOptions={owner:string;agent:string;keyFile:string;coreUrl?:string};
export type SetupCommand=
 | {action:'preview_write_activation';operation_id:string;resource:SetupActivationResource;tab_id?:string}
 | {action:'preview_write_confirmation';operation_id:string;probe_id:string}
 | {action:'preview_write_probe';operation_id:string;activation_id:string;change:Record<string,unknown>}
 | {action:'check_access';resource:SetupActivationResource}
 | {action:'preview_confirmation';operation_id:string;check_id:string}
 | {action:'menu';cursor?:string}
 | {action:'status';operation_id?:string}
 | {action:'preview';operation_id:string;selection:unknown}
 | {action:'preview_activation';operation_id:string;resources:SetupActivationResource[]}
 | {action:'decide';operation_id:string;preview_digest:string;decision:'approve'|'reject'}
 | {action:'apply';operation_id:string};
export type SetupActivationResource={kind:'document';alias:string}|{kind:'spreadsheet';alias:string;view?:string};
export type SetupClient={check:()=>void;request:(command:SetupCommand)=>Promise<Record<string,unknown>>};
const MAX_BYTES=32*1024;
export const SETUP_UUID=/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/u;
function fail(code:string):never {throw new Error(code);}
export function setupRecord(value:unknown):value is Record<string,unknown> {return value!==null&&typeof value==='object'&&!Array.isArray(value);}
function object(value:unknown):Record<string,unknown> {if(!setupRecord(value))fail('SETUP_INVALID_RESPONSE');return value;}
function mac(key:string,...parts:Array<string|Uint8Array>):string {
 const hmac=createHmac('sha256',key);for(const part of parts)hmac.update(part);return hmac.digest('hex');
}
function proof(actual:unknown,expected:string):void {
 if(typeof actual!=='string'||!/^[a-f0-9]{64}$/u.test(actual)||!timingSafeEqual(Buffer.from(actual,'hex'),Buffer.from(expected,'hex')))fail('SETUP_AUTHENTICATION_FAILED');
}
async function privateParents(path:string):Promise<void> {
 if(typeof process.getuid!=='function'||!isAbsolute(path)||resolve(path)!==path)fail('SETUP_UNSAFE_KEY');
 const uid=process.getuid();let parent=dirname(path);
 for(let depth=0;depth<64;depth++){
  const meta=await lstat(parent);
  const sticky=meta.uid===0&&(meta.mode&0o1000)!==0;
  if(!meta.isDirectory()||(meta.uid!==0&&meta.uid!==uid)||((meta.mode&0o022)!==0&&!sticky))fail('SETUP_UNSAFE_KEY');
  if(parent===dirname(parent))return;
  parent=dirname(parent);
 }
 fail('SETUP_UNSAFE_KEY');
}
async function readKey(path:string,workspace:string|undefined):Promise<string> {
 if(workspace===undefined)fail('NATIVE_AUTHORITY_REQUIRED');
 const within=relative(resolve(workspace),resolve(path));
 if(within===''||(!within.startsWith(`..${sep}`)&&within!=='..'&&!isAbsolute(within)))fail('SETUP_UNSAFE_KEY');
 try {
  await privateParents(path);
  const file=await open(path,constants.O_RDONLY|constants.O_NOFOLLOW|constants.O_NONBLOCK);
  try {
   const meta=await file.stat();
   if(!meta.isFile()||meta.uid!==process.getuid?.()||meta.nlink!==1||(meta.mode&0o7777)!==0o600||meta.size<64||meta.size>65)fail('SETUP_UNSAFE_KEY');
   const bytes=Buffer.alloc(66);const read=await file.read(bytes,0,bytes.length,0);
   const key=bytes.subarray(0,read.bytesRead).toString('utf8');
   if(!/^[a-f0-9]{64}\n?$/u.test(key))fail('SETUP_UNSAFE_KEY');
   const current=await lstat(path);await privateParents(path);
   if(current.ino!==meta.ino||current.dev!==meta.dev||!current.isFile())fail('SETUP_UNSAFE_KEY');
   return key.trimEnd();
  }finally{await file.close();}
 }catch{fail('SETUP_UNSAFE_KEY');}
}
async function bytes(response:Response):Promise<Uint8Array> {
 if(response.body===null)fail('SETUP_INVALID_RESPONSE');
 const reader=response.body.getReader(),chunks:Uint8Array[]=[];let length=0;
 try {
  for(let count=0;count<MAX_BYTES;count++){
   const chunk=await reader.read();if(chunk.done)return Buffer.concat(chunks,length);
   length+=chunk.value.byteLength;if(length>MAX_BYTES)fail('SETUP_RESPONSE_TOO_LARGE');chunks.push(chunk.value);
  }
  fail('SETUP_RESPONSE_TOO_LARGE');
 }finally{await reader.cancel();}
}
function decode(bytes:Uint8Array):Record<string,unknown> {
 try {const value:unknown=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));return object(value);}catch{fail('SETUP_INVALID_RESPONSE');}
}
function destination(raw:string|undefined):URL {
 const url=new URL(raw??'http://127.0.0.1:8787');
 if(url.protocol!=='http:'||!['127.0.0.1','[::1]'].includes(url.hostname)||url.pathname!=='/'||url.username!==''||url.password!==''||url.search!==''||url.hash!=='')fail('INVALID_CORE_DESTINATION');
 return url;
}
/** Current v2 native owner/agent authority is checked before key IO and each dispatch. */
export function createSetupClient(options:SetupOptions,context:OpenClawPluginToolContext,signal:AbortSignal|undefined):SetupClient {
 const native=bindNativeInvocation(context,signal),owner=options.owner,agent=options.agent,keyFile=options.keyFile,url=destination(options.coreUrl);
 const check=():void=>{
  native.assertInvocationCurrent();
  if(signal===undefined||native.senderIsOwner!==true||native.requesterSenderId!==owner||native.agentId!==agent||typeof native.sessionKey!=='string'||native.sessionKey.length===0||typeof native.sessionId!=='string'||native.sessionId.length===0)fail('OWNER_REQUIRED');
 };check();
 return {check,async request(command){
  check();const key=await readKey(keyFile,native.workspaceDir);check();
  const timeout=AbortSignal.timeout(10000),abort=signal===undefined?timeout:AbortSignal.any([signal,timeout]);
  try {
   const challenge=await fetch(new URL('/v1/setup/challenge',url),{redirect:'error',signal:abort});
   if(!challenge.ok)fail('SETUP_AUTHENTICATION_FAILED');
   const hello=decode(await bytes(challenge));check();
   if(typeof hello.generation!=='string'||!SETUP_UUID.test(hello.generation))fail('SETUP_AUTHENTICATION_FAILED');
   proof(hello.proof,mac(key,'ciel.setup.server.v1\0',hello.generation,'\0',owner,'\0',agent));
   const nonce=randomUUID(),body=JSON.stringify({generation:hello.generation,nonce,agent_id:agent,command});
   if(Buffer.byteLength(body)>MAX_BYTES)fail('SETUP_REQUEST_TOO_LARGE');check();
   const response=await fetch(new URL('/v1/setup',url),{method:'POST',redirect:'error',signal:abort,headers:{'content-type':'application/json','x-ciel-setup-proof':mac(key,'ciel.setup.request.v1\0',body)},body});
   const payload=await bytes(response);check();
   proof(response.headers.get('x-ciel-setup-proof'),mac(key,'ciel.setup.response.v1\0',nonce,'\0',String(response.status),'\0',payload));
   const result=decode(payload);
   if(!response.ok||result.ok!==true){const error=object(result.error);if(typeof error.code==='string'&&/^[a-z_]+$/u.test(error.code))fail(error.code.toUpperCase());fail('SETUP_INVALID_RESPONSE');}
   return object(result.data);
  }catch(error:unknown){if(error instanceof Error&&/^[A-Z_]+$/u.test(error.message))throw error;fail('SETUP_OUTCOME_UNKNOWN');}
 }};
}
