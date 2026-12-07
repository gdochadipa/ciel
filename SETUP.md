# Set up Ciel on an existing OpenClaw host

This guide targets OpenClaw **2026.10.7** on an Ubuntu VPS. Keep your existing
OpenClaw installation, model provider and channel login. Ciel adds a plugin and
one local Rust Core; it does not require another OpenClaw instance.

```text
Owner channel -> existing OpenClaw -> secretary-tools plugin -> local Core -> Google
```

The product and optional skill are called **Ciel**. The current plugin ID is
**`secretary-tools`**, and its private npm package name is
`@personal-secretary/openclaw-tools`. Use that plugin ID in OpenClaw commands.

## Let your existing OpenClaw agent perform setup

Use the test prerelease for **Ubuntu 24.04 x86_64 / glibc 2.39** with your existing
**OpenClaw 2026.10.7** installation. It includes the Core/plugin, this guide and
the Ciel skill; the VPS needs no repository clone, Rust or Bun build.

For an initial setup test:

1. Keep a private backup and select the existing owner agent with
   `openclaw agents list --bindings`. It needs one unambiguous direct owner route;
   other configured channels can be used as well as WhatsApp.
2. Follow [download and file installation](#2-download-verify-and-install-the-core-files).
   An older Ciel installation needs [preservation first](#existing-installations).
3. From the extracted `ciel-COMMIT` directory, install the bundled skill for that
   agent, then run the bounded bootstrap below. Choose `--activate-setup` only
   when ready to start the setup test.
4. Ask that agent for the Ciel status menu and register one test resource. Check
   the exact native approval prompt, denial and allow-once path on your channel.
   Confirm the observed result back to the agent. Registration is tested here;
   Google connectivity and editing need their separate qualification steps.

On WhatsApp, answer the separate native approval message with the exact
`/approve <approval-id> allow-once` command shown there, or long-press that message
and add its indicated reaction. Sending `👍 Allow Once` as an ordinary message
does not record a native decision. Use the native approval ID, which differs from
Ciel's operation ID. Respond before the prompt expires. OpenClaw 2026.12.3 may
display `Plugin approval unavailable (no approval route)` after an unanswered
request times out; inspect the native request status before changing routing.

The current package declares 36 tools, including three bounded setup tools;
older 26/33-tool packages do not contain them. Installing the skill alone cannot
activate runtime capabilities. For skill updates and visibility troubleshooting,
see [step 7](#7-install-the-ciel-usage-skill).

### Shell installer

Download `install.sh` and `install.sh.sha256` from the same reviewed release on
[GitHub Releases](https://github.com/gdochadipa/ciel/releases). Select the release
explicitly; the script defaults to that immutable commit, not a moving latest tag.
Ubuntu 24.04 x86_64 / glibc 2.39, Python 3.11+, sudo, and an existing OpenClaw
2026.10.7 installation are required. No replacement OpenClaw, model provider or
channel login is installed.

As the existing **non-root OpenClaw user**, in the download directory:

```bash
sha256sum -c install.sh.sha256
openclaw agents list --bindings
bash install.sh --agent YOUR_OWNER_AGENT_ID
```

The launcher downloads the archive/checksum into a new private directory under
your home, verifies the exact archive bytes, extracts only bounded regular files,
and runs the standalone verifier. Sudo is used only for the existing Python Core
file/setup installer. OpenClaw CLI and skill installation run as your existing
user. An identical existing Ciel skill is reused; a customized/different skill
stops before privileged installation for review. Current default configuration
is prepared **inactive**. The script prints the retained package/guide path.

For package inspection without sudo or host changes:

```bash
bash install.sh --download-only
```

To explicitly start the bounded setup test, add `--activate-setup` to the agent
command. This starts the zero-provider Core profile and enables its three setup
tools for the selected agent; it does not enable service startup on boot or qualify
Google, approval delivery, production writes, reminders or memory. Check the native
owner approval/denial path and confirm the result as described above.

Offline/repeated download: use `--archive /absolute/path/to/ciel-COMMIT-linux-x86_64.tar.gz`;
the matching `.sha256` sidecar is required. A source-checkout `install.sh` has no
baked-in release: pass `--revision FULL_REVIEWED_COMMIT`. Checksum detects drift,
not a compromised publisher; use the trusted repository and reviewed release.

An older/conflicting Ciel installation stops without replacement. Follow
[Existing installations](#existing-installations) for explicit preservation and
upgrade planning. A partially completed setup is retained for diagnosis; the
launcher never resets journals or reverses already completed steps automatically.
For a new release with skill changes, preserve and review the existing skill before
performing the intentional update in [step 7](#7-install-the-ciel-usage-skill).
If setup is already active, inspect it rather than blindly rerunning an installer.

### Bounded native setup

After installing the newly verified Core files, the operator runs one bootstrap
from that same extracted archive. Keep the existing non-root OpenClaw OS account;
bootstrap prepares a missing dedicated `secretary` account and protected private
directories without starting services. Existing accounts/directories are checked
and preserved. Select the owner agent; its single unambiguous direct channel
binding supplies the owner and approval destination. WhatsApp is supported by
the existing setup; other configured channels require their native approval
delivery to be checked on the host. No peer ID, sheet ID, gid or secret is a
command argument.

```bash
ciel_agent='YOUR_EXISTING_AGENT_ID'
openclaw skills install ./skills/ciel --agent "$ciel_agent"
openclaw skills info ciel --agent "$ciel_agent" --json
ciel_commit="$(python3 -c 'import json; print(json.load(open("/opt/secretary/release.json"))["source_commit"])')"
sudo python3 ./install.py setup \
  --release /opt/secretary --revision "$ciel_commit" \
  --openclaw-user "$USER" --agent "$ciel_agent" \
  --openclaw-bin "$(command -v openclaw)" --node-bin "$(command -v node)" \
  --activate-setup
```

Run these commands from the extracted download, as the existing OpenClaw OS user.
For a reviewed source checkout, the corresponding installer path is
`./scripts/install.py`. If the selected agent already has a `ciel` skill, inspect
its path and preserve local changes before intentionally updating with `--force`.

Omit `--activate-setup` to prepare disabled configuration only. The flag explicitly
starts the zero-provider setup profile and requests plugin enablement; it does not
enable the service on boot, start production or qualify Google/approval delivery.
The command authenticates a Core process proof before plugin enablement. Its
receipt reports `live_approval_verified:false`; verify the actual owner approval
prompt and denial path on the selected host before claiming that transport works.
Executable paths are captured from the existing user's shell before sudo resets
PATH; no replacement OpenClaw or Node is installed. Bootstrap targets that user's
default `~/.openclaw` instance. Custom state paths/wrappers require an explicit
operator procedure instead of guessing another installation.

Bootstrap preserves unrelated settings and credentials, generates a distinct
private setup key pair, binds the selected owner/agent, and adds only three tool
names to that agent's existing `allow` or `alsoAllow` list. An existing global
allowlist also gains only those three names; other agents have no setup factories.
Global/provider deny policies remain effective;
this is no generic exec/filesystem grant. It uses the supported archive installer,
never edits OpenClaw's trust database, and cannot override an installation-policy
block. A conflicting owner, active service, qualified feature configuration,
foreign approval route, legacy journal, existing external registry or unmanaged
service override requires explicit reconciliation; no data is reset or overwritten.
Private environment and selected configuration backups stay under `/etc/secretary`.

The protected setup override switches the existing service to
`secretary-core service setup`. Normal production unit/preflight bytes stay intact.
Only `ciel_setup_status`, `ciel_setup_preview` and `ciel_setup_apply` are exposed,
for the selected agent. The model cannot select paths, owners or keys, enable
production, read credential bodies or call Google in this profile. Resource
permissions are owner choices captured in the exact native approval diff.

Tell the owner agent:

> $ciel Register these Sheets and Docs URLs for read-only use. Extract IDs/gid
> yourself, ask only for missing tab/range choices, preview the exact registration,
> and use the native owner decision to apply it. Keep source-runtime activation
> pending its qualification requirements.

Sheets inputs may need an exact tab title and bounded range such as `A1:D50`;
`gid=0` is valid. These cannot be inferred through Google while the zero-provider
profile is running. Status returns existing registrations. Preview is immutable;
apply waits for the captured native allow-once decision and successful Core ACK.
The pinned SDK limits approval descriptions to 512 characters. Ciel includes the
complete changed resource fields or rejects the prompt and requests a smaller
selection; it never truncates a decision. No new approval is needed for an
already-applied operation. Unknown outcomes use status with the same operation ID.

### Your everyday menu

Tell the agent **“Show the Ciel resource and permissions menu.”** It can list
your Docs and spreadsheets, explain their saved permissions and areas, help add
or remove access, and show the next diagnostic step. It uses your saved choices
again; you need to decide again when changing their scope or resolving an
ambiguity. Google Editor sharing never overrides a Ciel **Read only** choice.

For a spreadsheet, choose **Read only** or **Read and edit**, then describe the
tab/area in familiar terms. The agent explains the selected columns and rows;
you do not need to extract file IDs or understand JSON. The registered area is
also the default write area; a narrower edit area and tab creation can be chosen
separately. Multiple resources are supported (20 files total, up to 10 registered
views per spreadsheet); menu results are paginated.

### Connection checks and recovery

Ask **“Check access to my registered resource.”** In an admitted read runtime the
agent uses `ciel_setup_status` with `check` and a saved alias/view, then reports
the actual result and test time; setup-only
mode has no Google access. A menu admission snapshot is not a fresh connectivity
check. For failures the agent reports safe Google status/cause categories and
helps check sharing, the selected account/API or network. HTTP 403/404 can have
several causes. Credentials stay in protected host files, outside chat.

Write permission saved in setup is a request, not evidence of a successful write.
The current protected runtime admits reads only. After a successful test, the
agent presents a separate native confirmation naming the tested resource/result.
This saves your acknowledgement and permits managed ordinary reads. An unchanged
resource keeps that decision across restart and later access checks. A failed
test cannot be confirmed as success. Tests share the existing operator-created
read task and its budget; if no task is active, ask the operator to open one.
Write admission and approved disposable-target testing still require implementation.
The agent can help choose a test target when that capability is available and
must show the exact change before approval.

### Controlled read-runtime transition

Request activation through `ciel_setup_preview` using `activate` with saved
aliases/views, then the native owner approval in `ciel_setup_apply`. The applied
operation records an activation request only; no provider calls or service start
occur. The operator's protected manifest can select that exact applied request:

```json
"setup_transition": {
  "agent": "YOUR_EXISTING_AGENT_ID",
  "operation_id": "OWNER_APPROVED_ACTIVATION_REQUEST_UUID",
  "management_key_file": "/etc/secretary/readonly/setup.key"
}
```

Use the exact request's `after` registry in the protected read manifest, with the
same owner and reviewed deployment/budget. `management_key_file` is a separately
protected Core-readable copy of the existing setup key; it is never a model tool
argument. Run the existing protected qualification/review/start procedure from
the [admission contract](contracts/readonly-admission.md). Removing the setup
override alone cannot grant admission.

Saved **Read and edit** permissions can be retained while activating only reads.
The activation preview explicitly offers read-only access; editing remains
inactive and untested. It does not change the saved write area or tab-creation
choice. If editing activation was requested specifically, explain that it is
unavailable and offer read activation separately. For an unsupported table view,
the whole activation request is rejected; use the menu's
`read_activation_supported` field to choose a supported view explicitly. Existing
active resources remain available. Old previews containing write grants need a
fresh read-only preview and owner approval; their history/digests stay unchanged.

After explicit operator configuration, `readOnlyRuntime:true`,
`setupManagementEnabled:true` and `setupOnly:false` keep the three setup tools
beside existing business tools for the selected agent. Preserve `setupAgentId`,
`setupKeyFile`, `setupChannel` and private approval routing; keep other feature
qualification flags off. The Core uses one process/bus/journal, retains setup
history and read budgets, and stages new resources separately from the admitted
snapshot. Saved removal/rebinding/narrowing fences affected future reads before
Google dispatch; unrelated sources remain available. New access needs fresh
protected qualification/review and a new owner activation request. A previously
adopted request cannot silently roll the journal back to an earlier snapshot.

This transition does not automate privileged host cutover. Preserve operation
IDs and recovery evidence, and never delete/relabel journal rows to force a
profile change. See the [setup protocol](contracts/registry-setup.md).

The remaining sections are the manual operator runbook for existing source-serving
installations, not additional steps to run blindly after the native setup profile.
On configured hosts, inspect and preserve files rather than rerun first-setup blocks.

## What installation does

| Stage | Result | Still needed |
| --- | --- | --- |
| Download + verify | A commit-bound package with matching hashes | Target installation |
| `install-files` | Core files and an inactive systemd unit | Account, configuration, credentials and plugin registration |
| Plugin install with `--no-enable` | Registered plugin files | Effective owner policy, shared tokens, running Core and activation |
| Ciel skill install | Instructions discoverable by the agent | Available tools and their existing permissions |
| Offline checks | Valid configuration shapes and permissions | Real host/Google qualification |
| Qualified activation | Running Core and enabled plugin | Verify actual owner-only tool calls |

The current installer does **not** automate all these stages. This guide makes
the remaining setup explicit. Use Bash on the VPS for the commands below, as the
same unprivileged user that runs OpenClaw; use `sudo` only where shown.

## 1. Check the host and keep a backup

```bash
uname -m
getconf GNU_LIBC_VERSION
python3 --version
node --version
openclaw --version
openclaw config validate --json
openclaw config file
```

The downloadable native package targets **Linux x86_64 / glibc 2.39** (Ubuntu
24.04). Python must be at least 3.11. The pinned OpenClaw SDK requires Node
`>=24.22.1 <25 || >=26.12.1`. Rust and Bun are build prerequisites when building
from source; they are not needed just to place prebuilt files.

Back up OpenClaw before changing plugin configuration:

```bash
(umask 077; openclaw backup create --no-include-workspace --verify)
```

Keep the archive private: it can contain credentials and native state. This
OpenClaw backup does not cover the separate `/etc/secretary` and
`/var/lib/secretary` directories. If Ciel is already installed, read
[Existing installations](#existing-installations) before file installation.

## 2. Download, verify and install the Core files

Choose a reviewed full 40-character commit from the repository's GitHub release.
Set it locally; the placeholder below must be replaced:

```bash
export CIEL_REVISION=REPLACE_WITH_FULL_REVIEWED_COMMIT
```

For a first installation, or after an explicitly reviewed retirement of an old
inactive installation:

```bash
(
  set -euo pipefail
  umask 077
  [[ "$CIEL_REVISION" =~ ^[a-f0-9]{40}$ ]] || {
    echo 'Set CIEL_REVISION to the reviewed full commit first.' >&2
    exit 1
  }
  ciel_work=$(mktemp -d "$HOME/ciel-install.XXXXXXXX")
  cd "$ciel_work"
  ciel_archive="ciel-$CIEL_REVISION-linux-x86_64.tar.gz"
  ciel_url="https://github.com/gdochadipa/ciel/releases/download/build-$CIEL_REVISION"
  curl -fL "$ciel_url/$ciel_archive" -o "$ciel_archive"
  curl -fL "$ciel_url/$ciel_archive.sha256" -o "$ciel_archive.sha256"
  sha256sum -c "$ciel_archive.sha256"
  tar -xzf "$ciel_archive"
  cd "ciel-$CIEL_REVISION"
  python3 install.py verify --revision "$CIEL_REVISION" --release "$PWD/release"
  sudo python3 install.py install-files \
    --revision "$CIEL_REVISION" --release "$PWD/release"
  sudo systemctl daemon-reload
)
```

Expected results: checksum `OK`, `"verified": true`, and
`"files_installed": true`. The receipt must retain `starts_services: false`,
`activates_plugins: false` and `production_writes: false`. The installer checks
the native OS/CPU/libc and refuses conflicting installations. A checksum detects
drift; use the trusted repository and independently selected revision as well.

Keep the extracted package and its standalone `install.py` for later verification.
For source builds, use the [maintainer installation commands](README.md#installation).

## 3. Install the plugin without activating it

First inspect existing effective policy for this plugin. `--no-enable` preserves
policy; it does not disable an already enabled plugin. For the inactive setup in
this guide, keep `secretary-tools` disabled before installing a replacement.

Run as the existing OpenClaw user, **without `sudo`**:

```bash
openclaw plugins install /opt/secretary/plugins/secretary-tools.tgz --no-enable
openclaw plugins inspect secretary-tools --json
```

Review the local-source and capability consent presented by OpenClaw. Do not use
`--force` to work around an unexplained error. A previously uninstalled plugin
keeps an explicit disabled marker until separately enabled.

Expected: the installed archive and manifest are present, `enabled: false`,
`activated: false`, and a disabled status. Current source declares **36 tools**;
declared/accepted contracts are not evidence that those tools are running.

## 4. Prepare the Core account and Google credential

Reuse your existing service-account JSON if it is the intended Google identity.
Core runs as `secretary`, and its unit uses `ProtectHome=true`, so a credential
stored in an OpenClaw user's home needs a protected copy outside `/home`.

Set the actual existing path locally, without pasting its contents into chat:

```bash
export CIEL_GOOGLE_KEY=/absolute/path/to/your/service-account.json
```

If `/etc/secretary/google-service-account.json` is already correctly provisioned,
reuse it and skip the copy block. Otherwise:

```bash
sudo bash -s -- "$CIEL_GOOGLE_KEY" <<'BASH'
set -euo pipefail
umask 077
test -f "$1"
test ! -L "$1"
test ! -e /etc/secretary/google-service-account.json
test ! -L /etc/secretary/google-service-account.json
if ! getent group secretary >/dev/null; then
  groupadd --system secretary
fi
if ! getent passwd secretary >/dev/null; then
  useradd --system --gid secretary --home-dir /var/lib/secretary \
    --no-create-home --shell /usr/sbin/nologin secretary
fi
test "$(id -u secretary)" -ne 0
install -d -o root -g secretary -m 0750 /etc/secretary
install -d -o secretary -g secretary -m 0700 /var/lib/secretary
install -o secretary -g secretary -m 0600 \
  "$1" /etc/secretary/google-service-account.json
runuser -u secretary -- test -r /etc/secretary/google-service-account.json
BASH
```

Keep the original file. Inspect metadata without exposing its key:

```bash
sudo stat -c '%n | owner=%U | mode=%a | type=%F' \
  /etc/secretary/google-service-account.json
```

Expected: owner `secretary`, mode `600`, regular file. To find the account email
for Google's Share dialog, print only that field locally:

```bash
sudo -u secretary python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path('/etc/secretary/google-service-account.json').read_text())
if data.get('type') != 'service_account':
    raise SystemExit('Expected a service-account credential.')
print(data['client_email'])
PY
```

Ensure the intended Google Cloud project has the Sheets and Docs APIs enabled.
Give this service account **Viewer** access to the selected Sheets and Docs for
the initial read checks. Reuse existing access where appropriate. Sharing and
file permissions alone do not prove OAuth/API access. No paid quota upgrade is
required by this setup guide.

## 5. Register the selected Google resources

The registry restricts Ciel to explicitly selected files and bounded Sheets
ranges; it does not discover every file in Google Drive. Create it only if absent:

```bash
sudo bash <<'BASH'
set -eu
test ! -e /etc/secretary/registry.json
test ! -L /etc/secretary/registry.json
install -o secretary -g secretary -m 0600 \
  /opt/secretary/templates/registry.example.json /etc/secretary/registry.json
BASH
sudoedit /etc/secretary/registry.json
```

Edit these fields in the generic example:

| Field | Value to enter locally |
| --- | --- |
| Spreadsheet `alias` | A short name the owner can use, such as `operations` |
| Spreadsheet `id` | ID between `/spreadsheets/d/` and the next `/` in its URL |
| View `name` | A short view name, such as `overview` |
| View `sheet_id` | Numeric `gid` of the exact tab; `0` is valid |
| View `title` | Exact tab title |
| View `range` | A bounded A1 rectangle, such as `A1:D20` |
| Document `alias` | A short name, such as `notes` |
| Document `id` | ID between `/document/d/` and the next `/` in its URL |

Leave `readable: true`, `create_tabs: false` and document `writable: false`.
Use `kind: "grid"` for general Sheets reads; keep its headers/formulas/merges
empty as in the example. Do not add `writable_range` or a write schema for this
initial setup. Remove unused resource entries instead of retaining example IDs.
When revising a registration later, use a new registry version and requalify the
affected effective setup. A newly created tab is not automatically registered.

Validate with the installed Core, without starting it:

```bash
sudo -u secretary /opt/secretary/bin/secretary-core registry check \
  --config /etc/secretary/registry.json --profile readonly
```

Expected: `ok: true`, `mode: "offline"`, the intended resource counts, and zero
configured write permissions. `live_access_checked: false` is intentional.
Keep the raw registry and target IDs private; share only the status/summary when
asking for help.

## 6. Bind the WhatsApp owner and Core/Gateway tokens

Use the WhatsApp owner number in E.164 form, such as the **synthetic example**
`+15555550123`, consistently in Core and plugin settings. Use the intended
incoming owner's identity; the Gateway's logged-in WhatsApp number is not
automatically that owner. Verify the actual native sender/owner mapping during
host qualification.

For files not yet present, copy the installed templates with exclusive creation:

```bash
sudo bash <<'BASH'
set -euo pipefail
for pair in service.env.example:service.env qualification.example.json:qualification.json; do
  source_name=${pair%%:*}
  target_name=${pair#*:}
  if [[ -e "/etc/secretary/$target_name" || -L "/etc/secretary/$target_name" ]]; then
    printf 'Preserved existing %s\n' "$target_name"
    continue
  fi
  install -o secretary -g secretary -m 0600 \
    "/opt/secretary/templates/$source_name" "/etc/secretary/$target_name"
done
BASH
sudoedit /etc/secretary/service.env
```

Replace every placeholder in `service.env`. Set `SECRETARY_OWNER` to the chosen
owner, `SECRETARY_CONFIG` to `/etc/secretary/registry.json`, and
`GOOGLE_APPLICATION_CREDENTIALS` to the protected credential copy. Keep the
default state directory and loopback connection.

Generate two independent random tokens **on the VPS**, using a local secret
manager or this command, and copy them locally into their respective fields:

```bash
python3 -c 'import secrets; print(secrets.token_hex(32)); print(secrets.token_hex(32))'
```

The first is `SECRETARY_CORE_TOKEN`; the second is
`SECRETARY_APPROVAL_TOKEN`. They must differ and each must have at least 32
characters. Treat the generated output as secret: keep it out of chat, screenshots,
Git and support logs. Retain `SECRETARY_WRITES_ENABLED=false`,
`SECRETARY_WRITE_TASKS_ENABLED=false` and `SECRETARY_MOCK_MODE=false`.

Provide the same two tokens to the **existing Gateway process** through its
protected environment mechanism. OpenClaw supports the global
`${OPENCLAW_STATE_DIR:-$HOME/.openclaw}/.env`; preserve unrelated entries and keep
the file private and owned by the OpenClaw user. Set only the two Ciel token
variables there, not a copy of Core's entire environment file. Existing process
environment takes precedence, so resolve stale overrides and arrange the approved
Gateway reload/restart before testing. Do not print the environment to diagnose it.

Set the plugin's owner and keep its optional capabilities off. Replace the
synthetic owner number below before running the command:

```bash
openclaw config set plugins.entries.secretary-tools.config '{
  "owner": "+15555550123",
  "coreUrl": "http://127.0.0.1:8787",
  "approvalTransportQualified": false,
  "taskToolsEnabled": false,
  "taskTransportQualified": false,
  "schedulerQualified": false,
  "summaryMemoryEnabled": false,
  "readOnlyRuntime": false
}' --strict-json
openclaw config validate --json
```

Apply this fragment to the Ciel entry; preserve the rest of your existing config.
The repository's full OpenClaw example is a reference for a dedicated deployment,
not a replacement for your current model, channel, memory and tool policies.
Review WhatsApp owner admission and effective tool allow/deny policy separately;
an inbound allowlist does not restrict outbound messages.

Here, read-only means the initial **resource permissions and writes-disabled
configuration**. The separate `readOnlyRuntime` profile needs the protected
manifest, read-task budget and admission procedure; enabling that boolean alone
does not set them up. See [read-only admission](contracts/readonly-admission.md).

## 7. Install the Ciel usage skill

The skill teaches the model how to select registered resources, cite partial
reads, use the enabled approval workflow and handle uncertain outcomes. It does
not install Core, enable tools, create credentials or grant access.

The skill is separate from the plugin's three-file runtime archive, and is bundled
beside `release/` in new downloads. First select the existing owner agent:

```bash
openclaw agents list --bindings
export CIEL_AGENT=REPLACE_WITH_YOUR_OWNER_AGENT_ID
```

An exact peer binding takes priority over a catch-all/default route. Select the
owner's existing agent; keep the routing and other agents unchanged. Multi-agent
hosts require `--agent` for skill commands even when a default agent exists.
Keep phone numbers and binding details private when asking for help.

From the extracted, checksum-verified download, run as the OpenClaw user:

```bash
openclaw skills install ./skills/ciel --agent "$CIEL_AGENT"
openclaw skills info ciel --agent "$CIEL_AGENT" --json
openclaw skills check --agent "$CIEL_AGENT"
```

If the skill is already installed, inspect its selected-agent path and preserve
any local customization first. For an intentional update to a newly reviewed
source, add `--force` to the selected `skills install` command. An unchanged skill
does not need reinstalling. Skill replacement does not change Core permissions
or satisfy host qualification.

For an older download without a bundled skill, fetch just that skill from a reviewed full source
commit **containing the skill**, then install the local directory:

```bash
export CIEL_SKILL_REVISION=REPLACE_WITH_REVIEWED_COMMIT_CONTAINING_THE_SKILL
(
  set -euo pipefail
  umask 077
  : "${CIEL_AGENT:?Select and export the intended WhatsApp agent ID first}"
  [[ "$CIEL_SKILL_REVISION" =~ ^[a-f0-9]{40}$ ]] || exit 1
  ciel_skill=$(mktemp -d "$HOME/ciel-skill.XXXXXXXX")
  mkdir "$ciel_skill/ciel"
  curl -fL \
    "https://raw.githubusercontent.com/gdochadipa/ciel/$CIEL_SKILL_REVISION/skills/ciel/SKILL.md" \
    -o "$ciel_skill/ciel/SKILL.md"
  openclaw skills install "$ciel_skill/ciel" --agent "$CIEL_AGENT"
  openclaw skills info ciel --agent "$CIEL_AGENT" --json
)
```

Older native releases can predate this skill file; a successful plugin install
does not mean that revision also contains the skill. Keep the reviewed skill
revision with your deployment notes. A local install does not publish to ClawHub.

OpenClaw discovers skills in the agent workspace and its managed skill roots.
If an agent has a skill allowlist, admit `ciel` through that existing policy.
Check visibility with `openclaw skills check --agent "$CIEL_AGENT"`. Start a new
session if the current skill snapshot has not refreshed. A workspace skill with
the same name can shadow a managed copy; inspect the path in `skills info`.

Try an owner request such as `$ciel list the registered Google files` after
activation. Natural-language discovery is also supported by the skill's
description. Skill discovery does not prove model selection or tool execution.

## 8. Qualify the host before activation

At this point, files and configuration are prepared. The shipped production
unit's `ExecStartPre` still requires actual host qualification. It checks an
operator-maintained, private `/etc/secretary/qualification.json`; the installed
example deliberately has `qualified: false`.

The current production gate requires evidence for runtime activation, owner and
outbound policy, disposable Sheets behavior, trusted complete-preview approval,
native scheduler restart/delivery, explicit memory policy, and backup/restore.
Readable Docs additionally require separate disposable Docs evidence. This gate
applies even with production writes disabled; file placement or Viewer sharing
does not complete it. Populate attestations only from real evidence. Keep all
optional capability flags off until their own checks and activation authorization.

For the separately protected read-only runtime, use its reviewed
[qualification, promotion and startup procedure](contracts/readonly-admission.md),
including the Gateway launcher and durable read-task budget. Do not substitute
that profile's promotion for the production unit's attestation or vice versa.

For the production unit, check the existing attestation and local prerequisites
as the service user:

```bash
sudo -u secretary python3 /opt/secretary/scripts/preflight.py \
  --env-file /etc/secretary/service.env \
  --qualification-file /etc/secretary/qualification.json
```

An unqualified setup is expected to fail here. Preflight itself does not call
Google or establish the evidence it checks. Keep Core stopped until qualification
is complete. After successful qualification and explicit activation authorization,
start the configured Core, enable the reviewed plugin and apply the Gateway's
required environment reload using its existing service manager:

```bash
sudo systemctl start secretary-core.service
openclaw plugins enable secretary-tools
```

Review any capability consent rather than bypassing it. Inspect both services
and the plugin's effective state. Enable boot persistence only after the initial
owner-only test succeeds. An existing tool allowlist may need the selected Ciel
read tools admitted without replacing unrelated policy.

From the authorized WhatsApp owner, list registered resources, describe the
chosen view/tab, and request a small read from each registered resource. Confirm
the actual source binding and coverage. Metadata-only list success does not prove
that Google content was read. Keep raw responses private. Expand permissions or
activate writes, task tools, reminders or memory only through their corresponding
qualification and owner decision.

## Existing installations

Keep a backup and verify the incoming package before removing working files.
`install-files` supports a verified same-revision replay, not automatic replacement
of a different revision. Keep the old package, Core unit/drop-ins, private config
and a coherent journal snapshot for rollback. Use Core's installed `backup.py`
for an existing journal; copying a live SQLite file alone is not a coherent backup.

For an explicitly selected inactive uninstall/reinstall, inspect and stop/disable
the named Core unit, preserve the old `/opt/secretary` and managed unit/drop-ins
under a private backup directory, then reload systemd before fresh installation.
Preserve `/etc/secretary` and `/var/lib/secretary`; first file installation may
never have created them, so skip absent directories when backing up. Investigate
conflicting vendor units or enablement rather than deleting them indiscriminately.

`openclaw plugins uninstall secretary-tools --dry-run` previews plugin removal.
Actual uninstall also removes plugin settings and matching allow/deny entries;
it does not remove Rust Core. Restore the intended owner configuration from your
private backup and verify effective policy before separately enabling a reinstall.
Keep unrelated OpenClaw state, workspaces and memory intact.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| `/etc/secretary` or state directory missing | File installation does not provision configuration/state; complete step 4. |
| `disabled in config` | Expected during inactive setup; finish configuration and qualification before enabling. |
| `blocked by denylist` | Inspect the plugin's explicit effective policy; install flags do not override it. |
| `provenance-invalid` for an archive | The pinned SDK can classify a custom archive this way even with a matching install path. Read the separate activation reason; the label is not a payload-integrity check. Use supported lifecycle commands, not registry database edits. |
| Core cannot read a key in `/home` | Use the protected service-owned copy outside the unit's `ProtectHome` boundary. |
| Core unavailable or unauthorized | Check service status, loopback URL and matching token sources; omit token values from logs. |
| Google access denied | Check service-account identity, API enablement, sharing, selected IDs and effective read scopes. |
| Registry invalid | Check numeric `gid`, exact title, bounded range, unique aliases and disabled write permissions. |
| Skill present but no Ciel tools | Skill discovery and plugin activation are separate; inspect plugin and agent tool policy. |
| Skills command has no explicit owner | Select the owner agent with `agents list --bindings`, then use the same `--agent ID` for skill install/info/check. |
| Preview/approval succeeds but outcome is uncertain | Inspect the same operation's history; request observation-only reconciliation, without another provider send. |
| Preflight denied | Missing/unsafe configuration or incomplete actual host evidence; keep the gate intact. |

When asking for help, provide the reviewed commit, command exit status, redacted
plugin status and offline summary. Keep tokens, private keys, target IDs, personal
contents and raw provider logs on the host.

## Enable editing after a disposable test

Read and edit permissions are saved separately from activation. On an operator-
provisioned protected workspace runtime, Ciel can help you select a disposable
location, show the exact edit, run it with your approval and read the result back.
Confirming a successful test activates the editing scope you previously approved
conditionally. Existing unchanged permission choices are reused.

Start with a unique disposable text marker in one Docs tab or one empty Sheets
cell inside the saved editing area. The first version supports literal cell
updates and simple text replacement. Append, formulas, tab creation and structured
tables require separate future support and tests. Test status applies to that
resource/view and action family. The menu shows individual Docs tab scopes.

If a write's result is unknown, ask Ciel to inspect the same operation. It observes
instead of sending another write. The test marker remains in place; cleanup is
optional and requires its own preview and approval. A failed or uncertain test
cannot be confirmed as successful. Revoking permission invalidates older consent,
including when permission is granted again later.

Operators: use the separate [workspace admission contract](contracts/workspace-write-admission.md)
for startup prerequisites. The readonly startup and its qualification do not enable
editing. Keep live write and native transport activation off until their evidence
and target-specific authorization are available.
