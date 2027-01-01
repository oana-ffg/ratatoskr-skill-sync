# Desktop command API (0.2.2)

PR #2 provides the Rust implementation, CLI equivalents and Tauri endpoints for the UI redesign. The desktop uses Svelte 5 and CodeMirror 6; structured edits use the same Rust core as the CLI. All command failures propagate as rejected invocations with contextual error text.

## Central source publication

The source-writing commands `save_global_instructions`, `save_skill_draft`, `set_skill_enabled`, `archive_source_skill`, `rename_source_skill`, `create_desktop_skill`, `add_skill_resource`, `save_structured_source`, `add_agent_target`, `resolve_conflict` (source actions), and `restore_workspace` (source restoration) run on a blocking worker and use the shared desktop source transaction. Central edits commit only actually changed paths, install locally, and then push the deploy upstream under `sync.lock` → `apply.lock`; monitored-project edits write and install without Git publication; CLI writers remain write-only. Setup (`connect_workspace`) initializes/connects/clones before an existing content workspace is available and does not publish edits.

`read_workspace().plan.content_status` and `read_content_status()` expose `{changed_files, outgoing_commits, upstream, error}`. Unknown counts/upstreams remain nullable and inspection errors stay visible. The small status endpoint lets the UI update publication state after a rejected save without replacing a dirty editor. `push_content()` validates the deploy branch/upstream and pushes existing commits under the same locks, returning a snapshot; it never stages or commits files. Source-edit snapshots include `source_edit: {installation, publication}`. Installation is `{status: "installed"}`, `{status: "not_installed", error}`, or `{status: "not_required"}` for backup restoration; publication is `{status: "published"}`, `{status: "not_required"}` or `{status: "not_published", error}`. Errors before writing reject. Commit failures retain source bytes and return neither-installed-nor-published outcomes. Push failures retain the local commit and installation with the explicit reason and Push now recovery. Installation errors never skip pushing. Saved editors become clean for partial outcomes, with a persistent notice; complete outcomes show none. Ordinary reads omit `source_edit`. Explicit Push now still rejects on failure.

