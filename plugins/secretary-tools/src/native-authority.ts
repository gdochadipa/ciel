import type {OpenClawPluginToolContext} from 'openclaw/plugin-sdk/plugin-entry';

type Conversation = {agentId?:string;sessionKey?:string;sessionId?:string};
type Requester = Conversation & {runId?:string;requester?:{senderId?:string;senderIsOwner?:boolean};abortSignal?:AbortSignal};
// Newer hosts correlate rebuilt catalogues by run; older hosts omit this field.
type Invocation = OpenClawPluginToolContext<2> & {runId?:string};
type Binding = {tool:string;context:Invocation};
const MAX_BINDINGS=64;
function fail(code:string):never {throw new Error(code);}

/** Capture host fields once, preserving the host's live owner predicate. */
export function bindNativeInvocation(context:OpenClawPluginToolContext,signal?:AbortSignal):Invocation {
 const assertion=context.assertInvocationCurrent;
 if(typeof assertion!=='function')fail('NATIVE_AUTHORITY_REQUIRED');
 return {
  ...context,
  get senderIsOwner(){return context.senderIsOwner;},
  assertInvocationCurrent(){
   if(signal?.aborted===true)fail('INVOCATION_EXPIRED');
   assertion();
  },
 };
}

function sameConversation(left:Conversation,right:Conversation):boolean {
 return left.agentId===right.agentId && left.sessionKey===right.sessionKey && left.sessionId===right.sessionId;
}
function complete(context:Conversation):boolean {
 return [context.agentId,context.sessionKey,context.sessionId].every(value=>typeof value==='string' && value.length>0 && value.length<=512);
}
function current(context:Invocation):boolean {
 try {context.assertInvocationCurrent();return context.senderIsOwner===true;}
 catch {return false;} // Unusable bindings are discarded, never treated as authority.
}

/** Bounded lookup of live host closures; these entries are neither task grants nor model input. */
export class NativeApprovalAuthority {
 private bindings:Binding[]=[];

 remember(tool:string,context:Invocation):void {
  this.bindings=this.bindings.filter(binding=>current(binding.context));
  if(!complete(context) || !current(context))return;
  if(this.bindings.some(binding=>binding.tool===tool && binding.context===context))return;
  // Refuse new lookup authority at capacity; never evict a live prompt's binding.
  if(this.bindings.length>=MAX_BINDINGS)return;
  this.bindings.push({tool,context});
 }

 capture(tool:string,request:Requester):Invocation {
  if(!complete(request) || request.abortSignal===undefined)fail('NATIVE_AUTHORITY_REQUIRED');
  if(request.runId!==undefined && (typeof request.runId!=='string'||request.runId.length===0||request.runId.length>512))fail('NATIVE_AUTHORITY_REQUIRED');
  this.bindings=this.bindings.filter(binding=>current(binding.context));
  const matches=this.bindings.filter(binding=>binding.tool===tool && sameConversation(binding.context,request) && (request.runId===undefined || binding.context.runId===undefined || binding.context.runId===request.runId));
  const [binding,...remaining]=matches;
  if(binding===undefined)fail('NATIVE_AUTHORITY_UNAVAILABLE');
  if(remaining.length!==0 && (request.runId===undefined || matches.some(other=>other.context.runId!==request.runId || other.context.requesterSenderId!==binding.context.requesterSenderId)))fail('NATIVE_AUTHORITY_UNAVAILABLE');
  const context=bindNativeInvocation(binding.context,request.abortSignal);
  const senderId=request.requester?.senderId;
  const senderIsOwner=request.requester?.senderIsOwner;
  // A run id only selects host closures. Keep every selected closure as an
  // intersection of authority: rebuilding cannot replace or revive a prompt's
  // captured invocation, and correlation without live owner authority grants nothing.
  const contexts=[context,...remaining.map(other=>bindNativeInvocation(other.context,request.abortSignal))];
  return {...context,get senderIsOwner(){return contexts.every(candidate=>candidate.senderIsOwner===true);},assertInvocationCurrent(){
   for(const candidate of contexts){
    candidate.assertInvocationCurrent();
    if(candidate.senderIsOwner!==true || senderIsOwner!==true || senderId!==candidate.requesterSenderId)fail('OWNER_REQUIRED');
   }
  }};
 }
}
