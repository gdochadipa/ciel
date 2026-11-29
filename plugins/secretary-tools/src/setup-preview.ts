// The pinned Gateway limits approval descriptions to 512 characters. Never truncate.
import {setupRecord} from './setup-client.js';
function fail():never {throw new Error('SETUP_INVALID_RESPONSE');}
function object(value:unknown):Record<string,unknown> {if(!setupRecord(value))fail();return value;}
function keyed(value:unknown,key:string):Record<string,unknown> {
 if(!Array.isArray(value)||value.length>1024)fail();const result:Record<string,unknown>=Object.create(null);
 for(const row of value){const item=object(row);const name=item[key];if(typeof name!=='string'||Object.hasOwn(result,name))fail();result[name]=item;}
 return result;
}
function registry(value:unknown):Record<string,unknown> {
 if(value===null)return {documents:{},spreadsheets:{}};
 const r=object(value),spreadsheets=keyed(r.spreadsheets??[],'alias');
 for(const [name,value] of Object.entries(spreadsheets)){const s=object(value);spreadsheets[name]={...s,views:keyed(s.views,'name')};}
 // Version is a generated revision marker, never an access grant. Its change is
 // disclosed in the prompt; all resource/permission changes remain in the diff.
 return {documents:keyed(r.documents??[],'alias'),spreadsheets};
}
function difference(before:unknown,after:unknown,depth=0):unknown {
 if(depth>16)fail();if(JSON.stringify(before)===JSON.stringify(after))return undefined;
 if(setupRecord(before)&&setupRecord(after)){
  const diff:Record<string,unknown>=Object.create(null);
  for(const key of [...new Set([...Object.keys(before),...Object.keys(after)])].sort()){
   const changed=difference(before[key],after[key],depth+1);if(changed!==undefined)diff[key]=changed;
  }
  return diff;
 }
 return {before:before??null,after:after??null};
}
/** Full changed resource fields; unchanged registrations never consume prompt space. */
export function setupApprovalDescription(preview:Record<string,unknown>):string {
 if(typeof preview.preview_digest!=='string'||!/^[a-f0-9]{64}$/u.test(preview.preview_digest))fail();
 const diff=difference(registry(preview.before),registry(preview.after));
 const purpose=preview.action==='request_source_activation'
  ? 'Authorize source activation request. Tests/review/start still required.'
  : 'Registry/permissions diff; version refreshed. No Google write or activation.';
 const description=`${purpose} Digest ${preview.preview_digest}\n${JSON.stringify(diff)}`;
 if(description.length>512)throw new Error('SETUP_APPROVAL_PREVIEW_TOO_LARGE');
 return description;
}
