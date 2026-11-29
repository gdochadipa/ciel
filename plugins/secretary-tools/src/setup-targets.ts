/** Normalize owner-selected resource URLs before privileged setup planning. */
export enum SetupInputCode {
 InvalidInput='SETUP_INVALID_INPUT',
 InvalidUrl='SETUP_INVALID_URL',
 InvalidSheetId='SETUP_INVALID_SHEET_ID',
 SheetIdConflict='SETUP_SHEET_ID_CONFLICT',
 InvalidRange='SETUP_INVALID_RANGE',
 DuplicateTarget='SETUP_DUPLICATE_TARGET',
 TargetConflict='SETUP_TARGET_CONFLICT',
}

export class SetupInputError extends Error {
 constructor(readonly code:SetupInputCode){super(code);this.name='SetupInputError';}
}

export type ResourcePermission='read_only'|'read_write';
type DocumentTarget={kind:'document';alias:string;id:string;permission?:ResourcePermission};
type SpreadsheetDraft={kind:'spreadsheet';alias:string;id:string;view:string;sheet_id?:number;title?:string;range?:string;permission?:ResourcePermission;writable_range?:string;create_tabs?:boolean};
type SpreadsheetTarget=SpreadsheetDraft & {sheet_id:number;title:string;range:string};
export type SetupTarget=DocumentTarget|SpreadsheetTarget;
type MissingField={resource_index:number;fields:Array<'sheet_id'|'title'|'range'>};
export type SetupTargetsResult=
 | {status:'ready';resources:SetupTarget[]}
 | {status:'needs_input';resources:Array<DocumentTarget|SpreadsheetDraft>;missing:MissingField[]};

