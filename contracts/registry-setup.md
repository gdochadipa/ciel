# Configuration-only registry setup

The explicit setup-only profile manages requested resource permissions in a fixed private
`registry.json` inside Core state. It constructs no provider client and exposes no
source, task, reminder, memory, credential or qualification mutation. One Core,
the same in-process command bus and the existing SQLite operation FSM are used.
Normal plugin runtime retains 33 factories; setup mode exposes only three, for
the selected owner agent. Admitted read-only runtime may explicitly enable
`setupManagementEnabled` to expose the same management tools alongside business
tools. An independently admitted workspace runtime may also enable management
with `workspaceWriteRuntime:true` and `readOnlyRuntime:false`. Its native-task
flags (`taskToolsEnabled`, `taskTransportQualified`, `approvalTransportQualified`)
must be either all true or all false/omitted; partial qualification is rejected
before setup IO, including on current-config rechecks. Scheduler and summary
memory remain disabled for managed setup. Workspace business reads use the same
durable read-budget protocol; legacy commits cannot substitute for scoped native
tasks. Authoring metadata declares all 38, including two separate opt-in permission tools. Defaults are off. Plugin composition
does not itself admit the host, qualify transport or activate source writes.

## Owner workflow

- `ciel_setup_status {operation_id?,cursor?,check?}` observes one persisted operation or
  returns a permission menu page (at most 20 rows). Cursor and operation ID are
  and check are mutually exclusive. Cursors bind desired bytes and the admitted snapshot;
  changed state rejects stale pagination. Resource IDs stay in the owner's context.
- `ciel_setup_preview {resources?,remove?}` accepts 1–8 combined explicit changes.
  New resources use owner-selected `https://docs.google.com` URLs and aliases.
  Native parsing removes URL query secrets, extracts IDs/gid and preserves zero.
  Sheets require an exact tab title and bounded A1 range, at most 10000 cells.
  Missing required information returns `needs_input` before privileged IO.
  Removals unregister aliases/views; they do not delete anything in Google.
- Optional `permission` is `read_only` or `read_write`. Fresh targets default to
  read-only; omission on an identical saved target preserves its existing grant.
  Changed physical identities/view definitions do not inherit grants. Explicit
  read-write uses the registered range unless a contained `writable_range` is
  selected. `create_tabs` is separate and true requires explicit read-write.
- Alternatively `ciel_setup_preview {activate:[...]}` selects 1–8 saved aliases
  (spreadsheet selectors optionally choose a view) for a separate immutable owner
  activation request. It cannot mix new registrations/removals/permissions. The
  candidate retains still-registered admitted reads and adds only the selected
  read access. Saved RW permissions remain unchanged; the exact approved
  after-image strips Docs writes, tab creation and grid write grants before
  strict readonly validation. No provider IO, privilege change or runtime start occurs.
  Selected structured views reject the entire request with
  `setup_activation_unsupported_view`; the menu identifies them with
  `read_activation_supported:false`. Select supported views explicitly; active
  siblings remain usable. Nothing is silently omitted or converted to a grid.
- In admitted management, `ciel_setup_status {check:{kind,alias,view?}}` performs
  one actual read diagnostic of an admitted registered target. It shares the
  operator-created active read task and cumulative budget with ordinary reads.
  There is no model-selected task ID or counter reset. Sheets require one view
  unless only one is registered. Setup-only cannot perform this command.
- `ciel_setup_preview {confirm_check:"CORE_RECEIPT_UUID"}` prepares the owner's
  acknowledgement of a successful recent read test, independently of activation
  consent. Pass that operation to the same native apply workflow. Failed, stale,
  superseded or rebound evidence cannot be confirmed as successful.
- `ciel_setup_apply {operation_id}` requests native allow-once/deny approval of
  the stored immutable preview. Arguments cannot contain actors, decisions,
  paths, runtime qualification flags, keys or caller-chosen preview IDs.

Status/preview/apply check a current native v2 owner/agent/session before IO and
after responses. The current host configuration must still match the captured
setup identity/key path/channel and contain one explicit private owner approval target
for this agent. Bootstrap extends only the three named tools in the selected
agent policy and an existing global allowlist; other agents get no setup factory
and deny/provider policies remain effective. No shell/file/sudo policy is added. The distinct native
key file is regular, single-link, owner-only, outside the agent workspace and
under protected ancestors; credentials are never sourced from workspace.env.

