# Permission ledger foundation (v1)

This is the first implementation slice of reusable spreadsheet permission. It is
an internal Rust controller interface. The optional consent-only HTTP composition
and explicit adoption command are specified in
[permission-controller.md](permission-controller.md); neither is a model tool or
live source-admission profile. Upgrading the binary does not adopt a journal or
activate this interface. The native conversation module is described in
`permission-conversation.md`; qualified host admission/delivery, host admission v2,
and provider execution remain separate work. The optional internal
[job ledger](permission-jobs.md) requires explicit v2 adoption.

## Composition and trust

`Journal::open_permission_bound(directory, binding)` explicitly adopts one private
journal for a configured owner, agent and deployment. `permission_ledger(binding)`
implements the application port. `PermissionAuthority::new(ledger, timezone)` uses
Core time and a configured IANA owner timezone. `CommandBus::new_permissions`
composes this controller without a provider client or mutation coordinator.

`PermissionLedger::begin` returns a permission-specific transaction after obtaining
write ownership and validating the persisted binding/schema. The application then
samples Core time, loads current facts, invokes domain policy, persists named
`PermissionUpdate` effects and commits once. Dropping an unfinished transaction
rolls it back; the adapter retains journal ownership through its lifetime.
Domain code owns renewal, replacement, principal-change revocation, correlation,
calendar/grant construction and clock policy. SQLite owns queries, row integrity,
serialization and atomic persistence. The transactional storage interface is for
trusted application code, never a model-facing repository or authorization API.

`Command::Permission` accepts a closed `PermissionCommand` shape. Legacy HTTP
and model-tool decoders do not expose it; legacy buses reject it. The permission
bus rejects source reads, mutation, task, setup and legacy approval commands.
Inspection reports consent status separately from `execution_ready: false`.

All callers of this internal controller are trusted. Route shape, `private: true`
and a matching sender string do **not** authenticate a host or user by themselves.
The future native boundary must authenticate controller roles and derive current
owner/private route/message/delivery facts from real host metadata. Never expose
register, delivery or decide as model-authored requests. No native or live channel
qualification is claimed by the library integration tests.

## Lifecycle

| Command | Contract |
| --- | --- |
| register | Operator configuration supplies a physical Sheets ID, principal identity, alias and display name. Principal is an identity, never credential material or a file to open. Alias collisions fail. Metadata-only changes retain identity; principal changes revoke the previous epoch. |
| propose | Creates one immutable preview per private route, valid for 15 minutes. Existing previews retain their stored deadline. Request ID is an internal idempotency key, not authority. Same request replays without moving dates; changed reuse conflicts. Explicit replacement cancels its predecessor and requires a reply to the new summary. |
| delivery | Records immutable native delivery evidence tied to the exact proposal and scope digests. Only observed `sent` evidence can correlate acceptance. `unknown`/`failed` never become invented sent delivery. Unknown may also reserve an attempt before native IO. At most 16 delivery records per proposal bound correlation work. |
| decide | Recognizes exact supported-language decision labels below, ignoring case and surrounding Unicode White_Space (Rust str::trim; BOM is excluded). Quoted, negated or additional words fail recognition. Same inbound identity and original request bytes replay one receipt; changed content conflicts. |
| inspect_proposal | Read immutable proposal, state and bounded delivery records; no decision or renewal. |
| prepare_delivery | Claim one unknown delivery reservation before native send, atomically; existing evidence prevents automatic retry. |
| inspect | Returns recorded current consent, its immutable grant and expiry. This is not source/provider readiness or an execution permit. |
| revoke | Advances the resource epoch, clears the current head and cancels pending previews atomically. Historical grants and receipts remain; replaying a past accepted receipt cannot restore authority. |

Decision labels currently support two languages:

| Language | Allow | Deny |
| --- | --- | --- |
| Indonesian | `setuju` | `tidak` |
| English | `allow`, `approve`, `yes` | `deny`, `reject`, `no` |

The native presentation must choose the prompt and decision labels according to
the user's language; these are equivalent labels for the same internal
`OwnerDecision::Allow`/`Deny`. Text recognition accepts both supported languages
without guessing intent from longer sentences, fuzzy spelling or model translation.
An otherwise valid word without authenticated owner, current proposal correlation
and observed sent delivery cannot create a grant. Additional languages require an
explicit, reviewed label mapping and corresponding behavior tests. Native rendering
and user-language selection remain part of the pending native-adapter slice.

