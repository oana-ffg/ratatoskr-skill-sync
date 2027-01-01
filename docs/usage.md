# Using Ratatoskr

Reference for the CLI, background sync, conflict resolution and updates. For an overview, see the [README](../README.md).

## Initialize and run

The executable is `ratatoskr`. `init --create` creates a Git content repository with a profile for the current host, staging enabled, and Claude/Codex presets. Choose an absolute source directory and a lowercase machine identifier. `init` without `--create` connects an existing checkout; `--remote` clones a Git URL into a new directory. The selected machine must exist under `machines/`. Initialization never applies outputs.

After connecting:

```sh
ratatoskr plan
ratatoskr apply
ratatoskr status
```

Use `--config` to select a local configuration or set the absolute `RATATOSKR_CONFIG` environment variable. Both the desktop app and helper respect it. On initialization, the platform-default config keeps the platform-default state directory. A custom config defaults to an absolute `<config filename>.state/` directory beside that config, including when selected through `RATATOSKR_CONFIG`. `init --state-dir <DIR>` explicitly selects a different absolute state directory for connect, `--create` or `--remote`. Existing configs keep their saved `state_dir`; loading them does not recalculate it. `--json` emits structured plans and status. A successful `apply` reports the files it added, updated, and removed; `--json` includes those counts in `applied`, while `plan` and `status` omit that field. `status` returns 1 for pending changes, conflicts, project inspection problems, or uncommitted/unpushed skill work; operational errors return 2.

## Disposable preview configuration

For `plan` or `skill preview` from a content PR checkout, create a separate temporary directory for the config and state. On macOS, use `/private/tmp` because `/tmp` is a symlink and Ratatoskr rejects symlinked paths:

```sh
preview_dir="$(mktemp -d /private/tmp/ratatoskr-preview.XXXXXX)"
ratatoskr --config "$preview_dir/config.toml" init --source "$PWD" --machine brunnr
ratatoskr --config "$preview_dir/config.toml" plan
ratatoskr --config "$preview_dir/config.toml" skill preview grill-me --machine brunnr --harness codex
```

Run this from the content checkout with an existing `brunnr` profile and `grill-me` skill, or substitute identifiers present in your source. State is isolated at `$preview_dir/config.toml.state`; add `--state-dir "$preview_dir/preview-state"` to `init` to choose it explicitly. Each config filename gets its own derived state directory, even when multiple configs are in the same directory. These commands do not apply outputs; `apply` still follows the machine profile's staging/live mode, so an isolated state directory alone does not sandbox live destinations.

## Validate a content checkout

Before opening a content PR, render every profile on any host:

```sh
ratatoskr validate ./agentfiles
ratatoskr validate ./agentfiles --json
```

`validate` needs no local configuration. It reads every `machines/*.toml` profile and uses the sync renderer for each enabled harness, selected skill and optional `global/AGENTS.md`. It reports independent template, variable, metadata, target, variant and portable-path errors with machine/harness/skill/file context, continuing after failures. Summaries include each harness's rendered/skipped skill counts, file counts and global instructions.

Rendering stays in memory: no state directory, staging copies, output writes, Git commands or network access. Foreign live profiles are supported without resolving their homes on the local filesystem. This checks generic rendering; it does not run language-specific syntax checks, inspect installed-file ownership or validate host permissions/symlinks at foreign destinations. Use `plan` on the intended machine for deployment checks.