const MAX_RESOURCES=8;
const MAX_GRID_CELLS=10000n;
const encoder=new TextEncoder();
function fail(code=SetupInputCode.InvalidInput):never {throw new SetupInputError(code);}
function isRecord(value:unknown):value is Record<string,unknown> {
 return value!==null && typeof value==='object' && !Array.isArray(value);
}
function record(value:unknown):Record<string,unknown> {
 if(!isRecord(value))fail();
 return value;
}
function keys(value:Record<string,unknown>,allowed:readonly string[]):void {
 if(Object.keys(value).some(key=>!allowed.includes(key)))fail();
}
function text(value:unknown,max:number):string {
 if(typeof value!=='string' || value.length===0 || value.length>max || encoder.encode(value).length>max || /[\u0000-\u001f\u007f]/u.test(value))fail();
 return value;
}
function name(value:unknown):string {
 const result=text(value,100);
 if(!/^[A-Za-z0-9_-]+$/u.test(result))fail();
 return result;
}
function sheetId(value:unknown):number {
 if(typeof value!=='number' || !Number.isSafeInteger(value) || value<0)fail(SetupInputCode.InvalidSheetId);
 return value;
}
function permission(value:unknown):ResourcePermission|undefined {
 if(value===undefined)return undefined;
 if(value!=='read_only'&&value!=='read_write')fail();
 return value;
}
function selectedUrl(value:unknown,kind:'spreadsheet'|'document'):{id:string;url:URL} {
 const raw=text(value,2048);
 let url:URL;
 try {url=new URL(raw);}catch {return fail(SetupInputCode.InvalidUrl);}
 if(url.protocol!=='https:' || url.hostname!=='docs.google.com' || url.port!=='' || url.username!=='' || url.password!=='')fail(SetupInputCode.InvalidUrl);
 const type=kind==='spreadsheet'?'spreadsheets':'document';
 const match=new RegExp(`^/${type}/(?:u/[0-9]+/)?d/([A-Za-z0-9_-]{1,200})(?:/|$)`,'u').exec(url.pathname);
 const id=match?.[1];
 if(id===undefined)fail(SetupInputCode.InvalidUrl);
 return {id,url};
}
function urlSheetId(url:URL):number|undefined {
 const values=[...url.searchParams.getAll('gid'),...new URLSearchParams(url.hash.slice(1)).getAll('gid')];
 if(values.length===0)return undefined;
 if(values.length>2 || values.some(value=>!/^\d{1,16}$/u.test(value)))fail(SetupInputCode.InvalidSheetId);
 const parsed=values.map(value=>sheetId(Number(value)));
 const first=parsed[0];
 if(first===undefined)fail(SetupInputCode.InvalidSheetId);
 if(parsed.some(value=>value!==first))fail(SetupInputCode.SheetIdConflict);
 return first;
}
function column(value:string):bigint {
 let result=0n;
 for(const character of value)result=result*26n+BigInt(character.charCodeAt(0)-64);
 return result;
}
function rectangle(value:unknown):string {
 // Match the Core's 10000-cell read limit; Core revalidates the full registry.
 const raw=text(value,64).toUpperCase();
 const match=/^([A-Z]{1,8})([1-9][0-9]{0,14})(?::([A-Z]{1,8})([1-9][0-9]{0,14}))?$/u.exec(raw);
 const startColumn=match?.[1],startRow=match?.[2];
 if(startColumn===undefined || startRow===undefined)fail(SetupInputCode.InvalidRange);
 const endColumn=match?.[3]??startColumn,endRow=match?.[4]??startRow;
 const width=column(endColumn)-column(startColumn)+1n,height=BigInt(endRow)-BigInt(startRow)+1n;
 if(width<=0n || height<=0n || width*height>MAX_GRID_CELLS)fail(SetupInputCode.InvalidRange);
 return `${startColumn}${startRow}:${endColumn}${endRow}`;
}
function spreadsheet(input:Record<string,unknown>):SpreadsheetDraft {
 keys(input,['kind','alias','url','view','sheet_id','title','range','permission','writable_range','create_tabs']);
 const selected=selectedUrl(input.url,'spreadsheet');
 const fromUrl=urlSheetId(selected.url);
 const explicit=input.sheet_id===undefined?undefined:sheetId(input.sheet_id);
 if(fromUrl!==undefined && explicit!==undefined && fromUrl!==explicit)fail(SetupInputCode.SheetIdConflict);
 const result:SpreadsheetDraft={kind:'spreadsheet',alias:name(input.alias),id:selected.id,view:input.view===undefined?'overview':name(input.view)};
 const gid=explicit??fromUrl;
 if(gid!==undefined)result.sheet_id=gid;
 if(input.title!==undefined)result.title=text(input.title,100);
 if(input.range!==undefined)result.range=rectangle(input.range);
 const selectedPermission=permission(input.permission);
 if(selectedPermission!==undefined)result.permission=selectedPermission;
 if(input.writable_range!==undefined){
  if(selectedPermission!=='read_write')fail();
  result.writable_range=rectangle(input.writable_range);
 }
 if(input.create_tabs!==undefined){
  if(typeof input.create_tabs!=='boolean'||(input.create_tabs&&selectedPermission!=='read_write'))fail();
  result.create_tabs=input.create_tabs;
 }
 return result;
}
function complete(target:SpreadsheetDraft):target is SpreadsheetTarget {
 return target.sheet_id!==undefined && target.title!==undefined && target.range!==undefined;
}
function unique(targets:Array<DocumentTarget|SpreadsheetDraft>):void {
 const names=new Map<string,string>(),sources=new Map<string,string>(),views=new Set<string>();
 for(const target of targets){
  const alias=target.alias,source=target.id;
  if((names.has(alias)&&names.get(alias)!==source)||(sources.has(source)&&sources.get(source)!==alias))fail(SetupInputCode.TargetConflict);
  names.set(alias,source);sources.set(source,alias);
  const key=target.kind==='document'?alias:`${alias}:${target.view}`;
  if(views.has(key))fail(SetupInputCode.DuplicateTarget);
  views.add(key);
 }
}

/** Pure preparation: no credentials, filesystem, provider calls or access grants. */
export function prepareSetupTargets(value:unknown):SetupTargetsResult {
 const request=record(value);keys(request,['resources']);
 const inputs=request.resources;
 if(!Array.isArray(inputs) || inputs.length===0 || inputs.length>MAX_RESOURCES)fail();
 const resources=Array.from(inputs,(item:unknown):DocumentTarget|SpreadsheetDraft=>{
  const input=record(item);
  if(input.kind==='spreadsheet')return spreadsheet(input);
  if(input.kind!=='document')return fail();
  keys(input,['kind','alias','url','permission']);
  const selectedPermission=permission(input.permission);
  return {kind:'document',alias:name(input.alias),id:selectedUrl(input.url,'document').id,
   ...(selectedPermission===undefined?{}:{permission:selectedPermission})};
 });
 unique(resources);
 const ready:SetupTarget[]=[],missing:MissingField[]=[];
 for(const [resource_index,target] of resources.entries()){
  if(target.kind==='document'||complete(target)){ready.push(target);continue;}
  const fields:MissingField['fields']=[];
  if(target.sheet_id===undefined)fields.push('sheet_id');
  if(target.title===undefined)fields.push('title');
  if(target.range===undefined)fields.push('range');
  missing.push({resource_index,fields});
 }
 return missing.length===0?{status:'ready',resources:ready}:{status:'needs_input',resources,missing};
}
