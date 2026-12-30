# Secretary OpenClaw bridge

For operator installation on an existing OpenClaw VPS, follow the
[Ciel setup tutorial](https://github.com/gdochadipa/ciel/blob/main/SETUP.md).
For agent-managed setup and model usage, install the separate
[Ciel skill](https://github.com/gdochadipa/ciel/blob/main/skills/ciel/SKILL.md)
as described there. The skill name is `ciel`; the plugin ID remains
`secretary-tools`. A skill supplies instructions, not runtime activation or access.

Owner-only plugin for registered Google Sheets, Google Docs and native reminders, with the legacy runtime verified against the actual **OpenClaw 2026.10.7** SDK. The isolated native permission host adapter targets **2026.12.3**; the dual peer range is package admission, not live qualification of every workflow. The 33 normal runtime factories use one loopback Rust Core for deterministic reads and controlled writes. Wedding-specific views/reports are optional domain profiles; general resource access uses `config/workspace.example.json`.

## Resource capabilities

| Capability | Tools and limits |
| --- | --- |
| Google Sheets | `sheets_list/describe/read/search` read registered views. Generic `grid` views preserve typed values within an operator-selected range of at most 10000 cells and require no wedding headers/formulas. Generic grids are read-only by default, with optional bounded writable_range for approved literal updates; existing explicit structured write schemas use `sheets_preview_change/append/update`. |
| Google Docs | `docs_list/describe/read/search` discover registered aliases, tab IDs and bounded body-text excerpts. Default 2000/max 10000 Unicode characters per read; cursor binds source fingerprint and registry version. Search accepts a case-sensitive literal query (<=256 UTF-8 bytes), optional tab ID and default 10/max 50 results, with bounded snippets and source-bound pages. Offsets are Unicode scalars in projected text, not Google edit indices. No Drive enumeration or model-selected document URL. |
| Docs edits | `docs_preview_change` supports `append_text` with `{text}` and `replace_text` with `{find,replacement}` for one exact case-sensitive match in a selected tab. `docs_apply` commits the approved operation ID. Tables, non-text objects, suggestions, headers/footers/footnotes and missing revisions disable edits; read coverage is body text, not layout. |
| Operation history | `operations_get_history` reads the shared Sheets/Docs journal; `sheets_get_history` remains a compatibility tool. An uncertain write requires operator reconciliation, never blind retry. |
| Optional profile | `reports_wedding` requires a registered wedding-cost view. It is not a general resource schema. |
| Native reminders | `reminders_create/list/get/reschedule/pause/resume/cancel/history` use supported native Gateway RPC, with separately qualified scheduler access. |

Docs provider JSON is capped at 2 MiB, projected text at 128 KiB across at most 100 tabs, tab nesting at 16. Insertion/replacement text is at most 8192 bytes; the find string is at most 2048 bytes and cannot span newlines. Forbidden control/private-use insertion characters are rejected. Full immutable previews remain subject to qualified, complete host display; these bounds are not a token/RSS guarantee.

## Owner and approval

`readOnlyRuntime` defaults false. With this opt-in profile, only the eight Sheets/
Docs read tools execute. The bridge reserves durable Core task quota before local
input validation or source access and returns the exact Core-counted model text.
Failed/retried reads consume calls; lost responses are never automatically resent.
An exhausted task emits one prepaid stop notice, then empty text until an operator
increases the budget or closes/creates a task. Recreating a tool or changing a
tool-call ID cannot reset counters. The separate operator bearer is never read by
this bridge profile. Native summaries, model completions, reminders and mutations
are disabled; `summaryMemoryEnabled:true` is rejected. Tool metadata declares
38 tools (including seven gated task tools, three setup tools and two opt-in permission tools), so a host must separately qualify its effective exposure/routing. This
option grants no startup admission or live host authority. See the
[budget protocol](../../contracts/read-task-budget.md).

`workspaceWriteRuntime:true` uses the same reserved budget for the eight business
read tools and preserves their exact Core-counted text and silent budget stops.
It cannot be combined with `readOnlyRuntime:true`. Legacy commit/approval tools
fail with `TASK_DISPATCH_REQUIRED`; qualified native tasks own workspace commits.
The business bridge does not capture the operator bearer in this profile.
`setupManagementEnabled:true` can coexist with workspace tasks when all three
task/transport qualification flags are true, or with all three false/omitted
while tasks remain disabled. Partial qualification is rejected. Scheduler and
summary-memory qualification remain disabled for setup management. These flags
compose plugin routing only; they do not replace protected Core admission,
resource consent or live qualification.

Trusted factory context supplies `requesterSenderId`, `senderIsOwner` and invocation guards. Tool inputs cannot supply actors, credentials, hosts or outbound destinations. Authority is checked before requests and after responses; revoked pending results cannot return data/cache previews. A dispatched mutation may already have occurred, so inspect/reconcile its outcome.

All runtime tools register through the pinned SDK's explicit version-2 factory
descriptor. Missing host invocation authority fails closed. The captured context
preserves the host's live owner predicate; tool cancellation also invalidates its
execution guard. Before dispatching each Core request, the bridge rechecks that
guard after request encoding, without an intervening await.

Approval callbacks additionally require matching live factory authority for the
exact tool, agent, session key and session incarnation, plus the hook's trusted
owner and cancellation signal. A host-supplied run ID narrows the lookup when
available. Rebuilt factories may share a lookup only when all have that same
run ID and requester; the callback retains and rechecks every selected guard.
The run ID is correlation, never authority. Older hosts retain singleton lookup;
missing run IDs cannot merge multiple factories. Missing, ambiguous, stale or
mismatched bindings block approval. The lookup retains at most 64 live bindings per host
API; it refuses additional bindings rather than evicting live authority. Retained
callbacks keep their original guard and cannot borrow a later invocation. These
bindings carry no task grant and impose no task countdown. New native invocations
must obtain fresh host authority; scoped task issuance/execution requires the separate opt-in profile below. The synchronous guard covers the plugin's Core-request dispatch,
not the subsequent provider send inside Core. Live owner routing, reset/new and
continuation provenance require separate host qualification.

The default entry also routes native `before_reset`/`session_end` notifications
into a shared per-API invocation guard. Exact ended session identities invalidate
retained tools and approval callbacks; delayed old-session notifications cannot
invalidate their successors. Host authority is still checked on every request:
SDK notifications are detached and cannot close every reset race by themselves.
No hook sends an owner decision, resets usage or retries a write. Qualified task
contexts may send exact metadata-only retirement through the adapter below. Revocation storage
is bounded to 4096 ended incarnations; overflow blocks further invocations until
plugin restart rather than forgetting old revocations. Supported Linux verification
passes using the actual SDK emitter tests in sra4HWst plus the corrected Workspace
fixture and all75 protected cases in WJbq61zd. Live owner/reset routing remains
unqualified.

The bridge defaults to `http://127.0.0.1:8787`, permits literal loopback HTTP only and rejects redirects. It reads distinct Core/operator bearers from `SECRETARY_CORE_TOKEN` and `SECRETARY_APPROVAL_TOKEN` lazily at invocation. Request limit 64 KiB, response limit 2 MiB, bridge timeout 5s; raw provider errors/tokens are omitted. Core remains authoritative for schema, immutable intent, actor/action binding, expiry, audit and single-use commit.

`approvalTransportQualified` defaults false and blocks Sheets commits and `docs_apply`. The registered `before_tool_call` hook presents the captured original preview and permits only allow-once/deny. The bridge waits for Core's successful approval acknowledgement before sending apply, including when the host does not await `onResolution`. Refusal, callback failure, expiry or revoked invocation authority blocks apply. A missing acknowledgement yields an unknown outcome; inspect Core history before continuing. Qualify owner-only routing, full rendering without truncation, callback ordering/failure behavior and restart handling in the actual host before enabling. No model `approved` flag is accepted.

The shared preview cache holds at most 64 captures/4 MiB serialized UTF-8 JSON per host API. Preview/approval activity removes expired captures; fresh captures evict oldest when needed. Re-fetch an evicted preview before opening another dialog. An already-open dialog retains its original one-shot snapshot outside the cache budget. No cleanup timer or personal-memory database is added.

Approval ordering barriers retain at most 64 entries until consumed or their original preview expires. A second pending dialog for the same operation is rejected. Waiting for acknowledgement is bounded by the remaining preview lifetime and 11 seconds; a late success after an unknown timeout does not automatically start a write. These barriers order requests; the Core journal remains the write authority.

Docs commits use Google's `requiredRevisionId`, explicit tab selection, one batchUpdate send and subsequent text observation. Concurrent changes detected before send become conflict; native revision rejection is a known failure and cannot be replayed. Accepted-but-lost response becomes uncertain; reconciliation observes the expected text without resending. Legacy Sheets journal JSON/digests are preserved by a defaulted resource-kind tag.

## Native scoped-task composition

The built module also exports `createNativeTaskClient` for trusted integration
code. It does not add model tools or activate production writes. This optional
client requires explicit transport qualification, current v2 owner context, a
real cancellation signal and `summaryMemoryEnabled:false`; native summary fencing
for memory-enabled composition uses the separate `createMemoryNativeTaskClient`
export. That client requires explicit summary-memory opt-in in both options and
host API, matching owner/private audience, local workspace/no-promotion policy,
and `coreToken` for Core history/source reads. It uses the existing note lock and
persists a stale operation fence before starting execute, rechecks memory authority
at the post-preflight confirmation, then refreshes after applied. Failed refresh
reports `summary_memory.status:refresh_failed` alongside the applied result;
uncertainty keeps its fence and never authorizes resend. This new composition's
supported SDK/Linux IO cases passed in AfTS4Z4B; all75 protected acceptance cases
passed in YW7DQYg5 on 2026-11-15 after the fixture timeout correction. The separate operator bearer is configuration,
never tool input. See [native protocol](../../contracts/task-native-transport.md).

Trusted host composition must install `registerNativeSessionLifecycle(api)`
during registration. Bind the raw client's context with
`bindNativeSessionInvocation(api, context, signal)`; the memory-aware client uses
this binding automatically. Both exports share the default model factories'
per-API lifecycle state. Lifecycle hooks do not terminate a previously accepted
provider effect or resolve its outcome.

Scope authorization uses one captured native owner decision. Core-owned task IDs,
digests/revisions and cumulative usage survive ordinary pauses. There is no task
countdown. Local acknowledgement barriers survive client recreation; lost grant
acknowledgement requires authoritative inspection. Each member waits for a Core
preflight challenge, rechecks native authority, then confirms exactly one effect.
Core rechecks its durable grant and persists an accepted-member receipt before
using the existing adapter/observer. A lost result or expired invocation cannot
authorize resend. The supported Linux/SDK/Core fixture and existing Google-only
regressions for the memory-disabled client passed on 2026-11-14. Normal model
task-tool/executor composition and live host qualification remain pending;
existing model tools retain their legacy flow.

## Native reminders and memory

`schedulerQualified` defaults false. Reminder create uses owner-scoped declaration keys, exact offset timestamps or numeric five-field cron (default Asia/Makassar), bounded paginated discovery and no blind retry after uncertain add. Updates forward the observed native configRevision. Discovery caps 200 jobs/page, ten pages and 2 MiB; malformed/nonadvancing cursors or duplicate IDs abort before mutation. Offset pages are not a transactional snapshot.

Jobs use main-session system events only with `deleteAfterRun:false`; completion and delivery evidence remain separate. Cancel disables and retains native identity/history with a description marker; explicit resume clears it. Repeated create reconciles retained canceled jobs without reactivation. Resume/reschedule reject changed payload/session/delivery routes; pause/cancel can still stop such jobs. Unknown revisions disable edits. Jobs deleted outside the bridge cannot be recovered. Native persistence, convergence and actual owner-only WhatsApp delivery remain T007.

Personal memory belongs to OpenClaw. The plugin registers no memory tools or preference store; native memory policy/permissions are qualified separately. Domain facts come from fresh registered sources. The dedicated runtime template keeps bounded native retrieval and explicit-saving safeguards, without granting shell/file writes to the model.

## SDK and verification

The entry uses public `defineToolPlugin`, TypeBox schemas and context factories. Extending the original register function preserves SDK authoring metadata and the approval hook. Metadata loading/factory construction needs no credential or runtime service. Strict type checks use the actual installed SDK, never substitute declarations.

From this package: `bun run check:types`, `bundle`, `build`, `validate`, `pack`. Build performs strict types, bundle and actual host build; pack also validates before producing the host archive. Node range `>=24.22.1 <25 || >=26.12.1`; qualified Node24.22.1/Bun1.2.21. Install actual frozen dependencies first. The SDK archive contains manifest, minimal package metadata and bundle; npm dry-run separately selects four files including README. Pack refuses existing output; retain/move it before producing another archive. No install/enable/reload/publish action is included.

[Local verification](../../README.md#verification) documents isolated reproduction. `bash scripts/verify.sh` checks Rust/operator/plugin/SDK behavior; `bash scripts/acceptance-all.sh` runs seven Google-only scenarios. `workspace` exercises real generic Sheets and Docs handlers, stateful Google revisions/lost responses and actual SDK registrations against a host registry fixture. Core is never a simulation member. These checks do not qualify live Docs scopes/permissions, actual approval UI, native Gateway or channels.

Current implementation/evidence is recorded in T023 (local notes, when available) and implementation status (local notes, when available). Production writes and capability flags remain off; no live document, spreadsheet, job, message or host configuration was changed.

Tab creation (T025): `sheets_preview_create_tab` takes `{operation_id,spreadsheet,title,rows,columns,headers?}` for an existing registered spreadsheet with explicit `create_tabs: true`. `sheets_create_tab` consumes its approved operation ID. Initial size is <=1000 rows, <=26 columns, <=10000 cells; optional headers are literal text. The complete preview binds the generated sheet ID, title, dimensions and access policy. The new tab remains unregistered/readable=false/writable=false; an operator must explicitly register bounded access afterward. Never create a new operation ID to work around uncertainty: inspect shared history and use operator reconciliation, which observes without another send. Committed flags stay disabled. See [capability bounds](../../contracts/openapi.yaml).

T027: registered grid views can opt into literal cell updates using an operator `writable_range` contained in their read range. Use `sheets_preview_change` action update, omit record_id, fields `{range,values}` for one complete rectangle <=100 cells; `sheets_update` commits its immutable approved operation. Null clears, `=` strings remain literal. Protected formula/merged/header/structured targets fail closed. No permission is granted by creating a tab. After ambiguity, use operation history and operator reconciliation; never resend. Shipped defaults stay off. See capability bounds for preview limits and the preflight race limitation.

Docs search example input: `{ "document": "notes", "query": "meeting", "limit": 10 }`. Supply tab_id to search one tab, or omit it to search all projected body tabs. Query matching is case-sensitive and literal. Results include bounded snippets, tab IDs/titles and match/snippet offsets; use the unchanged query/tab and returned cursor for the next page. Changed sources reject the cursor. The search tool does not require approval credentials or create an operation.

Optional case-insensitive search (T029): `{ "document": "notes", "query": "MEETING", "case_sensitive": false }` also finds Meeting/meeting. Omitted or true keeps the previous behavior. Unicode case folding preserves original display text and offsets; no normalization/accent removal is applied. Use the same mode and exact query spelling when paging. No approval token, write or new tool is needed.

For cross-document search, pass `docs_search` `{documents:["notes","reference"],query:"meeting",case_sensitive:false,limit:10}`. Select one to three distinct registered readable aliases explicitly; omit document/tab_id. Results have a global limit, each match identifies its document, and sources contains evidence for every selection. Pages follow selection/tab/text order; cursor binds all sources and the exact query/mode. A provider failure or four-second Core aggregate deadline returns an error without a partial page. Single-document input/cursor behavior remains compatible. No Drive discovery, index, new scope or write is added.

For selected Sheets search, use `sheets_search` `{targets:[{spreadsheet:"operations",view:"overview"},{spreadsheet:"archive",view:"overview"}],query:"meeting",limit:10}` and omit top-level spreadsheet/view. Select one to three distinct registered readable view pairs explicitly; each name is <=100 UTF-8 bytes. Query <=256 UTF-8 bytes uses existing Sheets literal lowercase matching across typed fields. Global pages default50/max100 records, add aliases per record and evidence for every selected view, and bind every source/target/query to the cursor. Overlapping distinct views may return the same cells separately. Each workbook is fetched once per request; provider/deadline errors or multi pages >128KiB reject the whole page, never truncate records. Single-view input/cursor remains compatible; no additional scope/discovery/write.

For a source-backed Docs summary, call `docs_read` `{document:"notes",mode:"summary_context",max_characters:6000}` and omit tab_id/limit/cursor. Core returns fair bounded tab excerpts S1..Sn, source evidence, scalar spans, continuation cursors and explicit projected-body coverage. OpenClaw's existing model composes the summary with citations and a source legend; no model service/credentials are added. Partial or empty context is disclosed, and source text/titles remain untrusted data. Legacy tab reads still work. See [Docs summary workflow](../../skills/report-assistant/SKILL.md); source skill guides are not automatically installed/qualified by the archive.

Selected Docs summaries: docs_read also accepts documents (1–3 distinct readable aliases) with mode summary_context, a global max_characters300–10000(default6000), source_id/context entries and aggregate coverage. Cite D1:S1 pairs; requests have a four-second Core deadline and fail as a whole. Single-Doc100–10000 and legacy tab reads remain compatible. Owner-requested short initial summary notes/seven-day logical expiry/fresh-read updates after applied edits are a native host workflow; see [memory guide](../../.agent/rules/memory.md). This archive installs no source skills, memory store or TTL job and grants no native memory/file permissions.

T038 native memory: operator option summaryMemoryEnabled (default false) enables per-Doc initial notes under the trusted agent memory/ciel-docs directory, via the actual SDK safe-root helpers and existing runtime.llm.complete. Host-only docs_read {document,mode:"discovery_summary",refresh?:boolean} uses dated seven-day discovery notes; ordinary source read/search and applied/history paths maintain them. This requires current owner-private local host authority, sandboxed=false and explicit memory-core dreaming.enabled=false; no policy/provider/fs grant is changed. Pending source outcomes stay fenced until observed reconciliation, and memory refresh failure is distinct from an applied write. The separate summary_memory text item reports persistence status while Core JSON remains compatible. See [native memory](../../.agent/rules/memory.md). Native effects are tested with supported Node24; run build before the Node factory tests. Generic native recall, physical erasure, target installation and live model quality/token counts remain unqualified.

T039 citable Sheets context: sheets_read {spreadsheet,view,mode:"summary_context",max_records?} returns a typed prefix of one registered view with R1..Rn references, original cell ranges, source evidence and explicit coverage. max_records1–100/default25; no limit/cursor in this mode. Complete packet<=64KiB, whole errors and four-second Core deadline. Legacy read/cursor remains compatible;26tools. The existing model generates source-grounded prose; no model endpoint, totals, source writes or Sheets memory is added. See [Sheets summaries](../../contracts/openapi.yaml).


## Scoped task tools (opt-in, default off)

The seven `tasks_*` tools connect model intent to the native task transport and
one-member executor. `tasks_propose` requests one owner decision for a bounded
objective, exact registered physical targets/mapping and finite operation count.
`tasks_resume` requests fresh confirmation after suspension/restart without
resetting usage. `tasks_inspect` observes retained scope/counts; `tasks_capture`
prepares one immutable literal-grid/unique-Docs-replacement member;
`tasks_execute` sends that member once through the native preflight/confirmation
protocol; `tasks_discard` retires unsent intent and `tasks_end` closes permission.
Clarify ambiguity, reserved owner decisions or scope expansion; ordinary in-scope
edits do not request another prompt. No five-minute task expiry is introduced.

Plugin `taskToolsEnabled`, `taskTransportQualified` and
`approvalTransportQualified` must all be true. Their defaults remain false;
`readOnlyRuntime` rejects all task tools. The normal Core binary requires the
separate `SECRETARY_WRITE_TASKS_ENABLED=true`, writes enabled, a state directory
and a stable `SECRETARY_DEPLOYMENT_ID`. Selecting this profile closes legacy
mutation/approval routes. Existing configuration examples keep it disabled.
The normal host tool allowlist must separately admit the task tools; the shipped
legacy allowlist grants no new task exposure.

Tools capture current native authority, wait for the exact grant ACK and use the
operator credential only inside trusted composition. Missing approval or changed
scope cannot execute a proposal. If grant ACK is lost, inspect the returned task
ID; after an unknown member outcome, inspect history/reconcile without resending.
`ok:true` still requires checking `data.state`. With summary memory enabled,
execution uses the existing note fence/refresh and returns `summary_memory`
separately from the source-write outcome. Supported Linux verification on
2026-11-15 passes the official SDK build/validation, 217 Rust tests/37 doctests,
107 Bun tests, 55 Node/SDK cases, all seven Google simulations and 75 protected
cases; all 219 recorded inputs remain unchanged. The model-tool/real-Core and
normal-startup Google task paths pass with synthetic owner/provider/model inputs.
Live owner/host/provider qualification remains separate. No service, Google write,
native job or outbound delivery is activated by these additions.


Ordinary model-run completion keeps scoped task permission: a fresh current owner
run in the same session continues with existing usage and no repeated scope prompt.
A delivered reset/end immediately revokes local tools and, for enrolled qualified
task contexts only, retires that exact Core context. Core retains an ended-context
receipt so a delayed proposal cannot recreate it. A successor waits for retirement
acknowledgement, then obtains its own bounded owner scope; old callbacks cannot
close the successor. This preserves pending/uncertain source and memory evidence.
A metadata failure blocks native task requests; a later current invocation may
retry metadata retirement without repeating a provider effect. Enrollment is
bounded to64 contexts, without eviction. Defaults/read-only registration does not
read operator secrets or send lifecycle requests. Trusted raw clients opt into
this coupling with `registerNativeTaskLifecycle` and `withNativeTaskLifecycle`.
Unenrolled opaque grants after Gateway restart need explicit operator recovery;
this extension does not infer old Gateway authority from descriptor strings.
The full Linux gate verifies continuation/retirement with actual SDK/Core and
simulated Google: ordinary turns use one scope decision; reset uses a new decision
for its successor, without clearing uncertain-source fences or resending writes.
All75 protected cases and the219-input unchanged-source check pass. Target/live
owner and command routing remain unqualified.

## Bounded native registry setup

`setupOnly` defaults false. In the explicit setup-only profile, the plugin exposes
only `ciel_setup_status`, `ciel_setup_preview` and `ciel_setup_apply`, and only to
`setupAgentId`. The native module reads `setupKeyFile` outside the agent workspace,
under current v2 owner authority; model arguments never supply paths/keys/actors.
A current owner-only configured private approval route, exact immutable preview and Core
approval ACK precede publication. The full changed resource diff must fit the
SDK's 512-character approval description; oversized prompts fail closed.

This separate configuration capability does not enable business tools, Google
writes, tasks, reminders, memory or qualification. Setup startup never constructs
a provider client. Use a newly verified 38-tool release and the [operator bootstrap](https://github.com/gdochadipa/ciel/blob/main/SETUP.md#bounded-native-setup).
The production state/profile transition remains separate; preserve the setup
journal and do not bypass source admission. See [protocol](../../contracts/registry-setup.md).

Admitted management (`readOnlyRuntime:true`, `setupManagementEnabled:true`) also
supports `ciel_setup_status {check:{kind,alias,view?}}`. This shares the existing
read-task budget and returns only charged model text. The successful Core receipt
can be acknowledged using `ciel_setup_preview {confirm_check:check_id}` and native
apply approval. First ordinary reads wait for that confirmation; repeat checks do
not reset it on unchanged targets. Google failure cannot be approved as a pass.
Read evidence never proves write access. Protected writes remain unavailable.


### Native permission conversation development

The distribution exports a nonblocking permission-conversation adapter for trusted
host composition. It supports Indonesian/English decision labels, complete bounded
summaries, a current-consent inspection menu and durable delivery/reply recovery.
The ordinary entry keeps it disabled unless `permissionConversation` is explicitly configured. Trusted registration may select
`sdk12: {routes, language}` for the concrete SDK 2026.12.3 host adapter (await its
registration promise before exposing the conversation), or supply
an injected `host` for the legacy integration. SDK12 requires genuine native
`reply_dispatch` custody, fresh owner policy and explicit private routes; older
hosts refuse that mode. Its observed sender uses version-pinned internal producer
guards on a public SDK API. Hook sender/session strings alone do not establish
owner authority. Sender startup loads the runtime without sending and is bounded separately from
the four-second proposal deadline. Live qualification remains pending. Trusted composition can supply the consent-only HTTP controller
using native-only `transport: {coreUrl?, key}`; each request rechecks the admitted
invocation and authenticates Core responses. See the
[controller contract](../../contracts/permission-controller.md). These exports do
not enable Google writes or replace the existing admitted runtime automatically.


Before local verification, also install the isolated SDK fixture with
`npm ci --prefix tests/openclaw-sdk12 --ignore-scripts --no-audit --no-fund` from
the repository root. The verifier checks both declaration sets and executes the
SDK12 host integration with a synthetic channel; it sends no live messages. See
the [conversation contract](../../contracts/permission-conversation.md) for exact
SDK coupling, authority and deadline boundaries.

The optional Core command `secretary-core service permissions --adopt-ledger`
requires Linux non-root identity with `NoNewPrivileges`,
`CIEL_PERMISSION_CONTROL_ENABLED=true`, `SECRETARY_OWNER`,
`CIEL_PERMISSION_AGENT`, `CIEL_PERMISSION_DEPLOYMENT`,
`CIEL_PERMISSION_TIMEZONE`, `SECRETARY_STATE_DIR`, and independently generated
`CIEL_PERMISSION_NATIVE_KEY` / `CIEL_PERMISSION_OPERATOR_KEY` (64 lowercase hex
characters each). Keep keys outside model configuration and agent workspaces;
the operator key must never reach the native conversation. Existing setup/write/
task/mock profiles must be disabled, and role keys must differ from existing
Core/approval/setup tokens. The listener binds only `127.0.0.1:8787`.

This command explicitly adopts the selected journal. Preserve its pre-adoption
backup: legacy profiles refuse the adopted journal, so switching the binary back
does not undo adoption. The installer and ordinary startup do not invoke it.
This consent-only composition does not load Google credentials or provide source,
task or legacy setup endpoints. Local integration tests do not qualify its Linux
protection or native host delivery; do not replace an active service with it as
an automatic upgrade step.


### Opt-in consent-only entry (SDK 2026.12.3)

The optional `permissionConversation` profile registers only
`ciel_permissions_propose` and `ciel_permissions_status` for its selected agent.
Omitting the profile preserves the existing tool/lifecycle registration. An
explicit malformed or disabled profile fails closed rather than falling back to
business tools. It cannot be combined with setup, source-read/write, task,
approval, scheduler or summary-memory capability flags.

```json
{
  "owner": "<configured-owner>",
  "coreUrl": "http://127.0.0.1:8787",
  "permissionConversation": {
    "enabled": true,
    "agent": "<configured-agent>",
    "deployment": "<configured-deployment>",
    "hostId": "<configured-host>",
    "keyFile": "/absolute/private/path/permission-native.key",
    "routes": [{"channel": "whatsapp", "account": "default", "conversation": "<private-owner-route>"}],
    "language": "en"
  }
}
```

The native service reads the key only during startup. The file must contain the
matching Core native-role key as 64 lowercase hex characters (optional newline),
be owned by the current OS user, have mode 0600, and have no symlink or hardlink.
Parent directories must be trusted and non-writable by other users (root-owned
sticky temporary directories are permitted). The key must be outside every agent
workspace resolved by the pinned SDK, including the service workspace. Those
workspaces must be resolvable at startup. Paths and keys never come from tool
arguments; the operator-role key is never read by this plugin.

Only a current external owner turn in the configured agent's owner-private audience
and exact private route can propose or inspect consent. The host must explicitly
supply `inputProvenance.kind = external_user`. SDK 2026.12.3 can omit this field.
Such turns are denied even when the sender is the owner. Verify provenance on
the intended channel before activation. The original owner reply
is captured separately through the SDK hook; a tool argument cannot provide a
decision, sender or inbound message ID. Configuration changes, shutdown and retained
tools retire their authority. Startup initializes the sender without sending;
a failed or stopped service cannot grant consent through model fallback.

Proposal/status results always include `execution_ready:false`. This profile
provides no Google/task execution, and local fixture checks do not qualify actual
WhatsApp delivery, Linux admission or live Google access. Installing it does not
adopt a journal or replace an existing service; those remain separately authorized
operations.
