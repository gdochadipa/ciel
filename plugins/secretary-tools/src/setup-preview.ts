// The pinned Gateway limits approval descriptions to 512 characters. Never truncate.
import {writeApprovalDescription} from './setup-write.js';
import {setupRecord,SETUP_UUID} from './setup-client.js';
function fail():never {throw new Error('SETUP_INVALID_RESPONSE');}
function object(value:unknown):Record<string,unknown> {if(!setupRecord(value))fail();return value;}
function keyed(value:unknown,key:string):Record<string,unknown> {
 if(!Array.isArray(value)||value.length>1024)fail();const result:Record<string,unknown>=Object.create(null);
 // The map key carries the exact selector. Repeating alias/name in its value
 // wastes the host's prompt budget; renames still appear as removal + addition.
 for(const row of value){const {[key]:name,...fields}=object(row);if(typeof name!=='string'||Object.hasOwn(result,name))fail();result[name]=fields;}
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
function confirmationTarget(value:unknown):{kind:string;alias:string;view?:string;id:string;definition:string} {
 const target=object(value),resource=object(target.resource);
 if(Object.keys(target).some(key=>!['resource','physical_id','definition'].includes(key)))fail();
 if(resource.kind!=='document'&&resource.kind!=='spreadsheet')fail();
 if(Object.keys(resource).some(key=>!['kind','alias',...(resource.kind==='spreadsheet'?['view']:[])].includes(key)))fail();
 if(typeof resource.alias!=='string'||!/^[A-Za-z0-9_-]{1,100}$/u.test(resource.alias)||typeof target.physical_id!=='string'||!/^[A-Za-z0-9_-]{1,200}$/u.test(target.physical_id)||typeof target.definition!=='string'||!/^[a-f0-9]{64}$/u.test(target.definition))fail();
 if(resource.kind==='spreadsheet'&&(typeof resource.view!=='string'||!/^[A-Za-z0-9_-]{1,100}$/u.test(resource.view)))fail();
 return {kind:resource.kind,alias:resource.alias,...(typeof resource.view==='string'?{view:resource.view}:{}),id:target.physical_id,definition:target.definition};
}
function confirmationDescription(preview:Record<string,unknown>):string {
 const before=object(preview.before),after=object(preview.after);
 const fields=['check_id','target','checked_at','read_test','write_test','source_fingerprint','error_code','owner_confirmation','confirmation_operation_id'];
 if([before,after].some(value=>Object.keys(value).length!==fields.length||Object.keys(value).some(key=>!fields.includes(key))))fail();
 if(typeof preview.operation_id!=='string'||!SETUP_UUID.test(preview.operation_id)||typeof before.check_id!=='string'||!SETUP_UUID.test(before.check_id)||before.read_test!=='passed'||before.write_test!=='not_checked'||before.error_code!==null||before.owner_confirmation!=='pending'||before.confirmation_operation_id!==null)fail();
 if(typeof before.source_fingerprint!=='string'||!/^[a-f0-9]{64}$/u.test(before.source_fingerprint)||typeof before.checked_at!=='number'||!Number.isSafeInteger(before.checked_at)||before.checked_at<=0||before.checked_at>8640000000000)fail();
 if(after.owner_confirmation!=='confirmed'||after.confirmation_operation_id!==preview.operation_id||['check_id','checked_at','read_test','write_test','source_fingerprint','error_code'].some(key=>after[key]!==before[key]))fail();
 const target=confirmationTarget(before.target);
 if(JSON.stringify(target)!==JSON.stringify(confirmationTarget(after.target)))fail();
 return `Confirm read passed; write untested. No new access. Digest ${preview.preview_digest}\n${target.kind} ${target.alias}${target.view===undefined?'':`/${target.view}`}; file ${target.id}; test ${before.check_id}; checked ${new Date(before.checked_at*1000).toISOString()}`;
}
function savedPermissions(value:unknown):string {
 if(value===undefined)return '';
 if(!Array.isArray(value)||value.length===0||value.length>1024)fail();
 const names=value.map((value:unknown)=>{
  const row=object(value);
  if((row.kind!=='document'&&row.kind!=='spreadsheet')||typeof row.alias!=='string'||!/^[A-Za-z0-9_-]{1,100}$/u.test(row.alias))fail();
  if(row.permission!=='read_only'&&row.permission!=='read_write')fail();
  if(row.kind==='spreadsheet'&&(typeof row.view!=='string'||!/^[A-Za-z0-9_-]{1,100}$/u.test(row.view)))fail();
  if(row.kind==='document'&&row.view!=null)fail();
  return `${row.alias}${row.kind==='spreadsheet'?`/${row.view}`:''}: ${row.permission==='read_write'?'Read and edit':'Read only'}`;
 });
 return ` Saved ${names.join('; ')}.`;
}
function activationPurpose(preview:Record<string,unknown>):string {
 const r=registry(preview.after);
 const reject=():never=>{throw new Error('SETUP_ACTIVATION_PREVIEW_REQUIRED');};
 for(const row of Object.values(object(r.documents))){if(object(row).writable!==false)reject();}
 for(const row of Object.values(object(r.spreadsheets))){
  const sheet=object(row);if(sheet.create_tabs!==false)reject();
  for(const row of Object.values(object(sheet.views))){
   const view=object(row);
   if(view.writable_range!=null||view.write_schema!=null||view.kind==='structured_tasks'||view.kind==='structured_payments')reject();
  }
 }
 // Old activation intents keep their digest; an RW after-image needs a fresh
 // readonly preview, never a new label over the old owner-approved scope.
 return 'Read-only activation; saved permissions unchanged; writes inactive/untested. Tests/review/start pending.'+savedPermissions(preview.saved_permissions);
}
/** Full changed resource fields; unchanged registrations never consume prompt space. */
export function setupApprovalDescription(preview:Record<string,unknown>):string {
 if(typeof preview.preview_digest!=='string'||!/^[a-f0-9]{64}$/u.test(preview.preview_digest))fail();
 const write=writeApprovalDescription(preview);if(write!==undefined)return write;
 if(preview.action==='confirm_source_check'){
  const description=confirmationDescription(preview);
  if(description.length>512)throw new Error('SETUP_APPROVAL_PREVIEW_TOO_LARGE');
  return description;
 }
 const diff=difference(registry(preview.before),registry(preview.after));
 const purpose=preview.action==='request_source_activation'
  ? activationPurpose(preview)
  : 'Registry/permissions diff; version refreshed. No Google write or activation.';
 const description=`${purpose} Digest ${preview.preview_digest}\n${JSON.stringify(diff)}`;
 if(description.length>512)throw new Error('SETUP_APPROVAL_PREVIEW_TOO_LARGE');
 return description;
}
