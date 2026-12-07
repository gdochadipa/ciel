import {test,expect,spyOn} from 'bun:test';
import {commitTools,createSecretary,secretaryModelText} from '../src/bridge';

const identity={requesterSenderId:'owner',senderIsOwner:true};
const reservation='11111111-1111-4111-8111-111111111111';
function workspace(){return createSecretary({owner:'owner',coreToken:'synthetic-business-token',approvalToken:'synthetic-operator-token',approvalTransportQualified:true,workspaceWriteRuntime:true});}
function packet(model_text:string):Response {
 return Response.json({result:JSON.parse(model_text),model_text},{headers:{'content-type':'application/vnd.ciel.read-budget+json','x-ciel-budgeted-result':'v1'}});
}
test('workspace reads reserve shared budget and retain the exact settled Core text',async()=>{
 const calls:string[]=[],text='{"ok":true,"data":{"value":1e+20,"text":"é🙂"}}';
 const fetch=spyOn(globalThis,'fetch').mockImplementation(async(input,init)=>{
  const path=new URL(String(input)).pathname;calls.push(path);
  expect(new Headers(init?.headers).get('authorization')).toBe('Bearer synthetic-business-token');
  if(path==='/v1/read-budget/reserve')return Response.json({grant:{id:reservation,rows:10,output_bytes:4096},model_text:''});
  if(new Headers(init?.headers).get('x-ciel-read-reservation')!==reservation)return Response.json({ok:false,error:{code:'read_budget_required'}},{status:403});
  return packet(text);
 });
 try {
  const result=await workspace().execute('sheets_list',{},identity);
  expect(result.ok).toBe(true);expect(secretaryModelText(result)).toBe(text);
  expect(calls).toEqual(['/v1/read-budget/reserve','/v1/tools/sheets_list']);
 }finally{fetch.mockRestore();}
});
test('workspace read budget exhaustion remains silent and never dispatches a source request',async()=>{
 const calls:string[]=[];
 const fetch=spyOn(globalThis,'fetch').mockImplementation(async input=>{
  calls.push(new URL(String(input)).pathname);return Response.json({grant:null,model_text:'',code:'read_budget_exhausted'});
 });
 try {
  expect(secretaryModelText(await workspace().execute('sheets_list',{},identity))).toBe('');
  expect(calls).toEqual(['/v1/read-budget/reserve']);
 }finally{fetch.mockRestore();}
});
test('workspace reads reject a foreign owner without budget or source IO',async()=>{
 const fetch=spyOn(globalThis,'fetch').mockRejectedValue(Error('unexpected request'));
 try{
  const result=await workspace().execute('sheets_list',{}, {...identity,requesterSenderId:'someone-else'});
  expect(secretaryModelText(result)).toBe('');expect(result.ok).toBe(false);
  expect(fetch).not.toHaveBeenCalled();
 }finally{fetch.mockRestore();}
});
test('workspace local validation settles an admitted read without source IO',async()=>{
 const calls:string[]=[],text='{"ok":false,"error":{"code":"invalid_input"}}';
 const fetch=spyOn(globalThis,'fetch').mockImplementation(async(input,init)=>{
  const path=new URL(String(input)).pathname;calls.push(path);
  if(path==='/v1/read-budget/reserve')return Response.json({grant:{id:reservation,rows:10,output_bytes:4096},model_text:''});
  expect(path).toBe('/v1/read-budget/local-error');
  expect(JSON.parse(String(init?.body))).toEqual({reservation,tool:'sheets_list'});
  return packet(text);
 });
 try {
  expect(secretaryModelText(await workspace().execute('sheets_list',{actor:'forged'},identity))).toBe(text);
  expect(calls).toEqual(['/v1/read-budget/reserve','/v1/read-budget/local-error']);
 }finally{fetch.mockRestore();}
});
test('workspace legacy commit paths cannot replace native scoped-task dispatch',async()=>{
 const fetch=spyOn(globalThis,'fetch').mockRejectedValue(Error('unexpected request'));
 try {
  const client=workspace(),input={operation_id:'synthetic-operation'};
  for(const tool of commitTools){
   await expect(client.prepareCommit(tool,input,identity)).rejects.toThrow('TASK_DISPATCH_REQUIRED');
   await expect(client.prepareApproval(tool,input,identity)).rejects.toThrow('TASK_DISPATCH_REQUIRED');
   await expect(client.execute(tool,input,identity)).rejects.toThrow('TASK_DISPATCH_REQUIRED');
  }
  expect(fetch).not.toHaveBeenCalled();
 }finally{fetch.mockRestore();}
});
test('one bridge cannot select both protected source profiles',()=>{
 expect(()=>createSecretary({owner:'owner',coreToken:'synthetic-business-token',readOnlyRuntime:true,workspaceWriteRuntime:true})).toThrow('INVALID_CONFIGURATION');
});