A proposal stores the configured timezone; requests cannot choose it. Acceptance
uses time sampled after acquiring the journal write transaction, not message
arrival time before lock contention. Three calendar months clamp a nonexistent day
to month-end. A DST overlap selects the earlier instant; a gap advances to the
first valid second within a two-day search limit. The independent 93-day absolute
guard is a calendar safety ceiling, not a fixed-day duration or host-policy lifetime.
Renewal creates another immutable grant and conditionally advances the head from
the exact base. It does not extend an existing row or reset usage.

The first unambiguous pending proposal can accept an unquoted decision after known
sent evidence. Following any earlier proposal in that route, the owner must reply to
the intended summary. No UUID entry is required of a human. An explicit reply to
an old delivery never selects the newest pending proposal. A stale head or epoch
cannot authorize a new grant. A receipt describes a **past decision**, not current
permission; use current head/epoch inspection before deriving future authority.

## Scope and policy

A scope contains typed action classes and either all existing/future tabs of one
physical spreadsheet or at most 64 explicit gid/range selections. Gid zero is
valid; duplicates and malformed ranges fail. Selection ordering is canonical.
Read access is required for the observation-based management package. Tab creation
requires all-tabs scope. Scope identity excludes display names and unrelated
registry versions, and includes configured identity, physical file, principal,
epoch and rule version 1. Rule version 1 never includes external-file/URL/script
references, sharing changes or file deletion. The action enum is consent taxonomy,
not an advertisement that every provider adapter is already implemented.

## Journal and migration

The versioned schema is `src/infrastructure/journal/permissions/v1.sql` in Core.
Freeze it after publication; append a reviewed migration for later versions rather
than editing the version-1 digest. A singleton binding scopes the whole journal;
resource/proposal/grant rows cannot cross to another owner, agent or deployment.
The first slice installs only permission/version/binding/audit tables. Job,
reservation, observation and notice tables are not speculative empty placeholders.

Existing populated journals must have recognized matching owner, agent and
deployment bindings and retained evidence format. Foreign/unqualified state fails
before permission adoption. A coherent SQLite `VACUUM INTO` backup is created in
the private journal directory, with an exclusive generated filename and mode 0600,
before the permission schema transaction. Backup files are not deleted on failure.
The new schema/version/binding/audit commit atomically. Existing operations,
digests, applied probes and read counters are retained; interrupted applying
operations use existing observation-only recovery. Do not restore a pre-adoption
backup to bypass the new binding.

After adoption, legacy/setup/read-only startup and legacy operation/task/budget
attachment paths fail closed. Removing one binding table does not make remaining
permission tables a legacy journal. Unknown versions/digests fail rather than
silently adopting a future or partial schema. Foreign keys are enabled on every
connection. Registration, proposals, decisions, grants, heads, receipts and audit
links use the existing journal pool and lock; no new daemon or operation FSM exists.

Stored payloads are closed typed JSON, at most 32 KiB, with digest/column checks
for authority-bearing records. Decision, grant, head, proposal resolution and audit
are one transaction. A commit/transport failure may be unknown: retain the original
inbound identity and inspect/replay that same decision, not a new approval or grant.
This idempotence is local SQLite behavior, not external exactly-once delivery.

Core stores only operational identity, consent and receipts here. Personal learning
remains OpenClaw-owned. No credential bodies, provider source packets or raw reply
text are retained in these new permission tables. Observed clock regression blocks
authority instead of extending stored dates.

## Verification boundary

Public command-bus integration tests use real SQLite, deterministic trusted clocks
and synthetic metadata. They cover lifecycle, replay/restart, calendar/DST, source
identity, replacement/delivery ambiguity, revocation, queued replies, audit/schema
rollback and historical evidence/counter preservation. They do not qualify native
sender proof, private-channel delivery, host admission, provider writes or the
complete agentic MVP. Those gates remain mandatory before live activation.

Calendar API reference: [Chrono checked month arithmetic](https://docs.rs/chrono/latest/chrono/naive/struct.NaiveDateTime.html#method.checked_add_months)
and [chrono-tz local-time resolution](https://docs.rs/chrono-tz/0.10.4/chrono_tz/enum.Tz.html).