The native hook fetches/captures the original complete Core preview. Its prompt
contains the exact changed resource fields and digest; unchanged registrations
are omitted and generated version refresh is disclosed. Resource aliases and
view names appear as exact map keys rather than repeated fields; renaming one
still displays removal of the old selector and addition of the new selector.
Preview data and its digest remain unchanged. The pinned SDK permits
512 description characters: larger diffs are rejected, never truncated. Only
allow-once/deny are accepted. Apply waits for the successful exact Core approval
ACK even if the SDK only notifies resolution. Denial, timeout, cancellation,
failed ACK, stale owner/route or changed invocation cannot grant publication.
Already-applied replay is an observation with no new approval/effect.

## Private loopback protocol

`GET /v1/setup/challenge` returns process-generation UUID and proof. The proof is
HMAC-SHA256 over `ciel.setup.server.v1\0`, generation, NUL, configured owner, NUL,
configured agent. Owner/agent are not disclosed by the unauthenticated challenge.
The native client verifies this proof before sending a command. The 256-bit
setup key is encoded as 64 lowercase hex characters and used as those UTF-8 bytes
by both implementations; it is separate from source and source-approval tokens.

`POST /v1/setup` accepts at most 32 KiB of strict duplicate-key-free JSON:

```json
{
  "generation": "11111111-1111-4111-8111-111111111111",
  "nonce": "22222222-2222-4222-8222-222222222222",
  "agent_id": "owner-agent",
  "command": {"action": "status"}
}
```

`x-ciel-setup-proof` is lowercase hex HMAC-SHA256 over
`ciel.setup.request.v1\0` followed by the exact raw request bytes. Authentication
precedes decoding. Generation/agent must match; each fresh native nonce is
consumed once in a non-evicting 4096-entry per-generation cache. Capacity fails
closed. Responses to accepted requests authenticate
`ciel.setup.response.v1\0`, request nonce, NUL, decimal HTTP status, NUL, exact
response bytes in the same header. Invalid authentication has no signed response.
The client verifies status/body proof before decoding and permits no redirects or
automatic command retry. Its aggregate request deadline is ten seconds.

Private commands are Menu, Status, CheckAccess, Preview/PreviewActivation/
PreviewConfirmation with native-generated UUID/typed selection or stored receipt,
Decide with stored digest/native decision, and Apply with ID only. An explicitly admitted read-only bus can attach configuration management;
other source profiles reject Setup. Setup-only rejects every business command
and does not mount their routes. Successful envelopes are `{ok:true,data:...}`;
errors contain only sanitized codes. Command success can still carry conflict,
uncertain or known_failure; inspect actual operation state.

## Guards, effects and recovery

The journal binds exact owner/agent before recovery, rejecting foreign/legacy
operations, read-budget or task-bound state. Registry previews use a namespaced
request digest and the shared FSM. Fifteen-minute expiry applies to this single
configuration preview, not an iteration lease for source tasks. Old unexecuted
previews cannot apply after Core generation changes.

Publication requires valid before/after registries, preserves
unrelated data and never transfers grants to rebound identities. A fingerprint
of exact observed before bytes binds apply. Commit applying before the effect.
The fixed publisher holds its private state directory, rejects unsafe/link/alias
files, bounds reads to one MiB, writes an exclusive private temporary file,
synchronizes it, rechecks before bytes, renames and synchronizes the directory.
The journal lock serializes Ciel writers; no filesystem CAS against concurrent
root/operator edits is claimed. Known pre-publication failures send no effect;
rename-attempt/observation/completion ambiguity stays uncertain or applying.

After ambiguity, observation synchronizes the file/directory and compares exact
intended current registry/version, without rewriting it. A matching current
after-image resolves applied; a different current registry resolves conflict for
this configuration-only fulfillment. This is not historical Google-send evidence
or an assertion that root can never change the registry. New intent is blocked
until an ambiguous predecessor is resolved. Startup recovery never resends.

Activation requests use action `request_source_activation` in the same journal.
Apply validates the saved before fingerprint and records the approved request;
it never publishes a registry or sends a provider request. `activation_requested`
with state applied means recorded consent only. Interrupted recording is resolved
from retained intent without claiming runtime/provider success. Registration
approval and activation request approval cannot be interchanged.
New previews include a digest-bound `saved_permissions` snapshot for selected
resources/views, separate from their narrowed activation after-image. Historical
previews without that field retain their original shape and digest.
Native approval states that activation is read-only, saved permissions are
unchanged and writes remain inactive/untested. A specific request to activate
editing must be reported as unavailable, not silently converted to read activation.
Legacy previews and digests remain immutable. A legacy activation after-image
containing write grants cannot receive a new native approval: prepare a fresh
readonly preview and obtain a new owner decision. Never transform an approved
after-image during admission.

## Protected setup to read-runtime adoption

