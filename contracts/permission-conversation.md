# Native permission conversation adapter

This increment implements a trusted-composition conversation module, localized
renderers and durable delivery preparation. The ordinary entry requires explicit opt-in for the consent-only profile. The consent-only network controller is
specified in [permission-controller.md](permission-controller.md). Source
writes, jobs, host admission v2 and live qualification remain separate work.

## Trusted composition

The built plugin exports `NativePermissionConversation`,
`registerNativePermissionConversation` and `PermissionControllerError`.
Registration requires the actual plugin API, configured owner/agent/deployment/host
identity and either a native-only `PermissionController` or
`transport: {coreUrl?, key}` (never both). Choose exactly one host composition:

- `host: PermissionConversationHost` retains the injected host and `before_dispatch`
  integration for the legacy SDK 2026.10.7 baseline.
- `sdk12: {routes, language}` selects the concrete **2026.12.3 only** adapter and
  `reply_dispatch`. This mode returns a promise: **await registration before
  exposing the conversation or accepting decisions**. It initializes the SDK sender
  runtime through public context construction without calling `context.send`, before
  starting any proposal deadline. Configure one to eight distinct private routes for the selected
  host; language is `id` or `en`. Older or other host versions fail registration
  with `PERMISSION_HOST_UNSUPPORTED` before binding hooks.

Sender startup has a separate fifteen-second bound. Failed/timed-out startup binds
no decision hook and makes no Core request or channel send; retry requires a fresh
plugin instance. The instance is reserved while startup is pending, so duplicate
registration cannot race it. Legacy injected registration remains synchronous.
Duplicate/mixed registration is rejected. No model argument, source text or JSON
plugin configuration supplies native credentials or authority. The stock entry uses its own opt-in service lifecycle for proposal and status
tools, described below. Production activation and live qualification remain pending.

### Native custody and owner policy

Injected hosts must derive original inbound message identity/private route and
current native owner authority. The context has exactly one proof: the existing
native tool invocation, or message authority with owner/agent identity, a synchronous
`assertCurrent` and asynchronous `revalidateOwner`. Callers cannot manufacture this
proof from matching sender/session strings. Both checks run around asynchronous
effect boundaries. Async policy checks are included in the conversation deadline.

The SDK12 adapter captures `RawBody`, `MessageSid`, optional `ReplyToId`, original
agent/session/channel/account/private route and live `turnAdoption` custody from
`reply_dispatch`. It refuses missing custody or non-direct/non-message turns.
It uses public `resolveCommandAuthorizationAsync` against current host config and
original identity fields only: fixed admitted-owner symbols and `OwnerAllowFrom`
snapshots cannot substitute for fresh policy. `assertAuthorizedCurrent` is not an
owner-only predicate; `assertOwnerCurrent` is never set in this SDK release.

Native custody plus a private, non-logged config digest invalidates the captured
turn when configuration changes after admission. This is deliberately conservative:
even an unrelated config change requires a new turn. The digest is an invalidation
fence, not authorization, stored memory or a durable grant. It is never emitted.

### Delivery and lifecycle

The SDK12 sender uses public `sendDurableMessageBatch`; a queued dispatcher boolean
is never a Sent receipt. All returned results must have matching channels and valid
native message IDs before the last ID may correlate a reply. Unknown/lost ACK stays
unknown and the durable send claim prevents an automatic Ciel resend.

The sender also depends on version-pinned **internal producer guard options** on
that public API: `deliveryRetryOwner: 'caller'`, `onDeliveryAttempt`,
`onPlatformSendDispatch`, `assertDirectAdapterHandoff`. These guard current owner
and custody before physical handoff and leave retry ownership with Ciel. They are
not a portable stable SDK ABI; another SDK release requires renewed conformance
checks. Ambiguous-final retry is never enabled by this adapter.

Each conversation operation has a four-second deadline. The SDK12 bridge consumes
work at five seconds, before its six-second registered hook timeout, then retires
the captured frame so late completion cannot dispatch. At most 64 native frames
are retained; unsettled work retains its slot rather than freeing an unbounded
stream. Handled outcomes attempt host bookkeeping once even on timeout, and a
bookkeeping failure cannot reopen them to the model. Authenticated unquoted
no-proposal remains the sole ordinary-chat fallthrough after owner capture.
The injected legacy hook retains its six-second timeout. Ports must honor abort;
late completion is never evidence that Core rejected an action.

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
   distinction. New proposals have a 15-minute response window. Render the deadline
   stored by Core, including for proposals created under the prior window. Reject
   summaries above 4096 UTF-8 bytes rather than truncating scope.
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
The English prompt instructs the owner to reply to the summary with `approve`
or `deny`. OpenClaw handles its reserved `/approve` command separately.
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

Legacy integration tests use the locked SDK 2026.10.7 registry/hook runner.
Isolated `tests/openclaw-sdk12` uses an exact npm lock for 2026.12.3 and public SDK
owner resolution/sending, real SDK hook execution and actual Core HTTP/HMAC/SQLite.
Test-only loading exports the SDK's unchanged internal registry factory in memory;
a child-process scheduling fixture can delay only the SDK runtime's first load by
4.5 seconds to reproduce cold-start deadline loss (no SDK sender implementation is
replaced). The test requires the real positive case to run, then checks its outcome;
test internals select its hook/registry lifecycle. Production imports public SDK
modules only. Authorization loads lazily when the Node host adapter is invoked,
so the legacy built entry remains loadable in pinned Bun 1.2.21. Both source and
full verification include that built-entry load check. Native custody, routes and channel delivery are synthetic fixtures.
A separate child holds the first SDK state worker open past the proposal deadline.
It releases the worker, waits for the outbound call to settle, restarts Core
and cycles the plugin service in the same SDK process. Replay preserves unknown delivery with zero platform calls.
This injected fault tests recovery only. It does not establish startup latency.
The HTTP fixture's configurable owner is test-only, guarded and never a runtime
bypass. These results do not qualify live native owner/private ingress, platform
receipt identity, Linux protection or live Google access. Stock entry registration
and lifecycle are exercised separately by the opt-in fixture cases on SDK12. The package peer range admits both versions; it does not claim every
legacy workflow has been qualified on SDK12.


## Opt-in stock entry

The manifest and static metadata declare two additional tools while ordinary runtime
registration is unchanged when `permissionConversation` is absent. When explicitly
present, the exact SDK12 profile exposes only `ciel_permissions_propose` and
`ciel_permissions_status` to the selected agent. Mixed/invalid profiles fail closed.
The synchronous registration performs no key read; the native service loads a
private native-role key outside all SDK-resolved agent workspaces, initializes the
sender, and owns an abortable conversation lifetime. Stop/restart invalidates retained
action contexts. Configuration snapshots are rechecked at host authority boundaries.

Action contexts require live v2 invocation, current owner-private audience and an
external-user private route with explicit host provenance. Missing provenance denies access. They do not invent an inbound message identity; only
reply capture supplies a decision's original sender/text/message/reply-to. Tools
accept typed intent/resource IDs only and always report `execution_ready:false`.
No source/task/memory tools or legacy lifecycle hooks are registered in this profile.
The existing durable delivery claim, exact 15-minute Core expiry and immutable
receipt/replay semantics remain unchanged. VPS fixture and live qualifications are
separate from built-entry local integration.
