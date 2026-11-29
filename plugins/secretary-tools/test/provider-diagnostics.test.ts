import {test,expect,spyOn} from 'bun:test';
import {createSecretary} from '../src/bridge';

test('owner receives safe Google status guidance without upstream prose',async()=>{
 const fetch=spyOn(globalThis,'fetch').mockResolvedValue(Response.json({ok:false,error:{
  code:'google_http_403',message:'synthetic-private-provider-message',diagnostic:{guidance:'synthetic-private-guidance'},
 }},{status:502}));
 try {
  const result=await createSecretary({coreToken:'synthetic-token',owner:'owner'}).execute('sheets_describe',{spreadsheet:'notes'},{senderIsOwner:true,requesterSenderId:'owner'});
  expect(result).toMatchObject({ok:false,error:{code:'google_http_403',diagnostic:{provider:'google',http_status:403,category:'access_denied'},retryable:false}});
  expect(JSON.stringify(result)).not.toContain('synthetic-private');
 }finally{fetch.mockRestore();}
});