An optional protected manifest `setup_transition` selects exact agent,
activation request UUID and required `management_key_file`. The registry must
equal that applied activation request's complete after-image and remain strictly
read-only. Existing protected qualification, independent review, promotion and
separately authorized startup are still required. The selector and key-file
authority are included in the effective binding. Secret key contents/hashes are
not included in evidence; the Core copy is read only after authority checks and
must be distinct from business/operator tokens.

Journal adoption transactionally retains the setup binding, creates the exact
owner/agent/deployment/source binding, and records immutable adoption history and
audit. Initial adoption rejects legacy/task/foreign state and unresolved setup.
Exact restarts preserve read-task accounting. Fresh reviewed snapshots may
advance in the same generation without resetting counters; reusing an earlier
adopted request is rejected. On restart an already adopted snapshot can recover
unfinished setup management and expose status reconciliation without resending.
Legacy open and unselected read-only open continue to reject setup-bound state.

Source and setup protocol routes share one bus/listener/journal. The admitted
registry remains immutable while desired registrations are staged. The read-only
Google adapter checks current saved registration before source dispatch and
result delivery. Removal, rebinding or changed/narrowed read definitions deny
the affected old request; additions cannot enlarge the admitted source snapshot
or OAuth scopes. Other registered sources remain usable. A transient publisher
pins state identity without retaining an unregistered runtime descriptor; existing
protected descriptor checks are unchanged.

The menu separates configured permission, admitted read snapshot, write testing
and current connectivity. Provider diagnostics expose finite status/category/
guidance, never raw provider bodies; 403/404 explanations retain uncertainty.
Protected write admission and disposable write qualification remain pending.
Saved read-write grants may coexist with an independently approved narrower read
snapshot; the grants themselves can never pass read-only admission.

### Durable read checks and owner confirmation

CheckAccess reserves and claims ordinary read quota, reads only its chosen Doc or
view, validates source identity/projection, rechecks saved scope and persists only
UUID/time, target definition, source fingerprint or sanitized failure code. Source
contents and credentials are not retained. The response emits only budget-settled
model text; exhausted tasks stop before Google IO and repeat the stop silently.
A fresh diagnostic failure can be reported without inventing an approval success.

PreviewConfirmation references one successful current receipt, no older than
fifteen minutes. Its immutable before/after, principal scope hash, target and
fingerprint bind a Registry `confirm_source_check` operation. Approval cannot
change a failed result into passed. Applying is committed before acknowledging;
acknowledgement and its audit are one local transaction. Lost completion is
resolved by inspecting that metadata, without another provider read or mutation.
Restart preserves evidence and charged counters; another Google principal cannot
reuse the old test/acknowledgement even when owner/agent are unchanged.

Managed ordinary reads wait for this first successful-test acknowledgement.
Diagnostic probes remain available within admitted scope and the existing read
budget. The menu reports awaiting_confirmation until then. Later diagnostics
update current read-test results independently of saved owner acknowledgement;
unchanged targets need no repeated permission decision. Removing/rebinding or
changing the read definition fences the old target before dispatch and delivery.
Write grants remain independent; every read receipt reports write_test not_checked.
The legacy profile and unmanaged read-only profile retain their existing gates.

## Operator boundaries and compatibility

The standalone installer `setup` command requires a newly verified 38-tool
release, an existing non-root OpenClaw user and an
unambiguous direct owner channel binding. Preparation leaves the plugin denied
and disabled. A missing dedicated Core account/private directories are prepared;
existing ownership is checked rather than rewritten. Only explicit `--activate-setup` starts the zero-provider profile,
authenticates its proof and requests plugin enablement; it does not enable boot
startup. Trust/install-policy blocks stay terminal. Existing foreign approvals,
permissions, registries, active service, journal profiles and service overrides
require explicit reconciliation. No credential body is read or printed.

The operator-generated protected setup drop-in resets production ExecStartPre
and selects `service setup` on the same unit. This is not production startup
without preflight: the entry independently requires non-root/NoNewPrivileges,
private state, explicit setup selection and disabled source/task/mock writes.
Normal serving refuses setup selection. Production unit/preflight files stay
unchanged; no `qualified:true` record is generated.

Production admission remains separate from setup approval. Only explicitly
selected, protected read startup adopts that journal. Do not delete/relabel rows,
clear IDs or discard recovery evidence to bypass admission. New Registry journal
tags also mean an older binary is not a rollback reader; preserve the pre-upgrade
private state backup and use an explicit operator migration/rollback procedure.
Local tests and package verification do not qualify live Google, approval/UI,
model, native scheduler, channel delivery or source runtime.
