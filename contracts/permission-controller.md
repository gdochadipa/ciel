# Permission controller transport v1

This consent-only profile runs one existing Core command bus and permission SQLite
journal. It mounts no provider, task, legacy approval or source-write route. It is
not a qualified OpenClaw host adapter or execution profile. Existing startup and
plugin defaults remain unchanged.

## Closed roles and authentication

Two independently provisioned 64-character lower-case hex keys belong to native
and operator composition. They must differ. Native permits propose, inspect,
inspect_proposal, prepare_delivery, delivery and decide. Operator permits register,
inspect, inspect_proposal and revoke; it cannot submit owner decisions or delivery.
Neither key belongs in model arguments or tool metadata. A model/Core or legacy
approval/setup key must not be reused. Key encoding does not establish entropy.

`GET /v1/permissions/{native|operator}/challenge` returns a process UUID and a
role-specific HMAC-SHA256 proof. Native composition validates this proof against
its configured owner/agent/deployment before submitting any request.

`POST /v1/permissions/{native|operator}` accepts at most 32 KiB of strict JSON:
`{generation,nonce,binding:{owner,agent,deployment},command}`. Unknown/duplicate keys
are rejected. Verify the exact bytes before decoding. The HTTP route selects the
role; a request cannot choose another role through JSON. UUID nonces are one-use,
with a finite 4096-entry budget per role/process and no eviction. Capacity requires
an operator restart, preserving the durable journal and permission dates.

All HMAC inputs use the existing setup-channel convention: UTF-8 key text and
NUL-delimited identity components. Domains are distinct from setup:

- server: `ciel.permission.server.v1\0` + role + `\0` + generation + `\0` + owner + `\0` + agent + `\0` + deployment;
- request: `ciel.permission.request.v1\0` + role + `\0` + exact request bytes;
- response: `ciel.permission.response.v1\0` + role + `\0` + generation + `\0` + nonce + `\0` + decimal HTTP status + `\0` + exact response bytes.

Request/response proofs use `x-ciel-permission-proof`. Responses are bounded to
32 KiB, no-store JSON. Authentication/decoding/replay failures are unsigned and
cannot establish a Core application outcome. Accepted commands return signed
`{ok:true,data}` or signed `{ok:false,error:{code}}` with the corresponding status.
Only an authenticated application 404 with `permission_proposal_not_found` may
allow the conversation's unquoted ordinary-chat fallthrough. An unsigned 404,
invalid proof, changed status/body/nonce or transport error remains unknown.

## Recovery and scope

No automatic HTTP retry. A lost response may follow a committed decision. An
explicit later call uses a fresh transport nonce and the same durable operation or
inbound identity, letting Core replay the original result without renewing consent.
A new process generation refuses earlier transport frames. Public scope digests
remain integrity checks, not transport authentication.

The client permits only numeric loopback HTTP destinations, refuses redirects,
bounds bytes/deadlines, observes cancellation, and keeps keys inside native closures.
Each admitted conversation binds fresh owner/currentness checks to its client.
Await owner revalidation after the challenge and before POST, then assert native
custody synchronously immediately before dispatch. A timed-out async check cannot
authorize a late POST. A shared
transport configuration must not retain authority from an earlier invocation.
The conversation accepts this transport as an alternative to its existing trusted
controller port. Its real owner/private/currentness admission remains mandatory.

The explicit `service permissions --adopt-ledger` entry additionally requires
`CIEL_PERMISSION_CONTROL_ENABLED=true` and the existing non-root Linux/no-new-privs
control identity. It reads configured binding/timezone/role keys from operator
process environment, opens/adopts the selected private permission journal and
listens on 127.0.0.1:8787. Competing setup/write/task/mock profiles are refused.
Journal adoption precedes listener binding: a bind failure can leave the journal
adopted with its pre-adoption backup retained. Check journal state before changing
profiles after any startup error. This command is not run by installation, upgrade
or ordinary plugin startup.
Live migration/activation and protected Linux qualification are separate gates.
