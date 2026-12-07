import {test,expect} from 'bun:test';
import {setupApprovalDescription} from '../src/setup-preview';
import {randomUUID} from 'node:crypto';
function document(id:string){return {alias:'notes',id,readable:true,writable:false};}
const digest='a'.repeat(64);
test('native prompt includes the complete changed fields within the actual SDK limit',()=>{
 const before={version:'v1',spreadsheets:[],documents:[document('old'),{...document('unrelated'),alias:'other'}]};
 const after={...before,version:'v2',documents:[document('new'),{...document('unrelated'),alias:'other'}]};
 const text=setupApprovalDescription({preview_digest:digest,before,after});
 expect(text.length).toBeLessThanOrEqual(512);expect(text).toContain(digest);
 expect(text).toContain('"id":{"before":"old","after":"new"}');expect(text).not.toContain('unrelated');expect(text).toContain('version refreshed');
});
test('one normal new Sheets view fits without hidden truncation',()=>{
 const after={version:'v2',documents:[],spreadsheets:[{alias:'budget',id:'x'.repeat(44),create_tabs:false,readable:true,views:[{name:'overview',sheet_id:0,title:'Data',kind:'grid',range:'A1:D20',headers:{},merges:[],formulas:{}}]}]};
 const text=setupApprovalDescription({preview_digest:digest,before:null,after});
 expect(text.length).toBeLessThanOrEqual(512);expect(text).toContain('"sheet_id":0');expect(text).toContain('"create_tabs":false');expect(text).toContain('"range":"A1:D20"');
});
test('read activation of a named grid fits with complete scope and saved write permission',()=>{
 const view={name:'transaksi',sheet_id:0,title:'Transaksi',kind:'grid',range:'A1:G1100',headers:{},merges:[],formulas:{}};
 const sheet={alias:'personal_finance',id:'x'.repeat(44),create_tabs:false,readable:true,views:[view]};
 const after={version:'v2',documents:[],spreadsheets:[sheet]},snapshot=JSON.stringify(after);
 const text=setupApprovalDescription({action:'request_source_activation',preview_digest:digest,before:null,after,saved_permissions:[{kind:'spreadsheet',alias:sheet.alias,view:view.name,permission:'read_write'}]});
 expect(text.length).toBeLessThanOrEqual(512);
 expect(text).toContain('saved permissions unchanged');expect(text).toContain('writes inactive/untested');
 expect(text).toContain('Saved personal_finance/transaksi: Read and edit.');expect(text).toContain(digest);
 const newline=text.indexOf('\n');expect(newline).toBeGreaterThan(0);
 const diff:unknown=JSON.parse(text.slice(newline+1));
 expect(diff).toEqual({spreadsheets:{personal_finance:{before:null,after:{id:sheet.id,create_tabs:false,readable:true,views:{transaksi:{sheet_id:0,title:'Transaksi',kind:'grid',range:'A1:G1100',headers:{},merges:[],formulas:{}}}}}}});
 expect(JSON.stringify(after)).toBe(snapshot);
});
test('oversized diffs fail closed instead of truncating an owner decision',()=>{
 const after={spreadsheets:[],documents:Array.from({length:8},(_,index)=>({...document('x'.repeat(200)),alias:`doc${index}`}))};
 expect(()=>setupApprovalDescription({preview_digest:digest,before:null,after})).toThrow('SETUP_APPROVAL_PREVIEW_TOO_LARGE');
});
test('a selector rename remains an explicit removal and addition',()=>{
 const before={documents:[document('same-file')],spreadsheets:[]};
 const after={...before,documents:[{...document('same-file'),alias:'renamed'}]};
 const text=setupApprovalDescription({preview_digest:digest,before,after});
 const diff:unknown=JSON.parse(text.slice(text.indexOf('\n')+1));
 expect(diff).toEqual({documents:{notes:{before:{id:'same-file',readable:true,writable:false},after:null},renamed:{before:null,after:{id:'same-file',readable:true,writable:false}}}});
});
test('connection confirmation names the successful receipt and never claims a write test',()=>{
 const operation_id=randomUUID(),check_id=randomUUID();
 const before={check_id,read_test:'passed',write_test:'not_checked',checked_at:1800000000,owner_confirmation:'pending',confirmation_operation_id:null,target:{resource:{kind:'document',alias:'notes'},physical_id:'synthetic-doc',definition:digest},source_fingerprint:digest,error_code:null};
 const after={...before,owner_confirmation:'confirmed',confirmation_operation_id:operation_id};
 const text=setupApprovalDescription({operation_id,action:'confirm_source_check',preview_digest:digest,before,after});
 expect(text).toContain(check_id);expect(text).toContain('synthetic-doc');expect(text).toContain('write untested');
 expect(text.length).toBeLessThanOrEqual(512);
 expect(()=>setupApprovalDescription({operation_id,action:'confirm_source_check',preview_digest:digest,before:{...before,read_test:'failed'},after})).toThrow('SETUP_INVALID_RESPONSE');
});

test('conditional write activation and its successful-test confirmation disclose editing activation',()=>{
 const target={resource:{kind:'document',alias:'notes'},tab_id:'t.0',sheet_id:null,write_area:null,physical_id:'fixture-doc',definition:digest,family:'docs_replace'};
 const p={resource_kind:'registry',operation_id:randomUUID(),action:'request_write_activation',preview_digest:digest,fields:{target},before:null,after:{target,activate_after_success:true}};
 expect(setupApprovalDescription(p)).toContain('after observed test success and owner confirmation');
 const probe_id=randomUUID(),before={probe_id,target,write_activation:'awaiting_confirmation'};
 const confirmation={...p,action:'confirm_write_check',fields:{target,probe_id},before,after:{...before,write_activation:'active'}};
 expect(setupApprovalDescription(confirmation)).toContain('AND activate editing');
 expect(()=>setupApprovalDescription({...confirmation,before:{...before,write_activation:'failed'}})).toThrow();
});