See [desktop save/freshness behavior](usage.md#desktop-saves-and-content-git-state). Source hashes and serialized conflict previews are revalidated after a successful clean-checkout fast-forward. Fetch/fast-forward failures stop before writing.

## Workspace reads

`read_workspace()` rebuilds the snapshot from current on-disk settings, machine mode, plan, job history and legacy copies; it has no resident snapshot cache. The frontend serializes automatic reads, records their start time for the header, defers them while drafts or mutations are active, and visibly retains the last good time on failure. Activity consumes this shared snapshot rather than a separate jobs read.

The snapshot's `skills_error` is null when its skill list was read successfully. A non-null message means `skills` is unavailable, not an empty list; the UI shows the error and suppresses numeric skill counts.

`workspace-window-visible` is a native window event with no payload. The shared native open path emits it after show/unminimize/focus. Windows close destroys the window while the tray stays alive; macOS close destroys it and quits. Native focus and resize events additionally cover ordinary focus and minimize/restore. The frontend confirms native visibility before refreshing.

## Conflict review and recovery

- `preview_conflict({path, action})` returns a `ResolutionPreview`; actions are `copy-back`, `reinstall`, `adopt`. Copy-back is refused for variables, conditional comments, injected frontmatter, missing installed files and missing source mappings.
- `read_conflict_source({path})` returns the actual mapped source document, including selected variant files and global instructions. Binary files reject text editing.
- `preview_source_edit({path, text})` validates a manually edited source draft and returns an `edit-source` resolution preview.
- `resolve_conflict({expected})` accepts the **complete serialized JSON preview**, recomputes it under the operation lock, backs up actual installed bytes, missing-file state, original ownership and any affected source, and returns `{path, workspace}` with the backup directory and Save outcomes. It rechecks again after backup before attempting installation/publication. Do not reconstruct or edit preview fields in the client.
- `restore_workspace({backup})` verifies the existing backup format plus the optional source/ownership extensions, restoring the prior state. A source changed after the backed-up action is refused. Current conflicts must first be resolved. Restored hand edits reopen conflicts.

The snapshot plan retains human-readable `conflicts` for CLI compatibility and adds `conflict_details` containing `path`, `kind`, `diff`, mapped `source` and `copy_back_blocked`. Kinds are `hand-edited`, `removed`, `permission-change`, `unmanaged-collision`, and `unmanaged-directory`. Directory actions enumerate individual effects. Binary/large text diffs are null; effect hashes and executable state remain available. Adoption records ownership as-is; desktop conflict actions then attempt to install current source differences. CLI adoption remains write-only.

## Former target decisions

`read_workspace().plan.stale_targets` contains former locations with `path`, nullable `harness`, `files`, and previously owned skill `roots`. File records include absolute `path`, `owned`, `modified`, recorded/current fingerprints (nullable for untracked/missing files), and current protection metadata. `modified` flags byte or executable-state differences from the ownership manifest. Untracked files inside archived skill directories are also enumerated. Directory permissions and the exact archive roots are part of the verified payload. Targets with a harness identity recorded at apply/adopt time share one location per harness, combining former skills directories and global instructions files. Its `path` is the first former skills directory in path order, or the global instructions path when only instructions are stale. Old manifests without recorded identities retain per-path decisions and a null `harness`. These decisions also appear in `plan.conflicts`, blocking Apply and existing background sync/alerts without degrading the snapshot to “Preview failed”.

- `preview_stale_target({path, action})`, where action is `forget` or `remove`, returns `StalePreview` with the location, action, nullable primary `archive` destination, all `archives` directories (empty for Forget), and a revision binding the ownership and configuration.
- `resolve_stale_target({expected})` accepts the complete serialized preview, verifies it under `apply.lock`, and returns the archive path for Remove or null for Forget. It runs on a blocking worker under the desktop mutation guard. Do not reconstruct or edit preview fields. A successful resolution needs a new workspace read.

Forget releases only reviewed ownership. Remove uses same-volume renames into a local archive beside each former target, with an identical JSON recovery receipt in each archive containing the complete grouped mapping, including edited and untracked bytes inside owned skill directories. Unrelated skills are preserved. It releases ownership only after moves succeed, rolling moves back if a later operation fails and reporting exact paths for incomplete rollback. Recovery is manual using the receipt's `moves` mapping; `restore_workspace` retains its current-target boundary and does not accept these archives. See [CLI and recovery instructions](usage.md#former-target-locations).

## Rendering and editor analysis

- The `read_workspace` snapshot's `preview_targets` lists enabled `{machine, harness}` pairs from all source profiles.
- `preview_skill({name, project, markdown, metadata, machine, harness})` renders an isolated draft with the deployment renderer. Returns resource-relative paths and text, with null text for binary output. Empty results mean the skill is disabled or excluded. Template context preserves the selected profile's values; destinations stay isolated even for a different OS/live profile.
- `analyze_skill({name, markdown, machine, harness})` returns `blocks`, `variables`, and `diagnostics` using the **same parser, variable resolver and frontmatter validator** as rendering. Every range is half-open `{from, to}` measured in **UTF-16 code units**, suitable for CodeMirror/JavaScript string offsets. Blocks include whole/opening/body/closing ranges, selector arrays, selected-context activity and reachability across enabled machine × harness contexts. Variables include their name, selected-context activity and resolved scalar value or null. Diagnostics include severity (`error` or `warning`), message and range.

Analysis diagnoses parser errors, unknown active variables, malformed substitutions, invalid YAML/identity/description and blocks matching no enabled target. It analyzes the supplied Markdown independently of `skill.toml` targeting; use `preview_skill` to validate metadata, variants and final selection. Frontmatter diagnostics use the frontmatter range; errors without a narrower source location use the document range. Neither analysis nor preview writes the real source or installed output.

## Global instructions

- `read_global_instructions()` returns `{file, text, hash}` for `global/AGENTS.md`. A missing file reads as empty text; its hash creates the file on save.
- `analyze_global_instructions({markdown, machine, harness})` returns the same `blocks`, `variables` and `diagnostics` shape as `analyze_skill`, without frontmatter checks.
- `preview_global_instructions({markdown, machine, harness})` renders the draft with the deployment renderer for one enabled target. An empty string means that target receives an empty file.
- `preview_global_instructions_path({machine, harness})` gives the target's instructions file, including a live `global_root` such as Codex's.
- `save_global_instructions({markdown, expectedHash})` refuses stale hashes, blank text and conditional-block errors, then validates the draft for every machine × harness under the operation lock. As with `save_skill_draft`, the current machine must render without errors, including in unrelated skills; on other profiles only problems introduced in `global/AGENTS.md` block the save. Returns a snapshot.

`write_source_file` refuses `global/AGENTS.md` because it validates only the current machine.

## Agent definitions

- The snapshot's `presets` lists documented defaults with official source URLs.
- `preview_agent({target})` returns a source document with candidate `harnesses.toml` text and the original content hash. Existing text/comments are preserved, with the new definition appended. Duplicate tags reject.
- `add_agent_target({target, expectedHash})` validates and saves the definition using the expected source hash, returning a snapshot. Enable its tag in intended machine profiles separately.

`target` contains `tag`, `global_folder`, `project_folder`, `instructions_file`, and nullable `instructions_folder`. The last field supports Codex's separate instruction location. Preset scope is global skills/instructions plus project skills; this release does not generate project instructions. See [verified preset paths](agent-presets.md).

## Background work and login

- `read_job_status()` returns `last_run` (start/completion Unix seconds and error), `current_error` from the sync and stuck-sync dedup ledgers, separate updater errors, and bounded logs/history. A missing completion is explicit. All errors are persisted even without a notifier, and failed notification deliveries remain retryable.
- The snapshot's `helper` is the executable bundled beside the desktop or an executable standalone helper found on absolute PATH entries; a missing helper is reported in `helper_error`.
- `preview_schedule({seconds})` and `enable_schedule({seconds})` detect the helper themselves; clients cannot substitute another helper between preview and installation by submitting a path. `disable_schedule()` preserves existing schedule ownership checks.
- On Windows, `login_enabled()` reads the Tauri autostart state. `set_login_enabled({enabled})` changes it explicitly and returns the verified state. Plugin registration never enables autostart by itself; default is off.

Existing `read_workspace`, configuration, project, sync/apply and update commands remain available. Nightly updates must continue to guard all unsaved editor/form state in the replacement UI.


## Structured desktop editing

- `editor_view({markdown, metadata})` returns description, UTF-16 frontmatter range and parsed metadata values. It does not rewrite source.
- It also returns `description_sections` (ordered shared/conditional text with nullable selectors) and `description_error` for malformed description conditions, keeping source mode available for repair. `edit_skill_draft` accepts `description-section` with an `edit` of `text` (`index`, `value`), `append` (`value`, `selectors`), `only` (`index`, `selectors`), or `remove-only` (`index`). Indices address the current decoded description sections; Rust preserves all other source fields and body bytes.
- `edit_skill_draft({markdown, metadata, edit})` returns draft Markdown/metadata only. `edit.kind` is `description` (`value`), `metadata` (`path`, nullable typed `value`), `only` (`from`, `to`, `selectors`, `existing`), `remove-only` (`from`), or `variable` (`from`, `to`, `name`). Conditions use the shared parser. All offsets are UTF-16 source offsets, before display newline normalization.
- `save_skill_draft({name, project, markdown, metadata, markdownHash, metadataHash})` validates both drafts together, checks both hashes, and saves only changed files under the operation lock. A second-file failure rolls back the first file when possible; process termination is not a two-file transaction.
- `create_desktop_skill({name, project, description})` constructs valid frontmatter in Rust. `rename_source_skill({name, project, newName, expectedHash})` explicitly renames the directory and identity. `archive_source_skill({name, project})` moves the whole skill directory into `.ratatoskr-archive` under the operation lock, without deleting anything, and returns `{path, workspace}`.
- `read_structured_source({file})` returns `{file, hash, values}`. `save_structured_source({file, hash, values})` changes only differing fields and validates the candidate content before saving. Existing comments, unrelated values and separators are preserved.
- `reconcile_structured_source({file, hash, values})` settles a save whose outcome is unknown, such as one that wrote the file and then failed to refresh. It returns the file like `read_structured_source` when it still holds the content `hash` identifies or exactly `values`, comparing the parsed TOML rather than JSON values; anything else is the usual source-changed conflict. It never writes.
- `read_local_settings()` returns `{settings, hash}`. `save_local_settings({candidate, expectedHash})` rejects stale configuration and preserves unrelated source formatting. Workspace/project locations require their dedicated actions. `reconcile_local_settings({candidate, expectedHash})` settles an unconfirmed save the same way and returns `{settings, hash}`.
- `list_values({machine, harness})`, `list_skill_resources({name, project})` and `skill_target_statuses()` provide the pickers, file panel and library inclusion indicators.
- `add_skill_resource({name, project, file, from})` imports a new resource/variant after isolated validation; existing files are refused.
- `preview_skill` files add `body` for the core-stripped Markdown body of SKILL.md. `preview_install_path({name, project, machine, harness})` gives the selected profile's real installation destination. `different_preview_lines({text, versions})` returns aligned line indices for preview highlighting.
- `choose_folder()` and `choose_resource()` use native dialogs, returning a selected path or null on cancellation.

## Legacy Codex cut-over

Snapshots include `legacy` duplicates when an enabled local Codex profile installs outside the legacy skill root. `preview_legacy_resolution({name})` returns every file's SHA-256/executable state and the proposed same-volume archive destination. `resolve_legacy({expected})` accepts the complete serialized preview, rechecks it under the operation lock, saves a receipt and renames the full directory. The receipt includes any selected legacy ownership; only archived paths are detached, and a failed ownership update rolls the rename back. It refuses changed content, symlinks, existing backups or redirected archives. `keep_legacy({expected})` accepts the serialized duplicate, rechecks its complete fingerprint under the operation lock, releases any old ownership without modifying the copy, and records the choice in local state. Changed legacy bytes, permissions or a changed destination invalidate that decision. Live core Apply blocks unresolved duplicates, including CLI and scheduled sync. Recovery uses the archive receipt; these archives do not use the workspace restore format.

## Structured alert settings

Local settings support optional `[alert]` with `kind = "system"`, `"pushover"` (`token`, `user` references), or `"ntfy"` (`url`, optional `token` reference). A reference is one of:

- `{kind: "gopass", entry}`: resolves `gopass show -o` for the named entry.
- `{kind: "keychain", service, account}`: resolves a generic password item from macOS Keychain.
- `{kind: "windows-credential", target}`: resolves a generic UTF-16 text password from Windows Credential Manager.
- `{kind: "environment", variable}`: reads the named environment variable.

Only references are serialized; credentials are read on each delivery. Store access failures propagate to CLI/scheduler errors and the corresponding Activity error ledger, remain immediately retryable, and never include provider stdout/stderr. The macOS helper includes standard Homebrew tool directories when resolving gopass. UI defaults come from the selected machine's `gopass` capability, then its native secret store. ntfy delivers push notifications to subscribers of the configured HTTPS topic.

v0.2.1 `token_env`/`user_env` fields are accepted as environment references and replaced with canonical reference tables on save. Custom commands continue to use `alert_command` argv with no shell.

Plans include `install_targets` with the renderer's harness, skill root, instructions file and project scope, plus `staging_root` when staging is active. Review groups by skill × agent × project; the badge counts these groups, unresolved legacy copies and otherwise unrepresented errors once each. File details expand inside their group. Apply names its write/removal count and shows the effective staging or real destinations.

`update_desktop({install})` returns `{message, available, installed}` from the native updater. Settings offers installation only after an available result and restart only after a successful installation; it does not infer state from the message text. A manual check records successful-check health but does not consume an automatic slot, open a catch-up hour, or persist pending installation for a later launch. On Windows, a manual check invalidates the process’s queued automatic update and the automatic schedule still applies.

### Updates without a workspace

`ratatoskr update --desktop` writes `desktop-update-request.json` in the app-data directory. The app polls for it every five seconds, writes its answer to `desktop-update-response.json` (`current`, `installing`, or `failed`), and records the final `installed` or `failed` outcome after restarting. Only the CLI/helper writes the request and only the app writes the response. Each request names the desktop executable that must carry it out; other copies ignore it. The running app holds `desktop-instance.lock` and records its executable in `desktop-instance.json`. The CLI reads them to decide whether to start the app (directly, with `--background`) instead of going through the OS launcher, which would activate or reopen it. Both platforms forward interactive second launches through the single-instance plugin; on macOS this can create the window in an existing headless process.

`read_update_settings` returns the effective `endpoint`, `override_active`, `automatic`, and `time`. `startup_update` and `update_desktop` work before a workspace is connected, using compiled official defaults. Existing configurations retain their update overrides. `read_local_settings` and `save_local_settings` remain workspace operations; onboarding Settings displays the default schedule and exposes manual check/install/restart without invoking those operations.

## Windows tray sync

`background_status()` returns null on macOS and a Windows status with `paused`, `interval_seconds`, `running`, `last_success`, `skills`, `login_enabled`, `error` and `migration_error`. Pause suppresses automatic runs; an explicit Sync now can still run once. `set_background_preferences({paused, intervalSeconds})` changes only non-null fields, preserving the other stored preference; `migrate_background()` requests another safe legacy-task migration. Owned-task migration enables hidden login startup before removal; failure to enable it preserves the task. `login_enabled` reflects the actual saved setting, and tray settings warn when it is off. On Windows `sync_workspace()` requests the same resident controller used by the tray menu; the response is a current snapshot, not a claim that the asynchronous run already finished.

`set_desktop_busy({busy})` communicates unsaved work and operations. Windows `startup_update()` awaits the shared native startup decision if it is still running, including its error. After startup, later window opens return `false` and report the current `desktop_update_error` from job status. Destroying the main window clears the UI busy flag natively, while the mutation lock still protects in-flight native work.

On macOS, `startup_update()` returns immediately without networking. The app polls for update requests. Every minute it can also install a helper-discovered update if its window is not focused, no unsaved work, open file picker or dialog, or running operation remains, and `updates.restart_open_app` is on. Idle attempts are paced hourly. The app rechecks native focus and busy state after the signed download and before swapping the app bundle. The idle installer uses an atomic swap without requesting elevation. It then restarts, and the successor reopens the window without taking focus. The one-shot launch mode is `hidden`, `focused` or `unfocused`; a windowless process restarts hidden, settles any update request and exits. If the user returns during installation, the app defers restarting and the snapshot exposes `desktop_restart_pending` so they can restart from the top bar.

Windows retains `desktop-update.json`, its native nightly clock and resident monitoring. The macOS helper owns `<state_dir>/<machine>/desktop-update-watchdog.json` and never consults desktop scheduler state. The helper checks once per local slot after a success. It retries failures hourly and reports their cause after two completed windows. The workspace snapshot exposes `jobs.pending_desktop_update` as a newer version from the helper ledger for the active automatic-update settings, or `null`. The top bar offers that signed update when no work is in progress. An invalid ledger leaves the hint empty while its monitoring error remains visible in job status. A signed check that finds no update clears the matching hint when it can acquire the workspace update locks. The top bar dismisses a verified stale hint even if those locks are temporarily busy. Standalone CLIs ignore desktop ledgers. Corrupt helper state generates an alert. Migration checks before evaluating old baselines.

macOS `read_workspace().schedule_installed` exposes the existing installation record without invoking launchctl. Settings warns when automatic updates need Background sync; manual Check/Install remain available.

Tray notification ledgers store stable problem identities separately from full messages. The shared, persisted problem-toast limit is one per 3600 seconds; repeated identities do not repeat after that interval. Recovery is delivered once for each notified problem that clears. Stuck-sync watchdog alerts use a separate 24-hour deduplicated ledger (`stuck-sync-notification.json`) independently of the hourly toast cap.

## macOS headless updates and interactive lifecycle

The main-window config has `visible: false` and `create: false`. Interactive setup and Reopen create it from config, switch to Regular activation policy, and show/focus it. Close quits after the frontend unsaved-changes prompt. ExitRequested is prevented only during actual installation. Windows has a separate tray lifecycle, described below.

A background argument or saved restart intent creates no window/webview and uses Accessory activation policy. Startup settles old Installing responses, processes pending requests and exits when none remain. Contended locks retry at five seconds. A 30-minute deadline records Failed and alerts; active bundle replacement finishes before exit. Headless lifecycle failures go to the update ledger or stderr, never modal dialogs. Visible lifecycle failures retain frontend/native presentation.

The helper persists newer releases and defers while any desktop instance runs. When idle it writes/reuses a request and launches headlessly, pacing attempts hourly. An unanswered or failed request after an hour alerts with its version and cause. A manifest success alone cannot clear an install failure. Update reporters share notification locking, 24-hour unchanged-error repeats, and one recovery for delivered problems.

An interactive second launch/Reopen during headless work creates a window in that process. The final restart decision runs on the main thread: an existing window restarts visibly; otherwise `prepare_quiet_restart` and a `--background` successor settle Installed and exit. This also handles a v0.2.21 predecessor's request/response and hidden restart intent.

Each macOS launch disables any old autostart entry and surfaces failures. Settings removes its login toggle and warning, using the helper schedule for unattended work. Windows retains its login preferences and warnings.

### Windows window lifecycle

Both platform main-window configs set `create: false` and `visible: false`. Windows background startup consumes restart intent without constructing a window. Tray Open, tray left-click and interactive second launch enqueue serialized creation from that config on a worker thread, then show/restore/focus on the event thread. Lifecycle failures reach tray reporting, including failures inside the worker. A native getter detects the retiring window between its Destroy message and Tauri's removal of the label; the worker waits up to five seconds for Destroyed before rebuilding, and reports the original failure if no destruction occurs.

The frontend close guard protects unsaved edits on both platforms. Windows grants destroy only for `main`, clears busy on Destroyed, and keeps the tray running by preventing only `ExitRequested { code: None }`. Explicit tray Quit (`Some(0)`) and restart (`Some(RESTART_EXIT_CODE)`) remain available without a window. Restart intent uses window presence as the foreground decision. Windows sync, login registration, nightly policy, notifications and signed-update supervision are independent of the window.

## Reviewed Apply replies

`apply_workspace({expectedPlan, onProgress})` returns `{status: "applied" | "plan_changed", workspace: Snapshot}`. The plan-changed reply carries the fresh plan captured under `apply.lock` and performs no writes. The UI immediately replaces the plan and shows “Already installed by background sync” when no changes/conflicts remain, or asks calmly to review the fresh plan. Genuine failures still reject; refresh never clears unrelated errors.

`resolve_conflict` returns `{path, workspace}` so saved source/installed-only resolutions preserve their backup receipt and both Save outcomes. `archive_source_skill` uses the same shape. Other source-edit commands keep returning Snapshot.

The Needs attention Apply button is shown only when background sync is off: `schedule_installed` controls macOS, and Windows `background_status` is active when unpaused with no migration error. Platforms with neither scheduler allow manual Apply. Windows status must load before offering Apply; failed status reads remain visible and do not guess that sync is off.
