# Ciel

Ciel is a lightweight personal secretary for OpenClaw: an owner-only TypeScript
plugin, one loopback Rust Core, one in-process command bus and a durable SQLite
operation FSM. Registered Google Sheets and Docs are general capabilities; the
wedding workbook is an optional domain profile. OpenClaw owns reminders and memory.

Already running OpenClaw? Follow the [setup tutorial](https://github.com/gdochadipa/ciel/blob/main/SETUP.md)
for the downloadable package, existing Google credentials, WhatsApp owner binding,
registered resources and activation checks. The separate [Ciel skill](https://github.com/gdochadipa/ciel/blob/main/skills/ciel/SKILL.md)
guides authorized agent-managed setup and tool use. Installing either the plugin or
the skill does not complete Core configuration or qualify a live deployment.

Project instructions start at [AGENTS.md](AGENTS.md). Versioned rules cover
[code/comments](.agent/rules/code.md), [FSM](.agent/rules/fsm.md),
[memory](.agent/rules/memory.md) and [processing](.agent/rules/processing.md).
Design notes, progress, glossary and task records stay local and are not required
to build or stage a release.

## Capabilities and boundaries

Use registered bounded Sheets views and Docs tabs through the
[API contract](contracts/openapi.yaml) and [generic registry example](config/workspace.example.json).
Controlled edits and tab creation require immutable previews, exact owner approval,
source conflict checks and the shared journal. New tabs receive no automatic
registration or access grant. Ambiguous writes reconcile through observation,
without another provider send.

Production writes, approval/scheduler qualification and native summary persistence
remain disabled by default. Local tests and simulated Google/model responses do
not qualify live Google, host authority, model output, channels or recovery. Keep
credentials, private targets, workbook contents and raw logs out of Git.

The manifest runtime checks the installed release and requires an independently
reviewed promotion before it can serve. The protected qualification supervisor
records bounded reads and cleanup for review, and startup revalidates the
effective configuration against that evidence.
See [read-only compatibility and admission](contracts/readonly-admission.md).

The read-only runtime components support one operator-created active read task per
protected owner/deployment. The distinct operator credential controls task creation,
monotonic increases and closure; tools cannot reset counters. Cumulative calls,
returned rows, document Unicode scalars, complete model-text UTF-8 bytes and
outstanding reservations survive restart in the operational journal. See the
[budget protocol](contracts/read-task-budget.md),
[explicit policy example](config/read-budget-policy.example.json) and
[runtime boundary](contracts/runtime-lifetime.md). These units do not measure
host model tokens, billing or live deployment qualification.

## Verification

Use actual Cargo/Bun locks and the pinned OpenClaw SDK. The qualified toolchain is
Python >=3.11, Rust/Cargo 1.95.0, Bun 1.2.21 and OpenClaw 2026.10.7. The SDK Node
engine range is `>=24.22.1 <25 || >=26.12.1`.

The separate native permission host component targets exact OpenClaw 2026.12.3;
legacy runtime gates remain on 2026.10.7. After installing the frozen root Bun
dependencies, install its isolated fixture from the repository root:

```sh
npm ci --prefix tests/openclaw-sdk12 --ignore-scripts --no-audit --no-fund
```

The verifier runs strict checks against both SDK declaration sets and tests the new
host component with a synthetic channel. It does not activate the ordinary plugin
entry on SDK12 or qualify live delivery. See the
[conversation contract](contracts/permission-conversation.md) for version coupling.

With the required dependencies available, run `bash scripts/verify.sh` for local
Rust/operator/plugin/SDK checks. Provider changes also need relevant scenarios in
`bash scripts/acceptance-all.sh` with Postman CLI 1.75.0. These exercise real
Core/bridge/journal against simulated providers. Use disposable targets and private
logs, and report local/simulated/live evidence separately.

## Installation

The shell installer is the entry point for new test installations. Download
`install.sh` and `install.sh.sha256` from the same reviewed GitHub release,
then run as your existing non-root OpenClaw OS user:

```sh
sha256sum -c install.sh.sha256
bash install.sh --agent YOUR_OWNER_AGENT_ID
```

The published script selects its own release revision, checks compatibility,
verifies/extracts the package and delegates to the existing Python installer.
It prepares the Core/plugin and Ciel skill with services/plugin inactive.
Use `--download-only` to verify the package without installation, or explicitly
add `--activate-setup` to start the zero-provider setup test. Existing different
revisions stop for preservation/review; automatic upgrades are not supported.
See [SETUP.md](SETUP.md#shell-installer) for offline use and exact boundaries.
Older releases may not include the shell installer assets.

For testing on an existing OpenClaw **2026.10.7** host, download a reviewed
[test prerelease](https://github.com/gdochadipa/ciel/releases), verify its checksum,
and follow the bundled `SETUP.md`. The download targets Ubuntu 24.04 x86_64
(glibc 2.39); no Rust/Bun build or repository clone is needed on the VPS.
The extracted directory contains `install.py`, `SETUP.md`, `skills/ciel/` and
the inactive `release/` tree. Start with the bounded setup profile to test owner
registration/approval without Google credentials or provider access. Existing
different-revision installations need the explicit preservation procedure in
`SETUP.md`; the installer does not automatically replace them.

The installer stages a commit-bound native release, verifies its hashes and installs
inactive files. These are separate steps; none starts services, registers/activates
plugins, writes live Google data or changes production qualification flags.

Select a reviewed full 40-character commit in a clean checkout. The operator supplies
SECRETARY_REVISION and a private, operator-owned secretary_release_parent directory
outside that checkout. Build/stage as an unprivileged operator on the target native
platform, with the toolchain above and actual dependency locks:

```sh
python3 scripts/install.py plan --revision "$SECRETARY_REVISION"
python3 scripts/install.py stage --revision "$SECRETARY_REVISION" \
  --output "$secretary_release_parent/release"
python3 scripts/install.py verify --revision "$SECRETARY_REVISION" \
  --release "$secretary_release_parent/release"
```

Optional stage --offline requires previously populated frozen JS dependencies and
cached Cargo packages. Verify the independently selected commit and native OS/CPU/libc;
receipt hashes detect drift, not authenticity of an untrusted receipt. Never transfer
incompatible ARM/x86 binaries. Only after target-specific installation authorization:

```sh
sudo python3 scripts/install.py install-files --revision "$SECRETARY_REVISION" \
  --release "$secretary_release_parent/release"
```

Real filesystem installation requires Linux/root; --root supports a private disposable
root exercise. Existing config/state is preserved; conflicting releases, units and
unsafe paths fail closed. The release contains Core, the three-file SDK plugin
archive (36 declared tools in the current source), MIT license, preflight/backup
utilities, inactive templates, this README as
INSTALLATION.md and a commit/hash receipt. The downloadable archive adds the
standalone installer, setup guide and Ciel skill beside `release/`; its SHA256
covers them together. The standalone installer supports verify/install-files/setup
without a source checkout. Keep the extracted archive for the setup commands.

File installation does not create service users, provision private config, reload
systemd, start Core or register the plugin. Active setup and qualification require
separate owner authorization. Before activation, qualify the actual runtime,
Google ACL/API/scopes and disposable writes, owner-only full-preview approval,
model/native memory policy, scheduler/channel delivery and backup/recovery.
Keep production flags off until those gates and explicit activation authorization
are satisfied. Plugin --no-enable alone does not override an existing enabled
host policy; inspect effective policy before separately authorized registration.

Licensed under the [MIT License](LICENSE).

### Bounded OpenClaw setup

The current source adds `ciel_setup_status`, `ciel_setup_preview` and
`ciel_setup_apply`. A one-time operator bootstrap in the newly verified archive
configures a zero-provider profile for one existing owner agent. The agent then
registers Sheets/Docs from URLs through immutable previews and native owner
approval. Setup mode exposes only these three tools; normal mode retains its
33 business/task factories with existing qualification gates. All setup defaults
are off. See [the operator tutorial](https://github.com/gdochadipa/ciel/blob/main/SETUP.md#bounded-native-setup)
and [protocol](https://github.com/gdochadipa/ciel/blob/main/contracts/registry-setup.md).
The permission menu reuses saved per-resource read/read-write choices, records
source activation requests separately, and reports safe provider diagnostics.
Protected read admission can explicitly adopt setup history and retain budget
accounting; desired additions remain separate from admitted access. Production
write activation requires the separate protected workspace profile, disposable
tests and owner acknowledgement. Managed read checks share the existing budget;
successful-test owner acknowledgement is retained across restarts and gates the
first ordinary read. Package verification does not prove live
owner approval, Google access or source activation.