Selector values that can never match, such as `harness=cdex`, `os=mac`, a `[target]` machine or harness with no profile, or a `variants/harness=codx/` folder, are listed as `WARNING` lines (`warnings` in JSON). The same check covers `only` blocks in skill Markdown, including files other than `SKILL.md`, and in `global/AGENTS.md`. Warnings do not change the exit code. A missing `global/AGENTS.md`, `skills/` directory, or `variants/` directory is left alone. A file or directory that is present but cannot be read, traversed, or parsed is a validation problem, so a skipped selector scan is visible. Exit codes are 0 when every profile renders cleanly, 1 for reported validation problems, and 2 when the source cannot be inspected (for example, a missing checkout or no profiles). Identical problems (same path and message) appear once with every affected machine/harness/skill context. Only failing contexts appear, so a missing `paths.*` variable identifies the machine profiles that need attention. Human diagnostics and JSON problem `path` fields use paths relative to the source checkout with forward slashes on every OS, such as `skills/review-code/SKILL.md`. Human contexts look like `[brunnr/claude/grill-me, brunnr/codex/grill-me]`; global instructions and harness configuration contexts omit the skill, and profile-level contexts omit the harness too.

Each profile counts **problem occurrences**: one per distinct problem and affected context. The final summary reports both distinct problems and total occurrences; total occurrences equal the sum of the profile counts. For example, one shared error affecting two harnesses on three profiles produces two occurrences per profile and `3 profiles; 1 distinct problem; 6 problem occurrences` overall. `--json` uses the same grouping: each `problems` entry has `path`, `message` and `contexts: [{machine, harness, skill}]` (unavailable harness/skill values are `null`). Profile summaries and the report both expose `problem_occurrences`; `problems.length` is the distinct count. Inspection failures go to stderr.

## Content and projects

Content contains `harnesses.toml`, `machines/<machine>.toml`, `skills/<name>/SKILL.md` plus `skill.toml`, and optional `global/AGENTS.md`. See the [format reference](content-format.md).

Machine profiles default to **staging**, which writes beneath Ratatoskr's state directory. A live profile must match the current OS and home. Local configuration selects the source checkout, machine, state directory, and project registry.

From a project's Git root, create an `agent-skills/skills/` source folder, then run:

```sh
ratatoskr project add "$PWD"
```

