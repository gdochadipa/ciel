# Permission-bound jobs (journal v2)

## Entry and adoption

Only a trusted in-process coordinator can submit
`Command::Permission(PermissionCommand::Job(...))`. The v1 HTTP controller
cannot deserialize it. Every response has `execution_ready: false`. This
interface records work and usage. It supplies no host proof, operation
approval, worker, execution lease or provider dispatch.

Use `Journal::open_job_bound` explicitly with the owner, agent and deployment
binding. This path can initialize a journal, adopt a compatible legacy journal
under the [ledger safeguards](permission-ledger.md), or back up and upgrade a
matching v1 journal. It checks the schema and binding on reopen. The v1
permission opener refuses v2. Preserve the pre-upgrade backup and the current
journal separately. Restoring older state loses later accounting and requires
offline reconciliation before any further work.

## Admission and identity

Supply `PermissionAuthority::with_job_policy` from trusted configuration.
Queue, reserve and resume require a current grant covered by that policy
for the physical file, principal, scope and expiry. The job scope must fit
the grant. Job limits must fit the operator ceiling. There are no default
ceilings. The open-job cap includes queued, running, paused and unknown jobs.
Inspection, cancellation and settlement remain available after expiry.

The caller must authenticate the private route and sender before queueing.
The binding, route, owner and message ID identify one objective. Supply only
a bounded operational description. Reordering selected tabs is equivalent.
Changing the objective, scope or limits under the same identity conflicts.
Each update supplies a unique request ID and expected revision. An exact
retry returns its historical checkpoint, even after newer updates or
revocation. Never use a replay as current authority.

## Scheduling and recovery

`Next` reports the running job or the oldest queued candidate by original
ordinal. It skips fenced files and jobs outside the current grant or operator
policy. A missing policy yields no queued candidate. An in-flight reservation
remains exclusive even after authority changes. `Inspect` reads current state. Reservation rechecks eligibility in
the write transaction. A job may follow a continuous chain of unchanged
renewals. The original limits and usage survive rebind and resume.

One reservation can run at a time. Reserve an action, intent digest and
estimated cost before work. Account separately for read calls, write
attempts, rows, bytes, changed cells, recovery calls and active milliseconds.
Writes require recovery capacity up front. An oversized request pauses
without reserving. A checkpoint must name the pending reservation. It charges
observed excess without refunding the estimate. An overrun pauses further
work. Resume cannot clear an overrun or refill counters.

Cancelling an idle job ends it. Cancellation with pending work, an uncertain
outcome or restart during a reservation leaves the job unknown and blocks
new reservations on that file. Preserve the charge and reconcile the same
reservation with independent evidence. Never resend on restart. A definitive
checkpoint after cancellation ends the job as cancelled. Scheduling and
restart reject disagreement between the queue head and latest checkpoint.
