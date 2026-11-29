import {describe,expect,test} from 'bun:test';
import {prepareSetupTargets,SetupInputCode} from '../src/setup-targets';

const sheet={kind:'spreadsheet',alias:'operations',url:'https://docs.google.com/spreadsheets/d/synthetic-sheet/edit#gid=0',title:'Operations',range:'b2:d8'};
const doc={kind:'document',alias:'notes',url:'https://docs.google.com/document/d/synthetic-doc/edit?usp=sharing'};

describe('bounded setup target preparation',()=>{
 test('forwards explicit owner permission without treating it as an activation',()=>{
  expect(prepareSetupTargets({resources:[{...doc,permission:'read_write'}]})).toEqual({status:'ready',resources:[
   {kind:'document',alias:'notes',id:'synthetic-doc',permission:'read_write'},
  ]});
 });
 test('extracts IDs, preserves gid zero and returns a normalized read-selection intent',()=>{
  const input={resources:[sheet,doc]};
  const before=structuredClone(input);
  expect(prepareSetupTargets(input)).toEqual({status:'ready',resources:[
   {kind:'spreadsheet',alias:'operations',id:'synthetic-sheet',view:'overview',sheet_id:0,title:'Operations',range:'B2:D8'},
   {kind:'document',alias:'notes',id:'synthetic-doc'},
  ]});
  expect(input).toEqual(before);
 });
 test('asks only for unresolved tab/range information without guessing gid zero',()=>{
  expect(prepareSetupTargets({resources:[{kind:'spreadsheet',alias:'book',url:'https://docs.google.com/spreadsheets/d/synthetic-sheet/edit'},doc]})).toEqual({
   status:'needs_input',resources:[{kind:'spreadsheet',alias:'book',id:'synthetic-sheet',view:'overview'},{kind:'document',alias:'notes',id:'synthetic-doc'}],
   missing:[{resource_index:0,fields:['sheet_id','title','range']}],
  });
  const result=prepareSetupTargets({resources:[{...sheet,title:undefined,range:undefined}]});
  expect(result.status).toBe('needs_input');
  if(result.status==='needs_input')expect(result.missing).toEqual([{resource_index:0,fields:['title','range']}]);
 });
 test('supports account-index URLs, query gid and one-cell bounded ranges',()=>{
  expect(prepareSetupTargets({resources:[{...sheet,url:'https://docs.google.com/spreadsheets/u/2/d/synthetic-sheet/edit?gid=7#gid=7',range:'a1'}]})).toEqual({status:'ready',resources:[{kind:'spreadsheet',alias:'operations',id:'synthetic-sheet',view:'overview',sheet_id:7,title:'Operations',range:'A1:A1'}]});
 });
 test.each([
  'http://docs.google.com/spreadsheets/d/synthetic-sheet/edit#gid=0',
  'https://docs.google.com.evil.invalid/spreadsheets/d/synthetic-sheet/edit#gid=0',
  'https://user:synthetic@docs.google.com/spreadsheets/d/synthetic-sheet/edit#gid=0',
  'https://docs.google.com:8443/spreadsheets/d/synthetic-sheet/edit#gid=0',
  'https://docs.google.com/document/d/synthetic-doc/edit',
  'https://docs.google.com/spreadsheets/d/encoded%2Fid/edit',
 ])('rejects noncanonical or wrong-kind resource URLs: %s',url=>{
  expect(()=>prepareSetupTargets({resources:[{...sheet,url}]})).toThrow(SetupInputCode.InvalidUrl);
 });
 test('rejects conflicting URL/explicit IDs while accepting explicit zero when URL has no gid',()=>{
  expect(()=>prepareSetupTargets({resources:[{...sheet,sheet_id:2}]})).toThrow(SetupInputCode.SheetIdConflict);
  expect(()=>prepareSetupTargets({resources:[{...sheet,url:'https://docs.google.com/spreadsheets/d/synthetic-sheet/edit?gid=1#gid=0'}]})).toThrow(SetupInputCode.SheetIdConflict);
  const result=prepareSetupTargets({resources:[{...sheet,url:'https://docs.google.com/spreadsheets/d/synthetic-sheet/edit',sheet_id:0}]});
  expect(result.status).toBe('ready');
  expect(result.resources[0]).toMatchObject({sheet_id:0});
 });
 test.each(['-1','1.5','abc','9007199254740992',''])('rejects invalid gid %s',gid=>{
  expect(()=>prepareSetupTargets({resources:[{...sheet,url:`https://docs.google.com/spreadsheets/d/synthetic-sheet/edit#gid=${gid}`}]})).toThrow(SetupInputCode.InvalidSheetId);
 });
 test.each(['A:A','1:20','D8:B2','A2:A1','A1:ZZ10000','=IMPORTRANGE("x")'])('rejects unbounded, reversed, oversized or formula-like ranges: %s',range=>{
  expect(()=>prepareSetupTargets({resources:[{...sheet,range}]})).toThrow(SetupInputCode.InvalidRange);
 });
 test('accepts the grid cell ceiling and rejects its immediate neighbor',()=>{
  expect(prepareSetupTargets({resources:[{...sheet,range:'A1:J1000'}]}).status).toBe('ready');
  expect(()=>prepareSetupTargets({resources:[{...sheet,range:'A1:J1001'}]})).toThrow(SetupInputCode.InvalidRange);
 });
 test('combines separate views but rejects duplicate names and resource rebinding',()=>{
  expect(prepareSetupTargets({resources:[sheet,{...sheet,view:'second',range:'A1:A2'}]}).status).toBe('ready');
  expect(()=>prepareSetupTargets({resources:[sheet,sheet]})).toThrow(SetupInputCode.DuplicateTarget);
  expect(()=>prepareSetupTargets({resources:[doc,doc]})).toThrow(SetupInputCode.DuplicateTarget);
  expect(()=>prepareSetupTargets({resources:[sheet,{...sheet,alias:'other',view:'second'}]})).toThrow(SetupInputCode.TargetConflict);
  expect(()=>prepareSetupTargets({resources:[doc,{...doc,url:'https://docs.google.com/document/d/different-doc/edit'}]})).toThrow(SetupInputCode.TargetConflict);
  expect(()=>prepareSetupTargets({resources:[sheet,{...doc,alias:'operations'}]})).toThrow(SetupInputCode.TargetConflict);
 });
 test('rejects actor, path and permission injection instead of forwarding it',()=>{
  expect(()=>prepareSetupTargets({resources:[doc],owner:'forged'})).toThrow(SetupInputCode.InvalidInput);
  expect(()=>prepareSetupTargets({resources:[{...doc,writable:true}]})).toThrow(SetupInputCode.InvalidInput);
  expect(()=>prepareSetupTargets({resources:[{...sheet,path:'/etc/secretary/service.env'}]})).toThrow(SetupInputCode.InvalidInput);
  expect(()=>prepareSetupTargets({resources:[{...sheet,sheet_id:null}]})).toThrow(SetupInputCode.InvalidSheetId);
 });
 test('requires a bounded nonempty resource selection and keeps URL queries out of results',()=>{
  expect(()=>prepareSetupTargets({resources:[]})).toThrow(SetupInputCode.InvalidInput);
  expect(()=>prepareSetupTargets({resources:Array.from({length:9},()=>doc)})).toThrow(SetupInputCode.InvalidInput);
  const result=prepareSetupTargets({resources:[{...doc,url:doc.url+'&resourcekey=synthetic-query-value'}]});
  expect(JSON.stringify(result)).not.toContain('synthetic-query-value');
  expect(JSON.stringify(result)).not.toContain('url');
 });
 test.each([null,[],{}, {resources:[null]},{resources:new Array(1)}, {resources:[{...doc,alias:''}]},{resources:[{...sheet,title:'x'.repeat(101)}]}].map(input=>({input})))('rejects malformed input without arbitrary values in the error',({input})=>{
  expect(()=>prepareSetupTargets(input)).toThrow(SetupInputCode.InvalidInput);
 });
});