`--source` chooses another portable relative source directory. Registration creates `.ratatoskr.toml`; commit it alongside skill sources. Project skills render only for the machine profile's `project_harnesses` (defaulting to `harnesses` when absent), into each selected harness's configured `project_root` (default `.<harness>`) and `skills_dir`. Global instructions are not rendered into projects. Staging keeps project output beneath Ratatoskr's state directory. Unregistering preserves the marker, source, and generated output, and releases ownership of that project's output. `--project` arguments and `project remove` resolve the root the same way as registration, so any spelling of a registered root works, including Windows plain or verbatim `\\?\` forms. Removing a root that is not registered fails; a registered root that no longer exists is removed by its registered path.

For Codex and Antigravity on the same machine, use `harnesses = ["codex", "antigravity"]` and `project_harnesses = ["codex"]` in `machines/<name>.toml`. Both get global skills and instructions, while Codex writes their shared project `.agents/skills` installation. `project_harnesses = []` disables project output. Entries must be unique strings from `harnesses`. The desktop's Agents & machines form lets you choose this subset or return to all enabled agents. Removing a project agent requires reviewing its former target locations.

## Desktop saves and content Git state

Edits made in the desktop to the central content checkout are saved, committed with your normal Git identity, installed on this machine, and then pushed directly to the configured deploy branch's upstream. They do not require a PR. This covers global instructions, skill drafts, enabled state, archive, rename, creation, resource/variant imports, structured machine/harness configuration, new agent targets, and source conflict copy-back/manual editing. Backup restoration (Undo resolution) never installs; it is committed and pushed only when it changes central source files. New-workspace creation only initializes a repository; configure its deploy upstream before editing it.

The desktop shows actual save stages below Save, including the push destination and elapsed seconds after a stage runs for three seconds. **Push now** uses the same toolbar status. Save continues waiting for publication and the refreshed snapshot; progress includes local installation before pushing. Local Settings and monitored-project edits have no Git stages.

Each action holds `sync.lock` and then `apply.lock` across freshness checks, writing, committing, installing, and pushing. Ratatoskr validates the deploy branch and upstream, fetches, and fast-forwards a clean checkout when it is behind. Expected source hashes and conflict previews are checked after that refresh; changed content requires reloading the editor. A failed fetch or fast-forward stops before writing. A dirty checkout is not stashed or pulled; unrelated dirty files remain in place. If its history is behind, pushing the resulting commit can be rejected and requires explicit Git reconciliation.

Only files actually changed by the action are staged and committed, including deletions and both sides of a rename/archive. Unchanged draft files and unrelated staged or unstaged files are excluded. A commit failure explicitly reports that the saved file remains in place, without attempting installation or publication. After committing, Save attempts installation even if publication will fail, and attempts publication even if installation is blocked by conflicts, former target locations, older Codex copies, or a rendering/write error. The result distinguishes installed and published, published but not installed (with the local reason), installed but **NOT published** (with Git's reason and **Push now**), and neither. Saved drafts become clean in all four cases; failures before writing keep the draft. The desktop displays central uncommitted-file and unpushed-commit counts across all screens. **Push now** retries publication of existing commits without staging or committing dirty files. It preserves an open editor draft.

Desktop edits scoped to a monitored project write and install locally without fetching, committing, or pushing either repository. The project's uncommitted working-tree skill content is rendered, as it is by background sync. Installed-only conflict actions also attempt installation without publication. All CLI `skill` subcommands remain write-only: agent edits belong on their own branches and go through PR review.

**Needs attention** contains conflicts and recovery decisions, plus pending file changes. With the macOS schedule installed or Windows tray sync unpaused, pending changes install on the next background sync and the page has no Apply button. Without an active background scheduler (including paused Windows sync, blocked tray migration, and unsupported scheduler platforms), reviewed Apply installs the displayed plan. Desktop Save is separate: it always installs the whole workspace on this machine, including anything else pending, whether or not background sync is active. A plan changed by another operation returns a fresh snapshot and a neutral note instead of an error requiring dismissal.

`ratatoskr status` includes `content_status` in JSON and prints the same central checkout counts in text. It exits 1 for uncommitted files, unpushed commits, unknown upstream state, or a Git inspection/deployment-branch error, even when generated files are current. Read-only counts use the last fetched upstream reference. Sync refuses unpushed central commits as an explicit problem, recording it in the existing run/error ledgers and deduplicated alerting; it never silently deploys unpublished content. **Desktop Save is a deliberate, explicit exception:** it installs the saved content on this machine before attempting publication. If pushing fails, the local install remains, while background sync continues reporting and alerting about unpushed commits until **Push now** succeeds. It does not roll back the installed edit.

## Background sync and recovery

Use a dedicated clean deployment checkout with a Git upstream for scheduled syncing. Keep CLI/agent authoring in a separate checkout; the desktop publishes owner edits directly. Local `deploy_branch` defaults to `main`. Before updating the helper, pulling, or applying, `ratatoskr sync` requires that exact current branch and its `<remote>/<deploy_branch>` upstream. Experimental branches, wrong or missing upstreams, and detached HEADs refuse deployment and alert. It then pulls with `--ff-only`, applies, and exits; dirty or divergent content history is also refused. If a background sync stays blocked for over 15 minutes (for example waiting on an OS permission prompt or an unresponsive drive), an in-process watchdog alerts through a separate deduplicated ledger and sends recovery once a sync completes cleanly.

On Windows, the desktop app syncs directly through the Rust core every 60 seconds while running. Closing the window destroys it and releases its WebView2 processes; the tray keeps running. Unsaved edits get the same Keep editing / Discard prompt as macOS. Left-click the tray icon to open it; the menu offers Open, Sync now, Pause/Resume sync, and Quit. Quit stops syncing. Pause stops automatic runs; Sync now still requests one run. **Settings → Background sync** changes the interval (60–86400 seconds) or pauses it. **Open Ratatoskr at login** uses the existing per-user Run key and starts with no window or WebView2 renderer. Tray Open, a left-click, or a second app launch creates the window on demand in the existing tray process.

The tray shows active, paused, or error status, the last successful sync time, and skill count. Windows toasts deduplicate stable problem identities separately from full diagnostics. A persisted, shared limit allows at most one problem toast per hour across all sources; recovery remains allowed. Stuck-sync watchdog alerts use their own 24-hour deduplicated ledger independently of that hourly cap so a concrete sync error after a 15-minute hang is still shown. Unchanged failures never repeat, and there are no modal dialogs. Native sync and nightly-update timers continue with no window open. Updates preserve background/foreground launch state and defer installation while the UI has unsaved work.

At startup, Windows migrates an existing task only when its ownership record, configuration identity, and byte-exact definition are verified. Before removing an owned task, migration enables hidden Open Ratatoskr at login to retain the old logon trigger and records the migration in the ledger. A login-start failure leaves the task intact. Enabled and disabled tasks use the same safe removal. An unowned or edited task is preserved; sync is blocked and the problem appears in Settings, Activity, and `job-status`. **Retry task migration** repeats detection after manual resolution. `schedule plan` and `schedule install` now fail with a tray-mode instruction on Windows; `schedule remove` remains available for safely removing an owned legacy task.

On macOS, `ratatoskr schedule plan` previews a launchd job using the detected helper. `--helper` selects an absolute helper path; `schedule install` registers it and `schedule remove` removes only the recorded, unchanged job. `--seconds` accepts 60–86400 (default 60). The desktop exposes these operations in Activity. The launchd plist bytes and scheduling behavior are unchanged. Unpushed central content commits return a sync error. Uncommitted or unpushed project skill work, or a project without an upstream branch, returns a sync error only once it has been pending for over an hour. The grace period is tracked separately for each skill, for other project skill source files, and for unpushed commits. The alert names those items without file counts, so continued editing does not repeat it. Project inspection errors are reported immediately.

**Settings → Alerts** provides system notifications, Pushover, ntfy and a custom command. Pushover credentials and optional ntfy bearer tokens are read from named environment variables in the helper’s environment; local settings store those names, not credential values. System delivery uses macOS notifications, Windows toast notifications or Linux `notify-send`. Delivery failures remain visible and retryable.

`alert_command` in local configuration is an argv array. Ratatoskr appends a plain-English message and executes it without a shell. Configured alert transports retain their existing policy: new failures alert immediately, unchanged failures repeat after 24 hours, and recovery alerts once. Windows tray toasts use stable-identity dedupe and the shared one-hour problem-toast limit instead. Failed delivery remains an error. Without an alert command, failures still return nonzero and persist in the error ledger and run history. `ratatoskr job-status` returns the last start/completion/result, sync and updater ledger errors, the last 64 outcomes and the last 64 KiB of each scheduler log. A start without a completion record is shown explicitly.

Tray runs write reports to `sync.stdout.log`, errors to `sync.stderr.log`, and every started run to the existing job ledger/history. Logs are bounded; lock-busy attempts defer without overwriting another run. A broken configuration uses a safe bootstrap ledger beside the config, under `<config filename>.diagnostics/startup/`. Diagnostic failures appear in the tray status and stderr; no modal is shown. macOS retains launchd logs, rotating each to `.1` beside it at 1 MiB, so each is bounded at 2 MiB. Failure lines in `sync.stderr.log` start with their time, so an old failure cannot be mistaken for a current one; `sync-history.json` and `ratatoskr status` show the current state. The obsolete Windows background helper is no longer built or packaged. See [upgrade compatibility](releases.md#windows-tray-migration).

For existing unmanaged imports, the legacy bulk `ratatoskr adopt` backs up existing matching target directories and global files with corresponding source content before recording ownership. It does not write generated output. Review `plan` before applying: adopted files absent from source are scheduled for removal. `ratatoskr restore` accepts the backup directory printed by adoption, verifies every stored hash, and refuses current hand edits or unmanaged overwrite. Archiving a source skill moves it into `.ratatoskr-archive` on the same volume.

## Former target locations

Removing a harness from a machine profile's `harnesses` or `project_harnesses`, switching between `staging` and `live`, or changing a target's root, skills directory or global instructions path can leave previously owned files outside the new targets. `plan` lists these as pending decisions in `stale_targets` and `conflicts` and returns 1, like any blocking conflict; `status` also returns 1 for pending work. Apply, reviewed Apply and background sync refuse to write until every location is decided. A live → staging switch therefore preserves live files until you explicitly choose what to do with them. Adoption and ordinary conflict actions also wait for these decisions, so their workspace backups remain restorable within current targets.

Ratatoskr records the harness for each target when applying or adopting it. Former skills directories and global instructions files belonging to that harness share one decision, even after its definition changes or is removed. Older manifests without that record use path-only labels and separate decisions for each former skills directory and global instructions file. Review the paths in the preview even when a harness label is available. Changing a skill's `[target]` selection remains an ordinary removal inside an active target.

For SSH-only machines, use the same preview/resolve process as conflict resolution:

```sh
ratatoskr stale-target list
ratatoskr --json stale-target list
ratatoskr stale-target preview "$former_target" --action forget > decision.json
ratatoskr stale-target resolve --preview decision.json
```

Use the exact path from the list as `$former_target`: the first former skills directory in path order for a grouped harness, or the former global instructions file when no skills directory is stale. Choose `--action remove` instead of `forget` to archive installed copies. Preview always emits JSON; resolve accepts that complete saved JSON. Do not edit the preview. Each decision changes ownership, so generate the next preview after resolving the previous location.

- **Forget / Leave files and stop managing them:** releases ownership without touching any installed file. Re-enabling that target later reports the existing copies as unmanaged; review them and use `adopt` to take ownership again.
- **Remove:** renames the previously owned skill directories and global instructions files in the decision into dated `ratatoskr-backups` folders beside their respective former targets. A grouped harness decision can span volumes; each target is archived locally using renames. Whole skill directories include hand edits, runtime artifacts, untracked files and empty directories; unrelated skills in the same skills folder stay untouched. If a former skill directory overlaps a current target, only its stale owned files move. Nothing is deleted. The preview lists every archive path. The printed primary archive path and each additional archive contain an identical `receipt.json`, with the complete reviewed fingerprints and original-to-archive path mapping. To recover, check that each original destination is absent, then move each archived entry from `moves` back to its original path. Ownership is not automatically restored. These archives are separate from `ratatoskr restore` workspace backups.

Previews call out owned files whose bytes or executable state differ from the manifest, including missing files. Resolution rechecks the full location, file permissions, manifest and target configuration under `apply.lock`. A changed preview is refused with “changed since preview; review again”. Failed moves or ownership writes roll moves back; any rollback failure reports the exact original and remaining archive paths. Symlinks, corrupt manifests, and manifests belonging to another source or machine remain hard errors.

The desktop offers the same choices in **Needs attention → Former target locations**, followed by a verified preview and a separate confirmation.

## Codex legacy cut-over

Codex's preset installs skills in `.agents/skills`. Codex also discovers `~/.codex/skills`; same-named copies can both appear. When Codex is enabled, **Needs attention** lists legacy duplicates even in staging. Live Apply (including CLI/background sync) refuses to proceed until you explicitly retire the old copy or choose **Keep both copies**. Nothing changes before that choice.

The explicit **Back up and retire the old copy** action previews every file and fingerprint, including runtime artifacts. **Back up and retire old copy** moves the entire old directory on the same volume into `~/.codex/ratatoskr-backups/`, outside scanned skill folders, and saves a JSON receipt, including any prior Ratatoskr ownership records for that skill. Archived paths are released from the old ownership manifest so the new target can be applied. No files are silently deleted. Changed files or a redirected backup invalidate the preview. For manual recovery, move the archived directory back to the original path recorded in its receipt after checking for an existing destination. This archive is separate from `ratatoskr restore` workspace backups.

**Keep both copies** preserves every legacy file and releases any old Ratatoskr ownership so that copy stays unmanaged. The decision is local to this workspace and records the reviewed file hashes, permissions and configured destination. A changed old copy or destination needs a new decision.

Alert credentials use references to **gopass**, **macOS Keychain**, **Windows Credential Manager**, or **environment variables**. The Settings form defaults to gopass when the selected machine declares that capability. Only names are stored locally; credentials are resolved for each delivery, and resolution failures stay visible in Activity and scheduler output. Existing environment-name settings migrate when saved. See [alert reference fields](desktop-api.md#structured-alert-settings).

## Resolve conflicts

The desktop shows each conflict's cause, installed-versus-rendered diff and mapped source. Preview an action, inspect its file effects, then explicitly choose **Back up and execute this action**. A changed source or destination invalidates the preview.

- **Copy edit back to source:** available only for one mapped file without conditional comments, variables or injected frontmatter. The core validates the installed bytes as source before writing; a chosen variant maps to its actual variant file. Other targets remain pending until Apply is reviewed.
- **Discard edit and reinstall:** backs up current bytes and ownership, then replaces only the selected conflict with rendered source. For an unmanaged directory, the preview includes extra files that will be backed up and removed.
- **Take ownership as-is:** backs up and records current bytes or absence. Differences from source remain pending; a later Apply replaces adopted content.
- **Edit mapped source:** for templates, edit the actual source directly, validate and preview the source diff, then back up and save. This leaves installed files and their ownership unchanged; review the conflict again afterwards.

CLI equivalents use the same core. `conflict preview` always emits JSON; save it for the explicit second step:

```sh
ratatoskr conflict preview "$installed_file" --action reinstall > resolution.json
ratatoskr conflict resolve --preview resolution.json
```

Actions are `copy-back`, `reinstall` and `adopt`. `conflict source "$installed_file"` reads its mapped source; `conflict edit-source "$installed_file" --input "$edited_source"` validates and emits a manual-edit preview for the same `conflict resolve` step. `restore` accepts the backup directory printed by resolution. Hashes, source mappings and destination boundaries are verified before restoration; resolve other outstanding conflicts before restoring. Restoration reinstates original ownership, so a restored hand edit is visible as a conflict again.

`ratatoskr skill preview "$skill_name" --machine "$machine" --harness "$harness"` renders saved content. `--markdown` and `--metadata` accept draft files; `--project` selects a registered project source. The desktop debounces both editors and ignores stale asynchronous results. Binary output is labelled; no template logic runs in TypeScript.

## Updates and operating limits

Official GitHub Releases and the trusted public signing key are built into both applications. No per-machine key setup is needed. Automatic updates default to **00:00 local time**; change the time or switch them off in **Settings → Updates**. The equivalent configuration is:

```toml
[updates]
automatic = true
time = "00:00"
restart_open_app = true  # macOS only
```

On Windows, **Open at login** uses Tauri autostart and defaults off; owned-task migration enables it to retain logon sync. On macOS the toggle is retired. Each launch disables any old login entry and reports cleanup failures. Closing the window quits the app, after the unsaved-changes prompt when needed. Background sync uses the independent launchd helper.

On macOS, the bundled launchd helper owns automatic updates. After the latest local nightly slot it checks once, catching up after sleep. Failed checks retry hourly; a successful check avoids networking until the next slot. The check compares the version of the installed app, not of the helper, and a `ratatoskr` symlink into the app bundle counts as the bundled helper: it never updates itself separately. If the app is open, it installs the update, restarts and reopens its window in the background as soon as it is not in focus and has no unsaved edits, open dialogs or running operations. Turn off **Restart to update when Ratatoskr isn’t in focus** to keep a newer release pending until you close the window. With the window closed, a later helper tick starts a windowless updater, installs the signed bundle including its helper, and exits. Install attempts are at least one hour apart. Automatic updates require Background sync; Settings still offers manual Check/Install without it. Interactive launch never waits for a network check.

On Windows, the resident Rust scheduler reevaluates the local clock every minute. The first startup catches up before editing. Later window opens use current job status rather than replaying that startup result. A missed window opens one persisted hour for installation. This may relaunch during the daytime once unsaved edits and operations are clear. Busy retries never extend that hour. Attempts, successes and pending updates persist across launches.

Manual **Check** records a successful check but does not open a catch-up hour or queue the discovered update for automatic installation at the next launch. Use **Install** to install it manually; the independent automatic schedule still applies.

Agents and scripts update the desktop app without touching its UI. Use the bundled CLI (`/Applications/Ratatoskr Skill Sync.app/Contents/MacOS/ratatoskr` on macOS, `ratatoskr.exe` beside the Windows app):

```sh
ratatoskr update --desktop           # queue a signed update; returns immediately
ratatoskr update --desktop --status  # last request and its result; exit 1 if it failed
```

The running app picks the request up within seconds. It uses the same signed updater, unsaved-edit wait and apply/sync/schedule locks as nightly installation, but ignores the nightly window and the automatic-updates switch. If the app is not running, the command starts a headless one-shot on macOS or the hidden tray app on Windows. The command refuses if another copy of Ratatoskr is running from a different location. The result reads `already up to date`, `installing <version>` (until the restarted app confirms it), `installed <version>` or `failed`. A request waits, with no result yet, while edits or operations are in progress. Failures, including an installer that leaves the old version running, also appear in `job-status` and alerts.

On macOS, `--background` creates no window, WebKit renderer or Dock icon. It settles the preceding install, processes its request and exits. With nothing pending it exits immediately. A 30-minute deadline records failure and alerts; exit waits through any bundle replacement critical section. Opening the app during headless work creates a real window. Requests targeting an open window restart visibly; windowless processes restart headlessly and their successor settles Installed and exits. Windows unattended launches and restarts keep the tray running without creating a window or WebView2 renderer. The signed-update supervisor and installer behavior are unchanged.

On macOS, two completed nightly windows of failed helper checks alert with the last error cause. Transient failures that recover on hourly retry send no alert. An unanswered or failed install request is reported after one hour, including its cause. Corrupt/unreadable helper state is a monitoring alert. Unchanged delivered errors repeat after 24 hours; recovery is sent once only for a problem actually delivered. Migration from an old watchdog baseline checks first, avoiding a fresh false overdue warning on a current machine. Windows retains its resident-session monitoring.

The standalone helper checks at most once per local day, at or after the configured time, before sync. Its next run uses the new binary. It never monitors a desktop, even with an old desktop ledger; stale overdue/monitoring errors are cleared. Bundled macOS helpers update with the app bundle. Update failures remain separate from content sync.

Forks may explicitly set `updates.endpoint` and/or `updates.public_key`. The UI prominently labels active overrides. See [release operations](releases.md) for the signing trust root and GitHub secrets. Cryptographic update signatures are separate from Apple notarization and Windows publisher signing.

The ownership manifest belongs to one source and machine. Symlinks, traversal, case collisions, overlapping roots, conflicting variants, and malformed source files fail validation. There is no force-overwrite option. An OS lock serializes Ratatoskr applies; the desktop additionally refuses a plan that changed after review.

Each file and manifest replacement is atomic; the entire output tree is not a transaction. An I/O error midway can leave partial changes, which the old manifest exposes as conflicts. Other editors can still race the helper. Backups are not automatic snapshots of every sync.

Project Git status covers its registered source and marker, using local upstream references without fetching. A missing upstream stays visible. `sync` contacts the content upstream, but never resets, stashes, rebases, or force-pushes.

[Desktop command API](desktop-api.md) · [Architecture](design.md) · [Branding](branding.md) · [Contribution rules](../AGENTS.md)
