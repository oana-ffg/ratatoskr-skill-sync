# Releases and signed updates

## Windows update recovery

The old Windows updater, including 0.2.18, 0.2.19 and 0.2.20, exits the tray after launching NSIS in
passive mode. If installation aborts, the installer can remain on its failure
page and never restart the tray. Sync and tray notifications then stop. Downloading
a newer release cannot repair an already stopped updater; a running older
updater also performs its next handoff using its existing code.

If affected, close the aborted setup window and run the Windows setup executable
from the [official releases](https://github.com/oana-ffg/ratatoskr-skill-sync/releases/latest).
Open Ratatoskr afterward and check **Activity** for a new successful sync. The
installer preserves your content checkout and configuration. Restarting the old
app alone may retry the same update before its first sync, so reinstall before
restarting when that retry also aborts.

The supervisor ships in 0.2.21 and takes effect once 0.2.21 is installed. It waits for the old desktop process to exit before starting
NSIS, uses silent mode with a two-minute deadline, and restarts the hidden tray
on success or failure. On failure it restores the previous desktop and CLI
executables and retains both the backup and any partially installed executables.
Successful manifest checks do not erase an installation failure. It clears once
the app runs the failed version or newer, through a later supervised installation
or a manual setup. After a failed or skipped rollback only a later supervised installation clears
it, because the running version does not prove the other files are intact. Failed restarts trigger a Windows
notification from the independent supervisor, without requiring the tray.
If Windows refuses to terminate a timed-out installer, the supervisor preserves
the files and alerts instead of racing an installer that could still overwrite them.

Evidence from the three most recent update attempts is retained under
`%APPDATA%\io.github.oana-ffg.ratatoskr-skill-sync\windows-install-*`; each holds
a full set of binaries, about 45 MB, and older ones are removed when the next
update starts. If one cannot be removed, that update stops and reports the folder. The latest outcome is `windows-install-result.json` beside those folders.
Executable rollback restores sync but does not roll back all NSIS registry or
shortcut changes; rerun the installer if installation was interrupted partway.
Windows notification settings can suppress toasts. Detecting arbitrary tray
termination outside an update still needs a separate watchdog or external
freshness monitor; this change supervises the update transaction only.

Two options for that separate policy are an opt-in per-user Windows task that
checks a tray heartbeat every five minutes and restarts/alerts when sync is
expected, or an external monitor that alerts when the machine's last successful
sync becomes stale. The local watchdog must distinguish an intentional **Quit**
or disabled login startup from a crash; an external monitor needs an explicitly
configured destination. Neither is installed by this change.

## v0.4.3 release notes

- **Ratatoskr now alerts if a background sync stays stuck for over 15 minutes** (for example, waiting on a macOS permission prompt or an unresponsive external drive), even when no second scheduled run can start. Stuck alerts use a separate 24-hour deduplicated ledger, survive process restarts, and send recovery once a sync completes cleanly (or clear after the main sync ledger records a concrete failure).
- **System notifications now have a 60-second timeout** so a hung OS notification command cannot stall the watchdog or sync.
- **Fixed two Windows tray retry loops on broken or missing configurations:** a failed manual **Sync now** no longer records a failed run every second, and a pending startup migration check no longer reloads every second while configuration is broken or missing.
- **Updated the README** to note that official macOS releases are Developer ID signed and Apple-notarized (Windows publisher signing remains unconfigured).
- Macs on v0.4.2 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.4.2 receives it through the running tray's supervised updater, with automatic updates enabled.

## v0.4.2 release notes

- **Ratatoskr now limits how long it waits for Git fetch and push, secret store commands and your configured alert command.** Git fetch and push stop after 5 minutes, secret store commands such as gopass and the macOS Keychain after 2, and a configured alert command after 10.
- **Each sync fetches only the branch it deploys.** A renamed or deleted remote branch still fails the sync.
- **A Pushover, ntfy or system notification that cannot be delivered no longer replaces the problem it reports.** You see the original problem and the delivery failure together. While the problem lasts, Ratatoskr keeps trying to deliver the original alert. On Windows, an undelivered recovery message no longer hides the overdue update reminder.
- **The desktop app opens and shows the error when a skill has an invalid target selector or no `SKILL.md`,** instead of failing to load. This applies when no old Codex copy of that skill exists. A `skill.toml` that is not valid TOML can still stop it from loading.
- Macs on v0.4.1 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.4.1 receives it through the running tray's supervised updater, with automatic updates enabled.

## v0.4.1 release notes

- **Backspace at the start of a skill now leaves its YAML header intact.** Select All and Find and Replace also stay in the skill body. Switch to Markdown source to edit the header directly.

## v0.4.0 release notes

- **An open Mac app now updates as soon as you are not using it.** After the nightly check finds a release, Ratatoskr installs it, restarts and reopens its window in the background the next time the app is not in focus and has no unsaved edits, open dialogs or running operations. It no longer waits 30 minutes or leaves the window closed. Turn off **Settings → Updates → Restart to update when Ratatoskr isn’t in focus** to keep updates waiting until you close the window.
- **A `ratatoskr` symlink into the Mac app no longer breaks its updates.** Running the bundled command through a symlink, such as `~/.local/bin/ratatoskr`, updated only that command. The app stayed on its old version while every nightly check reported it as current. The bundled command now never updates itself separately, and the check compares the installed app's version. An affected app is repaired by this update.
- Macs on v0.3.0 receive this update through the launchd helper with the window closed, or after 30 minutes out of focus with it open; that restart still leaves the window closed. Windows receives it through the running tray's supervised updater. Its update behavior is unchanged.

## v0.3.0 release notes

- **Report an issue from the desktop app.** Choose **Report Issue** to send a report to FireFun Games. Reports include the app version and OS/architecture. You can preview and opt in to sharing a diagnostic summary. If sending fails, you can copy the report and open the public GitHub Issues page.
- **See fresh status on focus.** Returning to the desktop window refreshes status and reloads clean editors when files have changed on disk.
- **Install macOS updates while the window is idle.** With automatic updates and Background sync enabled, Ratatoskr can install and restart after the window has been out of focus for 30 minutes and has no unsaved changes.
- For this upgrade from v0.2.27, leave the Mac window closed so the launchd helper can update it with automatic updates and Background sync enabled. On Windows, the running tray's supervised updater handles the upgrade.

## v0.2.27 release notes

- **Open editors pick up changes on disk automatically.** Skills, global instructions, Agents & machines and Settings reload on workspace refresh or window focus when there are no unsaved edits. Drafts stay in place while you edit.
- **Resolve save conflicts in the editor.** For skill and instruction drafts, **Review changes…** shows the latest file and your draft side by side. You can combine non-overlapping edits into a draft to review and save, reload the latest file and discard the draft, or keep your draft to overwrite the file on your next save. Agents & machines and Settings offer **Discard & reload** when there are unsaved edits. A successful discard clears the old save error.
- **Retry a partially failed save without losing the remaining edits.** If some changes in Agents & machines or Settings save before a later step fails, Ratatoskr remembers what was saved and keeps the remaining edits available to retry. This avoids a false source conflict on the next save.
- Macs on v0.2.26 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.2.26 receives it through the running tray's supervised updater.

## v0.2.26 release notes

- **New Antigravity agent preset.** Google Antigravity installs skills to `~/.gemini/config/skills` and global instructions to `~/.gemini/config/AGENTS.md`. See [agent presets](agent-presets.md) for its overlap with Gemini CLI and hosts that pass `--gemini-dir`.
- **Choose which agents write project skills.** A machine profile's optional `project_harnesses` lists the agents that render registered project skills; it defaults to all enabled `harnesses`. An empty list disables project output; global skills and instructions still use all enabled harnesses. Agents that read the same project folder, such as Codex and Antigravity with `.agents/skills`, can now both be enabled: list one of them. Previously that combination failed every live sync with "Harness output roots overlap". The desktop's Agents & machines form edits the subset, and project-skill previews only offer agents that write project skills.
- Removing an agent from `project_harnesses` leaves its installed project copies as a former-target decision, the same as removing it from `harnesses`. Nothing is deleted silently.
- Macs on v0.2.25 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.2.25 receives it through the running tray's supervised updater.

## v0.2.25 release notes

- **The find panel now stays on screen while you scroll.** In the skill and instructions editors it stays pinned under the formatting toolbar.
- **Find now shows how many matches there are,** as a browser does. The count reads, for example, **12 matches** while you type, then **3 of 12** once Enter, Next or Previous selects a match. It says **No matches** or **Invalid regexp** when there is nothing to find.
- **Pasting into Find with the right-click menu now searches right away.** Before, the search waited until you pressed a key or left the field.
- Macs on v0.2.24 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.2.24 receives it through the running tray's supervised updater.

## v0.2.24 release notes

- **Saving in the desktop app now installs on this machine right away,** then publishes to your other machines. Save installs the whole workspace whether or not Background sync is on, so there is no separate review step after an edit. If installing or publishing fails, the edit stays saved and a notice says what still needs doing, such as **Push now**. A fully successful save shows no notice.
- **Review changes is now Needs attention.** It lists pending file changes and the decisions that need you, such as conflicts, former install locations and older Codex copies. **Apply** appears only when Background sync is off; with it on, pending changes install on the next sync once those decisions are resolved.
- **A stale review no longer leaves a red error.** If background sync installs the reviewed changes first, the page refreshes and says they are already installed. If the plan changed, it shows the new plan to review.
- **Undoing a conflict resolution only restores the previous files.** It no longer installs anything afterwards, and it is committed and pushed only when it changes central sources.
- Macs on v0.2.23 receive this update through the launchd helper, with automatic updates and Background sync enabled. Windows on v0.2.23 receives it through the running tray's supervised updater.

## v0.2.23 release notes

- **On Windows, a closed window no longer keeps a hidden renderer running.** Login startup and unattended restarts create no window or WebView2 renderer. Closing the window destroys it and releases WebView2, while the tray keeps running for sync and nightly updates. Tray Open, a left-click or launching Ratatoskr again creates a fresh window.
- **Closing a Windows window with unsaved edits now asks first.** It offers Keep editing or Discard and continue, the same prompt as macOS, because closing no longer keeps the page alive behind a hidden window. A clean window closes immediately. Tray **Quit** still stops the app and syncing.
- **Reopened Windows windows show current status.** Only the first startup waits on the update decision. Later windows read current job status instead of replaying an old startup error.
- **Macs on v0.2.22 receive this update through the launchd helper,** with automatic updates and Background sync enabled and no window open. macOS behavior is otherwise unchanged, apart from the shared close prompt now saying "close this window". Windows on v0.2.22 receives it through the running tray's supervised updater.

## v0.2.22 release notes

- **On macOS, closing the window now quits the app,** with the unsaved-changes prompt when needed. No resident desktop process stays running after you close it. Open Ratatoskr any time to view or edit skills; Background sync continues through the independent launchd helper.
- **macOS updates now arrive with the app closed.** With automatic updates and Background sync enabled, the launchd helper checks after the nightly time, catching up after sleep and retrying failed checks hourly. It installs signed desktop updates through a windowless updater with no renderer. An update found while the window is open waits until it closes, then installs on a later helper tick.
- **The false macOS "Desktop update overdue" alert on a current machine is gone.** The helper checks before judging old monitoring state. Overdue now means its own checks failed for two completed nightly windows, and the alert includes the cause. Transient check failures that recover on retry send no alert. A successful check confirming the installed version is current clears stale desktop and bundled-helper update errors without opening the UI.
- **macOS background updates finish and exit.** `--background` and `ratatoskr update --desktop` no longer leave a background desktop process or renderer behind after their work finishes. Opening the app no longer waits on an update check or relaunches hidden; if you open it during a headless update, the window opens and any update restart stays visible.
- **Open at login is retired on macOS.** Any existing entry is removed at the next launch, with cleanup failures reported. The Settings warning about automatic updates now points to **Background sync**, which supplies the helper schedule; manual update checks and installation in Settings still work without it.
- **Macs on v0.2.21 still receive this update through the old path:** the running app's nightly update, Settings, or `ratatoskr update --desktop`. The old helper cannot install this release. Once v0.2.22 is installed, later automatic updates go through the helper.
- Windows behavior is unchanged: Background sync and automatic updates still use the running tray app.

## v0.2.21 release notes

- **A failed Windows update now recovers instead of silently stopping sync.** Updates used to start the installer and close the tray straight away. If the installer aborted, its "Installation Aborted" window stayed open and nothing restarted sync or told you. Now a separate process waits for the app to exit, runs the installer silently, and tries to stop it if it is still running after two minutes. If the install fails, it attempts to restore the previous executables and restart the tray, and the failure stays visible in **Activity** until it is resolved. If the tray cannot restart, or the installer cannot be stopped, that process attempts to show a Windows notification instead, which is not guaranteed to appear, and the steps below still apply. CI now runs a real signed upgrade and a real aborted install on Windows.
- **If your Windows sync is stuck:** when you see an "Installation Aborted" window and no Ratatoskr tray icon, close the window, run the Windows setup executable from this release, then open Ratatoskr and check **Activity** for a new successful sync. Your skill repository and configuration stay in place.
- **The protection starts after this update.** Installing 0.2.21 still uses the updater in your current version, so this one update can still hit the old problem. The steps above fix it if it does.
- **Undo no longer corrupts your draft.** After Ctrl+Z, a fragment like `<!-- /only.` could appear and swallow the next paragraph, and Save could use text that was not on screen. Discard now also ends the undo history, and Ctrl+Shift+Z redoes on Windows too.
- **Only blocks have real edges.** A block whose markers have their own lines now draws as a box, with the marker lines hidden. Typing stays inside it, arrow keys step in and out, and Backspace and Delete at its edges no longer break the markers.
- **The editor toolbar stays reachable while you scroll,** and applying a condition deep in a long file keeps your place. Selections are visible again over Only blocks and the active line, and a new block no longer swallows the trailing newline of a triple-click selection.

## v0.2.20 release notes

- **The desktop is much faster and no longer freezes during slow work.** Every command that touches the disk, a process or the network now runs off the main thread, including Apply. Editing no longer copies the library to disk: live preview renders only the skill being edited, from memory, and only one preview runs at a time instead of stacking up. Measured on a real library: one preview went from 850 ms and 0.9 MB written to 0.5 ms and nothing written, 64 previews at once from 35.8 s to 6 ms, the Library's skill statuses from 2.3 s to 8 ms, `plan` from 725 ms and 25 Git processes to 136 ms and 12, and the local part of Save from 890 ms to 7 ms.
- **Save, Apply and Sync now say what they are doing.** A line below Save shows the step actually running: getting the latest content, checking and saving, committing, pushing to the named remote and branch, and refreshing. Each step shows elapsed seconds after three seconds, so a slow network doesn't look frozen. **Push now**, Apply and other source edits use the same line, as does **Sync now** on macOS. Central content saves still wait for the push, so a finished Save means that content is published. Project edits and local Settings saves remain local and have no Git stages. The top bar is 16 px taller to make room for this line.
- **Saving checks what you changed.** A broken unrelated skill no longer blocks previewing or saving another skill. An existing problem in the skill you are editing no longer blocks a partial fix, while new problems are still refused. Enabling a skill refuses new problems on any machine, not only this one.
- **Project skills can be read and saved while the project's Git checkout is unhealthy.** `plan` and `apply` still refuse a broken project.
- **Background sync stops rewriting files when nothing changed.** The manifest and alert ledger are written only on a change, and launchd logs rotate at 1 MiB. Job logs load only when you open them in Activity instead of with every workspace refresh. Background failure lines are now timestamped.
- **Regaining focus reuses a successful snapshot less than 15 seconds old.** Explicit window shows still refresh, and visible windows still refresh every minute unless an edit or operation defers it.
- On Windows, the idle tray checks configuration and status every 15 seconds instead of every second. Manual requests and due syncs still wake it within a second.

## v0.2.19 release notes

- **Project skill work no longer alerts on every save.** Background sync used to fail and alert as soon as a registered project had uncommitted or unpushed skill work. The alert included file counts, so each additional edited file sent a new notification. Sync now succeeds until work has been pending for over an hour. This also applies to projects without an upstream branch, and is tracked separately for each skill, other project skill source files, unpushed commits and a missing upstream branch. The alert then names those items without counts, so continued editing does not repeat it. Project inspection errors still alert immediately. After upgrading, expect one recovery notification if the previous alert was still current.
- **Former target locations are now explicit decisions.** Removing a harness from a machine, switching between staging and live, or changing a target path no longer fails on ownership left behind. Plan lists each former location as a pending decision, and Apply, reviewed Apply and background sync wait until every decision is resolved. **Remove** archives the previously owned files beside their former target with a recovery receipt. **Forget** stops managing them without touching any file. Both are available in **Review changes → Former target locations** and through `ratatoskr stale-target list|preview|resolve`. See [former target locations](usage.md#former-target-locations).
- `apply` reports the files it added, updated and removed, in text and in JSON `applied`, instead of only saying generated files are up to date.
- `validate` warns about selector values that can never match, such as a misspelled harness, OS or `[target]` entry. The warnings do not change the exit code. Files that the selector scan cannot read, traverse or parse are now validation problems (exit 1), including in disabled skills. A missing `global/AGENTS.md`, `skills/` or `variants/` is still allowed.
- Finder `.DS_Store` files and Python `.pyc` files beside skill directories and inside `variants/`, plus `__pycache__` directories directly inside `variants/`, are ignored instead of blocking every plan. Other stray files, symlinks and Windows junctions are refused by name.
- Conflict copy-back and source-edit previews label their diff sides correctly. Previously the diff read backwards.
- Invalid identifiers now state the accepted form.
- Fix the desktop asking about unsaved changes right after a new skill was created.

## v0.2.18 release notes

- **Desktop edits to the central content checkout are now saved, committed and pushed to the deploy branch's upstream automatically.** This applies to global instructions, skills, configuration, agent targets, conflict copy-back and source restoration. Only the changed paths are committed, with your normal Git identity, signing and hooks. A failed commit keeps the saved file. A failed push keeps the local commit and reports **saved and committed locally but NOT pushed**. A persistent warning shows uncommitted and unpushed content, and **Push now** retries. Project edits and all CLI `skill` commands remain write-only.
- `ratatoskr status` reports central content Git state and exits 1 for uncommitted files, unpushed commits or unknown upstream state. Sync refuses unpushed central commits as an alerted problem instead of deploying unpublished content.
- Fix "Project is not registered" on Windows for `skill` commands that take `--project`, such as `preview`, `read`, `create` and `write`, and for `project remove`. Registration stores verbatim `\\?\` paths, and these commands now resolve a project the same way. The plain or verbatim form, a trailing separator, either drive-letter case and forward slashes all work.
- `project remove` now fails for a root that is not registered, instead of reporting success without changing anything. On Windows, a root spelled differently from the registry was previously left registered with its output ownership intact. A registered root that no longer exists can still be removed by its registered path, as shown by `status`.

## v0.2.17 release notes

- Search skills and global instructions with Ctrl/⌘F or the toolbar's Find button, including next/previous, match case, regular expressions and replace.
- Add `ratatoskr update --desktop` so agents and scripts can update the desktop app without its UI. The bundled CLI queues the request, and the running app installs the signed update with the nightly path's checks, then restarts hidden. `--status` reports the result. The app is started hidden if it isn't running.
- Stop unattended launches from taking focus. Login launches, CLI requests and the restarts after nightly or requested installs no longer activate the app on macOS, and those restarts keep the window hidden. Reopen it from the Dock or tray.

## v0.2.16 release notes

- Add a **Global instructions** screen for the shared `global/AGENTS.md`, with the skill editor's conditions, values and live per-agent × machine preview, including each agent's destination file. Saving checks every machine profile and refuses new problems, blank text or a stale source. The generic source save no longer accepts this file because it checked only the current machine.
- Restore **Archive** in the skill editor. It moves the skill into `.ratatoskr-archive` without deleting anything and shows the archive path; installed copies are removed on the next Apply. Archiving from the CLI or desktop is now refused while an apply is running.
- Remove nine unused desktop commands left over from the redesign. Newer commands or the workspace snapshot already cover them.
- Require Apple Developer ID signing and notarization for official macOS release builds, including verification of the desktop app and bundled helper. Release automation stops if publisher credentials or notarization acceptance are missing.
- Use `com.firefungames.ratatoskr` as the macOS bundle identifier while preserving existing configuration, update history, restart intent and background-job continuity. Windows identity and the update-signature trust root remain unchanged.
- Build candidates in CI, then sign and notarize the Mac artifacts on a local publisher Mac. Apple private keys stay in the local encrypted secret manager. Publication requires green CI and the signed-artifact verification described below, followed by owner approval; no manual pre-release testing is required.

## v0.2.15 release notes

- Show the actual number of skills on each project card, independently of uncommitted files and unpushed commits. Clean projects say “No uncommitted or unpushed changes”. Counts include disabled skills.
- Make the library heading count follow the selected project and search filter, matching “View skills”. Report an unreadable skill list as unavailable instead of displaying a false zero.
- Extend Chromium/WebKit UI regression tests to cover project totals, scoped browsing, search counts, and failed skill reads.

## v0.2.14 release notes

- Defer workspace refresh quietly during editing. Ordinary edits no longer trigger a red freshness warning; actual refresh failures still show the reason and Retry.
- Save the current draft through the Rust core's validation even while live preview is pending. Failed saves show the actual reason and retain the draft; retrying clears the previous save error.
- Show preview installation details only when the rendered skill applies to the selected agent and machine.
- Add an editor UI CI job in Chromium and WebKit covering delayed previews, long edits, invalid-save recovery, source conflicts, target selection, and conditional description editing. Saves exercise Rust validation and filesystem writes in disposable public fixtures; failures retain screenshots and traces.

## v0.2.13 release notes

- Add **Only for…** controls to skill descriptions. Edit shared and conditional text, change or remove conditions, and inspect each agent’s rendered description and character count in live preview.
- Validate description length after rendering, so conditional templates can exceed 1024 source characters when each target stays within the limit. Saving also checks for new failures of the edited skill across all machine profiles, including project skills, while allowing incremental repairs of existing remote errors.

## v0.2.12 security patch

- Preserve existing Unix file modes and group ownership during updates and restores; refuse native ACL and other protection cases that cannot be preserved safely. This includes macOS. Old backups without protection metadata restore with owner-only permissions. Windows security-descriptor preservation remains separate work.
- Require HTTPS throughout ntfy and Pushover notification requests, including every redirect. HTTPS redirects remain supported; a downgrade fails visibly and remains eligible for retry.

## v0.2.11 security patch

Update `rustls-webpki` to 0.103.16 and `webpki-roots` / `webpki-root-certs` to 1.0.10. These releases distrust the compromised eMudhra intermediate CA keys and update the bundled trust roots used by helper and desktop HTTPS clients. Signed-update verification and existing update settings are unchanged.

## v0.2.10 release notes

- Refresh the desktop workspace snapshot when the window is shown or focused and every 60 seconds while visible. An "As of" indicator dates the last successful snapshot; refresh failures remain visible with Retry. Refresh waits while edits, dialogs or operations are in progress, preserving the editor and current selection. Window and updater errors share the app's error reporting.
- **On macOS, closing the window now hides it and keeps the app running. Use Cmd+Q to quit; click the Dock icon to reopen the window.** Open at login launches the app hidden with `--background`, updates existing enabled login entries, and preserves opt-outs. Settings warns when automatic updates are enabled but Open at login is off.
- On macOS, the launchd sync helper now reports overdue desktop update checks after two completed nightly windows without a successful check, even when the desktop app is not running. The helper must remain running and have a working alert route. Monitoring survives app restarts; missing or legacy desktop state gets a grace period, CLI-only installs without desktop monitoring are excluded, and unreadable monitoring state is reported as an error.
- Retry alerts that have never been delivered when delivery becomes possible. A shared delivery lock prevents concurrent reporters from sending the same transition twice; delivered errors retain their 24-hour repeat interval and recovery is sent once.
- Clear the obsolete bundled-helper self-update error. Bundled helpers leave their replacement to the desktop updater and no longer record that error; other pending errors remain retryable.
- Add `ratatoskr init --state-dir` for connect, create and clone. Without an override, a custom `--config` or `RATATOSKR_CONFIG` now uses an absolute state directory beside that config, named by appending `.state` to its filename (`config.toml` uses `config.toml.state`) instead of the live default state directory. The platform-default config keeps its existing default state location, and existing configs retain their saved `state_dir`. Separate state does not redirect a machine profile's sync destinations.

Still unverified: real Dock reopen, Cmd+Q and login-launch acceptance on the Macs, and native Windows tray show/hide acceptance.

## v0.2.9 release notes

- Add `ratatoskr validate <source>` to check content across machine profiles and enabled harnesses without local configuration or writing rendered files. It reports rendering problems with their machine, harness, skill and file context.
- Fix desktops never catching up after a missed nightly update window (for example, a Mac asleep at midnight), which left macOS apps on old versions without any error. Update checks now run on a shared native Rust scheduler instead of a WebView timer, catch up after a missed window, and alert when two completed windows pass without a successful check.
- **Automatic updates can now install and relaunch during the day after a missed nightly window.** Catch-up opens one persisted hour for installation once unsaved edits and running operations are clear. If the app stays busy until that hour expires, installation waits for the next night or app launch.

The official trust root is compiled into the helper (`crates/ratatoskr-core/src/update-public-key.txt`) and the desktop updater configuration. Both use:

`https://github.com/oana-ffg/ratatoskr-skill-sync/releases/latest/download/latest.json`

`scripts/release-manifest.mjs` publishes that manifest with all six desktop/helper platform entries. Users do not configure signing keys. No public release is created by this change.

## Signing and release operations

The official key pair was generated with the Tauri signer. Its private key and password are stored in gopass and the main-only GitHub Actions `release` environment:

- `ratatoskr/release/tauri-signing-key` → `TAURI_SIGNING_PRIVATE_KEY`
- `ratatoskr/release/tauri-signing-key-password` → `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`

Load each value directly from gopass into `gh secret set --env release` over stdin. Never print secrets or write them to local files. Repository-level copies must not remain: when migrating an existing setup, verify a successful Windows candidate's update signatures using the environment copies before removing the old scope. The release build reads the committed public key from `tauri.conf.json`; no repository public-key variable is required. A release build verifies that the private and public keys agree.

1. Set matching versions in workspace `Cargo.toml`, `desktop/package.json`, and `desktop/src-tauri/tauri.conf.json`; refresh the lockfiles. Version changes require the normal PR, green CI, and approval from an agent on another harness. The author merges after approval unless Oana grants a specific bypass.
2. Dispatch **Build release candidates** from `main`. It builds Apple Silicon and Intel Mac app candidates without Apple credentials, plus the Windows x64 updater and helper with their existing update signatures. The bundled helper is prepared from the same source version. The workflow uploads candidates and cannot create or publish a release.
3. On the local publisher Mac, install the locked desktop dependencies and check out the reviewed commit at `origin/main`. Run `python3 scripts/macos-signing.py release --help` for the required run ID, public certificate, team and gopass-entry options. The command refuses a dirty checkout or a candidate run that is not a successful main-branch dispatch for that exact commit. It signs and notarizes both Mac architectures, verifies every update signature against the existing trust root, and creates `latest.json` with all six platforms. `--draft` additionally creates a GitHub draft using only the verified distributables.
4. Publish only after owner approval. CI, including the native desktop journeys on macOS and Windows, and the verification in step 3 are the release gate, with no manual pre-release testing. The local command cannot publish a release.

Final macOS distributables require Apple Developer ID Application signing and notarization, in addition to the existing Tauri/Minisign update signatures. Windows uses the signed NSIS installer directly; Microsoft publisher signing remains unconfigured. macOS uses notarized `.app.tar.gz` updater bundles. Candidate builds are not evidence that a publisher-signed release has shipped.

### Apple publisher signing

The macOS bundle identifier is `com.firefungames.ratatoskr`. The Windows bundle/installer identity, configuration paths and background job labels remain stable. Desktop update history and restart intent deliberately retain their existing storage directory on both platforms; the desktop and CLI watchdog share its path. Existing skill sources, schedules and backups are not migrated or deleted. The first transition from the old ad-hoc signature to Developer ID may require a one-time macOS permission grant. Later releases must preserve the publisher, executable identifiers and signing requirements.

Apple signing authority stays off GitHub entirely. Keep the certificate's private key and the notarization API key only in the local encrypted secret manager. Do not configure Apple secrets in GitHub Actions. The main-only `release` environment holds only the existing Tauri update-signing credentials needed by the Windows job. Pin release actions to reviewed commits.

The local publisher requires macOS 27 or later (for the encrypted `diskutil image` API), full Xcode, Python 3.9 or later, OpenSSL, gopass, Node, Cargo and the GitHub CLI. It reads the certificate key from a gopass PEM entry. The notary entry is one encrypted JSON document containing `private_key` (the downloaded PKCS#8 PEM), `key_id` and `issuer_id`. Entry names, the public DER certificate path and team are supplied as command options; private machine profiles and actual credentials do not belong in this repository.

The certificate is matched to its private key in memory, then imported into a temporary encrypted Keychain. Its encrypted PKCS#12 transport uses Keychain-compatible algorithms and a fresh random password; it is removed immediately after import. Password-bearing Keychain commands travel over stdin rather than process arguments. Both Mac candidates are signed before the temporary Keychain is deleted; it does not remain open during notarization waits. `check-identity` verifies this path on a disposable compiled probe without creating a release.

Apple's notarization tool requires a regular key file and rejects pipes. The local command therefore exposes the key only inside a temporary AES-256 encrypted disk image, with an owner-only mount and key file. The image password stays in memory. The key file is removed before detaching the image; a failed detach is retried with force for this owned temporary volume only. Cleanup failures retain the original error. SIGTERM and SIGHUP trigger cleanup as well. SIGKILL and power loss cannot run cleanup and may leave a temporary Keychain search-list entry or credential volume; inspect and remove only the interrupted run's containers before retrying. No unencrypted `.p8` is written to the host filesystem. Unlocked local credential containers remain accessible to the signing process and other processes running as that user, so signing requires a trusted local Mac.

Verification checks the Apple Developer ID chain, team, app/helper identifiers, hardened runtime and secure timestamp. Both the app and standalone helper must be accepted by Apple. Rejections preserve their nonsecret notary diagnostics. Candidates reject links, special files and AppleDouble metadata; CI strips macOS metadata from their ZIPs. The app is stapled before Python creates the updater tarball, without synthesizing `._*` entries. The tarball's member paths and types are validated before Python extraction; the extracted copy must pass publisher-signature, stapled-ticket and Gatekeeper checks. Every update signature is checked against the existing Rust trust root and its authenticated release version, including downloaded Windows artifacts. Existing tags or draft releases stop the operation before credential use and are checked again before creating a draft. No Keychain, image, secret-manager entry, candidate ZIP or diagnostic log is uploaded to the draft.

## Windows tray migration

Windows now ships the tray-resident desktop app and the console CLI. The `ratatoskrw` Cargo target, feature, packaging, release asset, paired-update logic and checks have been removed. The six-platform manifest contains desktop and CLI assets for macOS Apple Silicon, macOS Intel and Windows x64.

The signed NSIS desktop updater used by v0.2.7 still consumes the same `windows-x86_64` installer asset. The updater passes `/UPDATE`, and [Tauri CLI 2.12.3's NSIS template](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi#L298) skips the old uninstaller in that mode. Therefore an existing `ratatoskrw.exe` is expected to remain after an in-app upgrade. The new bundle has no previous-version resource-ownership manifest with which to safely identify that file; we do not delete a sibling executable by filename alone. The leftover is inert after owned-task migration, and the app never launches it. A normal interactive upgrade that runs the old uninstaller can remove the old sidecar, but the in-app update path does not depend on that.

A v0.2.7 **standalone CLI** updater requires both old helper assets and therefore refuses the new manifest before replacing either binary. That old client cannot be changed by a new manifest. Upgrade that installation with the signed desktop installer, or download and verify the new standalone CLI manually. New standalone CLI versions self-update only the CLI. No compatibility executable or unsigned alias is published.

At desktop startup, legacy task deletion requires the existing ownership record and exact local XML bytes, plus the task label derived from the configuration path and the expected state-file path. Both historical UTF-8 and UTF-16LE+BOM definitions remain recognized. Disabled tasks are deleted through the same path as enabled tasks. Migration first enables hidden Open Ratatoskr at login through the per-user Run key, then removes the owned task and records the replacement logon startup in the ledger. A login-start failure preserves the old task. Migration preserves the configured interval and enables tray sync; edited/unowned tasks are left untouched and block tray sync, with an error in the UI and job-status ledger.

Run-key autostart retains the existing preference when there is no owned task to migrate. Owned-task migration enables it to preserve the previous logon trigger. Tray settings warn when login startup is disabled. An already enabled entry is refreshed to include `--background`. Hidden windows are created hidden, avoiding a startup flash. A one-shot restart-state file in app data carries current window visibility across NSIS updater relaunch and explicit restart; foreground reopening overrides stale background launch arguments. Notification identities use stable operation contexts and typed error categories, independently for sync, migration, updates and app health. Full diagnostics remain in the UI and ledger. A persisted app-wide cap allows at most one problem toast per hour across all categories; a pending distinct problem can notify once the hour expires, and recovery remains allowed. They remain in memory during ledger-write failures; pending saves retry without repeating delivered toasts. Migration checks run at startup and when background settings open, with an explicit retry for failures. Native Windows timers preserve the nightly update window; unsaved desktop edits and core operation locks defer installation.

CI registers only harmless, far-future `cmd.exe /c exit 0` fixtures. It tests owned enabled/disabled migration, old XML encodings, edited-byte refusal, preservation of an unowned task, idempotence, and refusal of `schedule install`. The same integration executable runs under a disposable non-administrator account, with task/account/profile/fixture cleanup. Native desktop builds and NSIS packaging remain required CI checks; no release is produced by this change.
