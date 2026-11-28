# Configuration-only registry setup

This explicit profile manages read-only registrations in a fixed private
`registry.json` inside Core state. It constructs no provider client and exposes no
source, task, reminder, memory, credential or qualification mutation. One Core,
the same in-process command bus and the existing SQLite operation FSM are used.
Normal plugin runtime retains 33 factories; setup mode exposes only three, for
the selected owner agent. Authoring metadata declares all 36. Defaults are off.

## Owner workflow

- `ciel_setup_status {operation_id?}` returns the setup profile/current registry
  or observes one persisted operation. Resource IDs stay in the owner's context.
- `ciel_setup_preview {resources?,remove?}` accepts 1–8 combined explicit changes.
  New resources use owner-selected `https://docs.google.com` URLs and aliases.
  Native parsing removes URL query secrets, extracts IDs/gid and preserves zero.
  Sheets require an exact tab title and bounded A1 range, at most 10000 cells.
  Missing required information returns `needs_input` before privileged IO.
  Removals unregister aliases/views; they do not delete anything in Google.
- `ciel_setup_apply {operation_id}` requests native allow-once/deny approval of
  the stored immutable preview. Arguments cannot contain actors, decisions,
  paths, permission flags, keys or caller-chosen preview IDs.

Status/preview/apply check a current native v2 owner/agent/session before IO and
after responses. The current host configuration must still match the captured
setup identity/key path and contain one explicit owner WhatsApp approval target
for this agent. Bootstrap extends only the three named tools in the selected
agent policy and an existing global allowlist; other agents get no setup factory
and deny/provider policies remain effective. No shell/file/sudo policy is added. The distinct native
key file is regular, single-link, owner-only, outside the agent workspace and
under protected ancestors; credentials are never sourced from workspace.env.

The native hook fetches/captures the original complete Core preview. Its prompt
contains the exact changed resource fields and digest; unchanged registrations
are omitted and generated version refresh is disclosed. The pinned SDK permits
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

Private commands are Status, Preview with native-generated UUID/typed normalized
selection, Decide with stored digest/native decision, and Apply with ID only.
Other Core profiles reject Setup; this profile rejects every business command
and does not mount their routes. Successful envelopes are `{ok:true,data:...}`;
errors contain only sanitized codes. Command success can still carry conflict,
uncertain or known_failure; inspect actual operation state.

## Guards, effects and recovery

The journal binds exact owner/agent before recovery, rejecting foreign/legacy
operations, read-budget or task-bound state. Registry previews use a namespaced
request digest and the shared FSM. Fifteen-minute expiry applies to this single
configuration preview, not an iteration lease for source tasks. Old unexecuted
previews cannot apply after Core generation changes.

Publication requires wholly read-only valid before/after registries, preserves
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

## Operator boundaries and compatibility

The standalone installer `setup` command requires a newly verified 36-tool
release, an existing non-root OpenClaw user and an
unambiguous direct WhatsApp owner binding. Preparation leaves the plugin denied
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

Production admission and a controlled transition from setup-bound state remain
separate. Normal source startup refuses that journal. Do not delete/relabel rows,
clear IDs or discard recovery evidence to bypass admission. New Registry journal
tags also mean an older binary is not a rollback reader; preserve the pre-upgrade
private state backup and use an explicit operator migration/rollback procedure.
Local tests and package verification do not qualify live Google, approval/UI,
model, native scheduler, channel delivery or source runtime.
