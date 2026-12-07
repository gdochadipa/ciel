# Protected workspace write admission

`service start-workspace --manifest FILE --gateway-plan FILE --plugin-dir DIR
--promotion FILE --write-policy FILE` is distinct from `start-readonly`.
The existing readonly manifest/qualification/promotion proves only read authority.
An additional administrator-controlled policy explicitly permits bounded tests
and conditional editing. It never proves a Google write succeeded.

The loader holds and rechecks the policy using the same root-owned, no-ACL file
and ancestor rules as other protected inputs. `ciel.workspace.write-policy.v1`
requires `readonly_binding` matching the complete existing effective host/release/
Gateway binding, `scope` matching the owner/agent/deployment/Google-principal read
check context, positive `issued_at`, a future `expires_at` at most 30 days later,
and `registry`. The registry must narrow to the exact admitted read registry when
write grants are removed. Structured views remain unsupported. A JSON object or
plugin boolean alone supplies no host admission. Every write checks current host
and policy expiry; policy replacement fences the held runtime. Existing service
and plugin defaults remain disabled.

Read and workspace admission use the same once-read machine identity within one
protected snapshot. Recomputing the effective binding revalidates held inputs;
it never reacquires a readable machine-id handle, rereads its body, adopts another
identity or relaxes the loader's duplicate-input guard. This reuse grants no write
authority.

## Source state invariant

Editing is usable only when all of these match the current physical target/view,
Docs tab or grid write area, action family, principal and permission epoch:

1. Independent protected write authority and current saved read/write permission.
2. Applied owner consent for conditional activation of this exact editing scope.
3. An exact disposable probe approved by native owner routing and observed applied.
4. An applied owner acknowledgement explicitly confirming success and activating
   that scope. Repeating confirmation on unchanged active evidence returns unchanged.

Execution remains in the existing operation FSM. Probe metadata links normal
operation IDs to consent and confirmation; it contains no provider bodies. Existing
operation evidence remains under the journal's existing retention rules. Read-test
results never qualify writes. Applied source effects do not imply acknowledgement.
Failed, conflicting or unresolved writes cannot be confirmed into success.

## Supported flow

Use the existing three native setup tools. Model inputs contain no credential,
actor, path or provider operation ID. Native code generates immutable IDs.

- `ciel_setup_preview {activate_write: {kind:"document",alias:"notes",tab_id:"t.0"}}`
  or an exact spreadsheet alias/view prepares conditional consent. Apply with the
  ordinary native owner approval/ACK barrier.
- `ciel_setup_preview {test_write: {activation_id,change}}` proposes one exact
  small replacement or literal cell value. Sheets requires one empty cell inside
  the saved write area; a null/empty marker is rejected, and gid zero is valid. Docs requires a unique owner-designated
  disposable marker. Preview never writes.
- `ciel_setup_apply` waits for the exact owner decision to be acknowledged by Core.
  Core commits applying before source dispatch, rechecks source revision and
  permission, and checks authority again after OAuth preparation before sending.
- `ciel_setup_status {operation_id}` observes unresolved results without a resend.
  Accepted responses require a matching reread. Report the actual state; raw
  provider bodies are never returned. A replacement probe cannot bypass unresolved
  source effects on that physical file, including earlier ordinary task members.
- `ciel_setup_preview {confirm_write: probe_id}` prepares the separate success
  acknowledgement. It completes previously approved conditional activation only
  for this scope. Ordinary editing still uses existing bounded native tasks.

Probe outcomes leave the marker in place. Cleanup is a separate exact preview
and owner decision. Append, formulas, create-tab, batch Docs replacement and
structured-table mutations are unavailable through the protected write profile.
The initial implementation bounds retained probe attempts to 64 in the same
journal; attempts and existing read/task usage are never reset by a restart or
principal rotation. Permission epochs fence old consent after revoke/regrant.

## Startup and recovery

The workspace entry explicitly adopts the same owner/agent/deployment journal,
retaining readonly/setup bindings, source receipts, operations, history and budget
counters. Ordinary `JournalWriteTasks::open` still refuses readonly journals.
Applying source operations recover to reconciliation; no startup path resends a
provider effect. Ordinary readonly startup does not silently downgrade a journal
that already contains workspace-write state.

Configure the selected native agent with `setupManagementEnabled:true`,
`workspaceWriteRuntime:true`, `readOnlyRuntime:false` and the existing private
setup route/key. Native task transport requires its independent qualification.
Saved permission changes, source tests and approval-channel qualification remain
separate evidence. No installation, local test or simulator enables a live host.
