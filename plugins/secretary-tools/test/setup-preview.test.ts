import {test,expect} from 'bun:test';
import {setupApprovalDescription} from '../src/setup-preview';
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
test('oversized diffs fail closed instead of truncating an owner decision',()=>{
 const after={spreadsheets:[],documents:Array.from({length:8},(_,index)=>({...document('x'.repeat(200)),alias:`doc${index}`}))};
 expect(()=>setupApprovalDescription({preview_digest:digest,before:null,after})).toThrow('SETUP_APPROVAL_PREVIEW_TOO_LARGE');
});
