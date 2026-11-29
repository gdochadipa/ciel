# Ciel project memory

Updated 2026-11-29. One project memory shared by the workspace and GitHub. Start with
[AGENTS.md](../AGENTS.md); optional local progress notes contain operator evidence.
This summary does not grant runtime authority or establish live qualification.

## Current checkpoint

Source checkpoint: `761bd7cf3a7e358da70828086ed555a122064f63`.
Read diagnostics and durable owner acknowledgement are implemented and verified.
The full setup/write workflow remains incomplete; see Remaining work below.

The accepted Linux run matched 263 frozen source hashes and passed the locked
verifier, SDK build/validation, seven Google simulations and 77 protected cases.
It included 51 Python tests, 159 Bun tests, 62 actual SDK Node tests, 7 contract
tests and 9 new Core source-check tests; Rust formatting and all-target Clippy were clean. These are
local/simulated results, not evidence of VPS/Google/approval-channel qualification.
LOW review found no new concrete Standards issue; protected write work remains open.

## Features and boundaries

| Area | Implemented behavior | Boundary |
| --- | --- | --- |
| Sheets / Docs | Registered bounded reads, search and cited summaries; generic resources with an optional wedding profile | Registered scope, Google ACL and read budget apply |
| Controlled edits | Immutable grid/Docs/tab previews, exact approval, conflict checks and durable recovery | Existing local/simulated paths; protected production write admission remains unfinished |
| Tasks | Approved bounded objectives/operations, retained counters/history, restart suspension and scoped resume | No repeated permission question within unchanged scope; qualified host transport required |
| Reminders | Bridge to OpenClaw's native scheduler; separate execution/delivery status | Live scheduler/channel qualification required |
| Native memory | Opt-in short discovery summaries, seven-day logical expiry and stale fencing after uncertain edits | OpenClaw owns personal memory; no physical deletion or measured token savings claimed |
| Installation | Commit/hash-bound staging, verification and inactive installation | Installation does not activate production or qualify the host |

## Latest setup and read workflow

- `ciel_setup_status`, `ciel_setup_preview`, `ciel_setup_apply` manage bounded
  resource registration. Setup-only exposes these three tools; explicitly managed
  read runtime also retains business factories. Product/skill Ciel; plugin ID
  `secretary-tools`. Existing OpenClaw configuration is preserved.
- Multiple Docs/Sheets register from URLs; Sheets gid=0 is valid. Missing tab/range
  information is requested before privileged IO; explain spreadsheet bounds plainly.
- Save explicit read_only/read_write choices, contained write areas and a separate
  create_tabs grant. Reuse unchanged choices; Google Editor ACL grants no extra
  Ciel permission. Saving a write grant is not write admission.
- Resource & permissions menu uses 20-row pages. Pending additions stay separate
  from admitted access. Revocation/rebinding fences the affected target; unchanged
  confirmed sources remain usable.
- Activation request approval records consent separately from registration.
  Protected readonly adoption preserves setup history, principal binding and budget.
- Real read checks share the operator-created task/budget. Durable receipts contain
  metadata/fingerprints, never source contents or credentials. Safe Google status
  and remediation preserve ambiguity, including 403/404.
- First managed ordinary reads require native owner acknowledgement of a successful
  current test. Exact preview digest and Core approval ACK bind the decision.
  Restart and rechecks reuse consent for unchanged principal/target/view. Failed,
  stale or rebound evidence cannot be approved into success. Read never proves write.

## Remaining work

1. Distinct protected write/probe admission without weakening readonly validation.
   Preserve the same Core, command bus, journal, owner/agent and cumulative budgets.
2. Exact approved writes on an owner-selected disposable target/area, observed
   results and separate successful-write acknowledgement. Accepted responses need
   source observation; ambiguous writes reconcile without another provider send.

Target-specific live qualification and explicit activation remain separate from
this development work. Production write/transport/scheduler/memory defaults stay off.

## Entry points and efficient continuation

- Setup/user workflow: [SETUP.md](../SETUP.md), [protocol](../contracts/registry-setup.md),
  [AI skill](../skills/ciel/SKILL.md). Use saved permission choices; ask only about
  ambiguity or scope expansion. Supported private channels are not limited to WhatsApp.
- Core coordination: [setup](../services/secretary-core/src/application/setup.rs),
  [read checks](../services/secretary-core/src/application/source_checks.rs),
  [read gate](../services/secretary-core/src/application/source_gate.rs).
- Persistence: [check journal](../services/secretary-core/src/infrastructure/journal/source_checks.rs).
- Native tools: [setup tools](../plugins/secretary-tools/src/setup-tools.ts).
- Read this summary, then search the owning code with rg; load history only for a
  specific missing fact. Keep current notes short instead of appending repeated logs.
- Reuse evidence for unchanged hashes; run required checks for actual changes.
  New Rust changes require fmt, Clippy and relevant tests. Approved test seams are
  public Core API/CLI, actual locked SDK and Google HTTP simulations; review baseline
  ee0cec0, LOW effort. Local success does not qualify live behavior.

Other working docs,
PROGRESS.md, GLOSSARY.md, planning/interview notes and raw logs remain local unless
separately named for publication. Keep credentials and private target IDs out of Git.
