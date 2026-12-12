# Native permission conversation adapter

This increment implements a trusted-composition conversation module, localized
renderers and durable delivery preparation. It does not activate natural-language
approval in the ordinary plugin entry. The consent-only network controller is
specified in [permission-controller.md](permission-controller.md). Source
writes, jobs, host admission v2 and live qualification remain separate work.

## Trusted composition

The built plugin exports `NativePermissionConversation`,
`registerNativePermissionConversation` and `PermissionControllerError`.
Registration requires the actual plugin API plus explicit configured
owner/agent/deployment/host identity, either a native-only `PermissionController`
or `transport: {coreUrl?, key}` (never both), and a
qualified `PermissionConversationHost`. Duplicate registration is rejected.
No JSON configuration, model argument or source text supplies those dependencies.

`PermissionConversationHost.capture` must derive original inbound message identity,
private route, owner predicate and current native invocation from actual host
metadata. It declines other users/agents and unrelated contexts. The invocation's
live owner predicate, assertion and abort signal remain mandatory. A hook callback
with matching sender/session strings alone cannot satisfy this contract.

The inspected SDK 2026.10.7 and 2026.12.3 `before_dispatch` contracts omit the full
owner/currentness authority required here. This module does not fabricate those
fields, read internal claiming-hook symbols or use `message_received` observation
as approval. A concrete qualified host adapter remains required before production
use. The optional HTTP controller authenticates both directions and binds each
request to that admitted invocation; it does not establish host authority. The
stock entry never calls this registration.

The registered SDK `before_dispatch` hook has a six-second timeout. Each adapter
operation has a four-second deadline, rechecks native authority after awaits and
before controller/host effects, and consumes uncertain submissions before model
fallthrough. The controller and delivery adapters must honor their abort signal.
Late completion can remain unknown; it is never evidence that Core rejected it.

## Controller and Core commands

`PermissionController` is native-only and has narrow propose, proposal inspection,
delivery preparation/recording, decision and current-consent inspection methods.
Its implementation must authenticate Core responses and distinguish an exact
verified `permission_proposal_not_found` from network/authentication uncertainty.
The public hashes verified by this module are integrity checks, not authentication.
Do not put controller credentials or a generic decision tool in model metadata.

The existing internal Rust command bus gains two commands:

| Command | Behavior |
| --- | --- |
| inspect_proposal | Return immutable proposal, raw proposal state and at most sixteen delivery records ordered by delivery ID. It does not approve, renew or send. |
| prepare_delivery | In the existing held transaction, claim the first delivery only when no delivery record exists and the proposal is pending/unexpired. Return claimed=true with an immutable unknown-delivery record, or claimed=false when delivery evidence already exists. |

The preparation ID is deterministically derived from the proposal identity under
its own digest domain. A committed preparation does not prove any send occurred.
Unknown includes a reserved attempt that may never leave the process. Only a later
observed sent receipt with a native message ID can correlate owner acceptance.
The version-1 schema and stored types do not change. Existing sent-delivery limits,
replay, expiry, epoch/head checks and old-profile denial remain in force.

## Proposal turn

1. Validate current native owner/agent/deployment/private context, then decode the
   finite model intent: resource/request IDs, typed scope and explicit renew/replace.
   Intent cannot carry an actor, native proof or controller role.
2. Inspect current consent. Reuse an identical active scope when this is not an
   explicit renewal/replacement; never create another prompt or slide expiry.
3. Persist the immutable proposal. Verify the returned target/scope, resource and
   proposal digests against the expected configured binding and intent.
4. Render the complete Indonesian or English summary: one physical file, Google
   identity, tabs/actions, three calendar months, exact reply deadline and readiness
   distinction. Reject summaries above 4096 UTF-8 bytes rather than truncating scope.
   Retain exact Core range bytes, including leading zeros, rather than changing
   the scope digest. A range alone exceeding that byte budget is a display-limit
   refusal (`PERMISSION_SUMMARY_TOO_LARGE`); it does not invalidate stored consent.
5. Atomically prepare delivery before host IO. A lost claim ACK/restart/retry or
   another adapter cannot automatically resend a potentially attempted summary.
6. Ask the host to send once. Record its observed sent/unknown/failed result under
   another immutable delivery ID. A lost delivery ACK remains unconfirmed; inspect
   the retained intent rather than creating a replacement or resending.
7. Finish the turn without waiting for the owner's later decision.

## Reply turn and status

Only the original inbound content's exact supported labels are eligible:
Indonesian setuju/tidak; English allow/deny, approve/reject and yes/no. Case and
surrounding Unicode White_Space normalize for recognition, matching Rust str::trim.
BOM is not whitespace for this contract. Original request bytes still
bind durable Core replay. Quotation, negation, extra text and source/model text
are not decisions.

Owner/agent/deployment/private route, original text, message identity and reply-to
are supplied by qualified host capture. At most64in-flight decision barriers are
retained per conversation module; duplicate same-message/same-content work shares
the acknowledgement. Changed same-ID content cannot borrow another decision.
Live barriers are not evicted to admit more work.

Core remains authoritative for scope correlation and receipt replay. Only a
verified no-proposal result for an unquoted message may decline to ordinary chat.
An attempted/uncertain decision is consumed, never reinterpreted by a model or
reissued with a fresh ID. Duplicate/restart delivery uses the same inbound identity
and Core receipt; it cannot create a second grant or move its dates.

After a decision, inspect its exact proposal and current resource consent before
reporting permission/expiry. A past accepted receipt is not current authority;
revoked/expired/new-head state remains independent. A four-second timeout or lost
ACK reports checking, never a false rejection or success. No provider write is
performed by any conversation operation.

## Menu and verification limits

The inspection menu accepts zero to eight distinct configured resource IDs, reads
current Core state and renders human labels, scope, expiry, calendar timezone and
execution readiness in the captured user's language. It does not grant, revoke or
renew. It contains no user-entered UUID instructions or advertised action buttons
that the module cannot handle.

Native integration tests load the built plugin and actual locked SDK registry/hook
runner and use a disposable guarded stdio fixture around the real Rust command bus
and SQLite journal. The ignored Rust fixture is explicitly executed by Node tests;
it is not a production runtime mode or unauthenticated HTTP endpoint. Native host
owner/currentness and channel delivery are synthetic. These results establish
local behavior only, not a usable live host adapter, authenticated network roles,
real channel delivery, Linux protection or live Google authority.
