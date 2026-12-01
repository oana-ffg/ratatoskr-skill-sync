<script lang="ts">
  import { onMount, setContext, untrack } from "svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    api,
    title,
    basename,
    errorText,
    isSourceChangedError,
    relativeTime,
    reviewSummary,
    sourceEditNotice,
    type SourceEditOutcome,
    type Snapshot,
    type ContentStatus,
    type Skill,
  } from "./api";
  import { watchMutationProgress } from "./mutation-progress";
  import { watchWindow } from "./window-refresh";
  import { runStartupUpdate } from "./update-policy";
  import { listen } from "@tauri-apps/api/event";
  import Library from "./views/Library.svelte";
  import { lazy } from "./lazy";
  // Both editors load CodeMirror, which stays out of the startup bundle.
  import type SkillEditor from "./views/SkillEditor.svelte";
  import type Instructions from "./views/Instructions.svelte";
  const loadEditor = lazy(() => import("./views/SkillEditor.svelte"));
  const loadInstructions = lazy(() => import("./views/Instructions.svelte"));
  import Review from "./views/Review.svelte";
  import Projects from "./views/Projects.svelte";
  import Agents from "./views/Agents.svelte";
  import Activity from "./views/Activity.svelte";
  import Settings from "./views/Settings.svelte";
  import Dialog from "./components/Dialog.svelte";
  import ReportIssue from "./components/ReportIssue.svelte";
  type Screen =
    | "Skills"
    | "Global instructions"
    | "Needs attention"
    | "Projects"
    | "Agents & machines"
    | "Activity"
    | "Settings";
  let workspace = $state<Snapshot | null>(null);
  const contentNeedsAttention = $derived(
    !!workspace &&
      (workspace.plan.content_status.changed_files !== 0 ||
        workspace.plan.content_status.outgoing_commits !== 0 ||
        !!workspace.plan.content_status.error),
  );
  let ready = $state(false);
  let screen = $state<Screen>("Skills");
  let skill = $state<Skill | null>(null);
  let scope = $state("all");
  let dirty = $state(false);
  let unsaved = $state(false);
  let epoch = $state(0);
  let busy = $state(false);
  let updating = $state(false);
  let saving = $state(false);
  let progress = $state<{ text: string; started: number } | null>(null);
  let stageSeconds = $state(0);
  $effect(() => {
    const stage = progress;
    if (!stage) return;
    const timer = setInterval(() => {
      stageSeconds = Math.floor((Date.now() - stage.started) / 1000);
    }, 1000);
    return () => clearInterval(timer);
  });
  let error = $state("");
  let sourceEdit = $state<SourceEditOutcome | null>(null);
  const saveNotice = $derived(sourceEdit ? sourceEditNotice(sourceEdit) : null);
  const sourceConflict = $derived(
    !!error &&
      isSourceChangedError(error) &&
      (!!skill ||
        screen === "Global instructions" ||
        screen === "Agents & machines" ||
        screen === "Settings"),
  );
  setContext("ratatoskr-errors", { message: () => error });
  let pending = $state<(() => void) | null>(null);
  let closeAfterDiscard = $state(false);
  let reportOpen = $state(false);
  let reportBusy = $state(false);
  let editor = $state<SkillEditor>();
  let instructions = $state<Instructions>();
  let agents = $state<Agents>();
  let settings = $state<Settings>();
  let source = $state("");
  let machine = $state("");
  let create = $state(false);
  let remote = $state("");
  let cloneName = $state("");
  const items: { name: Screen; icon: string }[] = [
    { name: "Skills", icon: "◇" },
    { name: "Global instructions", icon: "¶" },
    { name: "Needs attention", icon: "⇄" },
    { name: "Projects", icon: "▱" },
    { name: "Agents & machines", icon: "◈" },
    { name: "Activity", icon: "↗" },
    { name: "Settings", icon: "⚙" },
  ];
  function fail(e: unknown) {
    error = errorText(e);
    // Failed commands can leave Git work behind. Refresh only Git status;
    // never discard a draft when the write itself failed.
    if (workspace) {
      const source = workspace.plan.source;
      void api
        .command<ContentStatus>("read_content_status")
        .then((status) => {
          if (status && workspace?.plan.source === source)
            workspace.plan.content_status = status;
        })
        .catch((statusError) => {
          error += `; Cannot refresh content Git status: ${errorText(statusError)}`;
        });
    }
  }
  async function pushContent() {
    busy = true;
    error = "";
    try {
      const next = await api.command<Snapshot>("push_content");
      if (sourceEdit?.publication.status === "not_published")
        sourceEdit = { ...sourceEdit, publication: { status: "published" } };
      if (dirty || unsaved) {
        if (workspace) workspace.plan.content_status = next.plan.content_status;
      } else update(next);
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
  let snapshotAt = $state<number | null>(null);
  let now = $state(Date.now());
  const FOCUS_REFRESH_MS = 15_000;
  let refreshError = $state("");
  let deferred = $state(false);
  let windowVisible = $state(false);
  let refreshing: Promise<void> | undefined;
  let revision = 0;
  let editorSync = $state(0);
  let dismissedUpdate = $state<string | null>(null);
  let disposed = false;
  const protectedState = () => dirty || unsaved || busy || !!pending;
  function update(w: Snapshot | null, asOf = Date.now(), reloadEditor = true) {
    revision++;
    if (w?.jobs.pending_desktop_update !== dismissedUpdate)
      dismissedUpdate = null;
    workspace = w;
    if (w?.source_edit) sourceEdit = w.source_edit;
    snapshotAt = asOf;
    refreshError = "";
    deferred = false;
    now = Date.now();
    if (reloadEditor) editorSync++;
  }
  function refresh(reloadEditor = true): Promise<void> {
    if (protectedState()) {
      deferred = true;
      return Promise.resolve();
    }
    if (refreshing) return refreshing;
    deferred = false;
    const current = revision;
    const currentEditorSync = editorSync;
    const started = Date.now();
    refreshing = (async () => {
      try {
        const w = await api.workspace();
        if (disposed || current !== revision) return;
        // An edit or mutation can begin while IPC is in flight.
        if (protectedState()) deferred = true;
        else
          update(w, started, reloadEditor && currentEditorSync === editorSync);
      } catch (e) {
        if (!disposed && current === revision) refreshError = errorText(e);
      } finally {
        refreshing = undefined;
      }
    })();
    return refreshing;
  }
  $effect(() => {
    if (ready && windowVisible && deferred && !protectedState())
      untrack(() => void refresh());
  });
  const snapshotAge = $derived(
    snapshotAt === null
      ? "No good snapshot yet"
      : `As of ${relativeTime(snapshotAt / 1000, now).toLowerCase()}`,
  );
  const finishedAt = $derived(workspace?.jobs.last_run?.finished_at);
  const syncAge = $derived(
    finishedAt ? `Synced ${relativeTime(finishedAt, now).toLowerCase()}` : null,
  );
  const pendingUpdate = $derived(
    isTauri() && workspace?.jobs.pending_desktop_update !== dismissedUpdate
      ? workspace?.jobs.pending_desktop_update
      : null,
  );
  const restartPending = $derived(
    isTauri() && workspace?.desktop_restart_pending,
  );
  async function installUpdate() {
    if (protectedState()) return;
    const version = pendingUpdate;
    updating = busy = true;
    error = "";
    let current = false;
    try {
      const result = await api.command<{
        available: boolean;
        installed: boolean;
      }>("update_desktop", { install: true });
      if (result.installed) await api.command("restart_desktop");
      else if (!result.available) {
        dismissedUpdate = version ?? null;
        current = true;
      }
    } catch (e) {
      fail(e);
    } finally {
      updating = busy = false;
    }
    if (current) await refresh();
  }
  function navigate(action: () => void) {
    const leave = () => {
      unsaved = false;
      action();
    };
    if (dirty) pending = leave;
    else leave();
  }
  function open(s: Skill) {
    navigate(() => {
      skill = s;
      screen = "Skills";
      dirty = false;
    });
  }
  async function discard() {
    busy = true;
    error = "";
    try {
      let ok = true;
      if (skill) ok = (await editor?.discard()) ?? true;
      else if (screen === "Global instructions")
        ok = (await instructions?.discard()) ?? true;
      else if (screen === "Agents & machines")
        ok = (await agents?.discard()) ?? true;
      else if (screen === "Settings") ok = (await settings?.discard()) ?? true;
      else epoch++;
      if (ok) dirty = false;
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
  async function reviewSourceConflict() {
    if (!unsaved) {
      await discard();
      return;
    }
    try {
      if (skill) await editor?.reviewConflict();
      else if (screen === "Global instructions")
        await instructions?.reviewConflict();
      else await discard();
    } catch (e) {
      fail(e);
    }
  }
  async function save() {
    busy = true;
    saving = true;
    error = "";
    try {
      if (skill) await editor?.save();
      else if (screen === "Global instructions") await instructions?.save();
      else if (screen === "Agents & machines") await agents?.save();
      else if (screen === "Settings") await settings?.save();
    } catch (e) {
      fail(e);
    } finally {
      saving = false;
      busy = false;
    }
  }
  $effect(() => {
    if (isTauri() && ready)
      void api
        .command("set_desktop_busy", { busy: protectedState() || reportBusy })
        .catch(fail);
  });
  onMount(() => {
    let cleanup: (() => void) | undefined;
    void runStartupUpdate(
      async () => {
        if (isTauri()) {
          await api.command("startup_update");
        }
      },
      async () => {
        try {
          await refresh();
        } finally {
          ready = true;
        }
      },
    ).catch(fail);
    const stopProgress = watchMutationProgress((text) => {
      progress = text === null ? null : { text, started: Date.now() };
      stageSeconds = 0;
    });
    let stopAppErrors: (() => void) | undefined;
    const ageTimer = setInterval(() => (now = Date.now()), 10_000);
    const stopRefresh = watchWindow(
      (reason) => {
        if (!ready) return;
        const reloadOnActivation = reason !== "poll" && !protectedState();
        if (reloadOnActivation) editorSync++;
        // Switching between apps must not rescan everything each time. The minute timer and
        // reviewed Apply cover staleness, and a failed refresh retries on the next focus.
        const recent =
          snapshotAt !== null && Date.now() - snapshotAt < FOCUS_REFRESH_MS;
        if (reason !== "focus" || !recent || refreshError)
          void refresh(!reloadOnActivation);
      },
      (e) => fail(`Automatic workspace refresh: ${errorText(e)}`),
      { onVisibility: (visible) => (windowVisible = visible) },
    );
    if (isTauri())
      void listen<string | null>("app-error", (event) => {
        if (event.payload) fail(event.payload);
      })
        .then((stop) => {
          if (disposed) stop();
          else {
            stopAppErrors = () => {
              void api
                .command("set_app_error_listener", { active: false })
                .catch(fail);
              stop();
            };
            void api
              .command("set_app_error_listener", { active: true })
              .catch(fail);
          }
        })
        .catch(fail);
    if (isTauri())
      void getCurrentWindow()
        .onCloseRequested((event) => {
          if (dirty) {
            event.preventDefault();
            closeAfterDiscard = true;
            pending = () => {
              void getCurrentWindow().destroy().catch(fail);
            };
          }
        })
        .then((stop) => {
          if (disposed) stop();
          else cleanup = stop;
        })
        .catch(fail);
    function beforeUnload(e: BeforeUnloadEvent) {
      if (dirty) {
        e.preventDefault();
        e.returnValue = "";
      }
    }
    window.addEventListener("beforeunload", beforeUnload);
    return () => {
      disposed = true;
      clearInterval(ageTimer);
      stopProgress();
      stopRefresh();
      stopAppErrors?.();
      cleanup?.();
      window.removeEventListener("beforeunload", beforeUnload);
    };
  });
  async function connect() {
    busy = true;
    try {
      update(
        await api.command<Snapshot>("connect_workspace", {
          source,
          machine,
          create,
          remote: remote || null,
          cloneName: !create && remote ? cloneName : null,
        }),
      );
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="app-shell">
  <aside class="sidebar">
    <div class="brand">
      <img src="/ratatoskr.png" alt="" />
      <div><strong>Ratatoskr</strong><span>SKILL SYNC</span></div>
    </div>
    <nav aria-label="Main navigation">
      {#each items as item}<button
          class:active={screen === item.name}
          aria-current={screen === item.name ? "page" : undefined}
          onclick={() =>
            navigate(() => {
              screen = item.name;
              skill = null;
              dirty = false;
            })}
          ><span class="nav-icon">{item.icon}</span
          >{item.name}{#if item.name === "Skills" && workspace && !workspace.skills_error}<span
              class="nav-count">{workspace.skills.length}</span
            >{:else if item.name === "Needs attention" && workspace && reviewSummary(workspace).total}<span
              class="nav-count review-count"
              >{reviewSummary(workspace).total}</span
            >{/if}</button
        >{/each}
    </nav>
    <footer class="sidebar-footer">
      <div class="machine-avatar">
        {workspace?.plan.machine[0]?.toUpperCase() ?? "R"}
      </div>
      <div>
        <strong
          >{workspace
            ? title(workspace.plan.machine)
            : "Local workspace"}</strong
        ><span>{workspace ? "This machine" : "Not connected"}</span>
      </div>
      <i class="live-dot"></i>
    </footer>
  </aside>
  <div class="workspace">
    <header class="topbar">
      <div class="sync-indicator">
        <span
          class="live-dot"
          class:failing={!!workspace?.jobs.current_error ||
            !!refreshError ||
            contentNeedsAttention}
        ></span><span
          >{refreshError
            ? "Status may be out of date"
            : !workspace
              ? "Status unavailable"
              : workspace.jobs.current_error || contentNeedsAttention
                ? "Sync needs attention"
                : (syncAge ?? "Ready to sync")}</span
        >{#if refreshError && syncAge}<small class="snapshot-age"
            >{syncAge}</small
          >{/if}<small
          class="snapshot-age"
          title={snapshotAt === null
            ? undefined
            : new Date(snapshotAt).toLocaleString()}>{snapshotAge}</small
        >
      </div>
      <span class="mode-badge"
        >{workspace?.plan.mode === "live" ? "Live" : "Staging"}</span
      >
      <div class="breadcrumb">
        <span
          >{skill
            ? skill.project
              ? basename(skill.project)
              : "Global"
            : screen}</span
        >{#if skill}<span>›</span><strong>{skill.name}</strong>{/if}
      </div>
      <button onclick={() => (reportOpen = true)}>Report Issue</button>
      <div class="top-actions">
        <div class="save-buttons">
          {#if restartPending || pendingUpdate}
            <button
              disabled={protectedState()}
              title={dirty || unsaved || pending
                ? "Save or discard changes before updating"
                : busy
                  ? "Another operation is in progress"
                  : undefined}
              onclick={installUpdate}
              >{updating
                ? "Updating…"
                : restartPending
                  ? "Restart to finish update"
                  : `Update ${pendingUpdate}`}</button
            >
          {/if}
          {#if (unsaved || saving) && (skill || screen === "Global instructions" || screen === "Agents & machines" || screen === "Settings")}
            <span class="unsaved-indicator">Unsaved changes</span>
            <button disabled={busy} onclick={discard}>Discard</button>
            <button class="primary" disabled={busy} onclick={save}
              >{saving ? "Saving…" : "Save"}</button
            >
          {/if}
        </div>
        <p
          class="save-progress"
          role="status"
          aria-label="Save progress"
          aria-live="polite"
          aria-atomic="true"
        >
          {progress
            ? `${progress.text}${stageSeconds >= 3 ? ` ${stageSeconds}s` : ""}`
            : ""}
        </p>
      </div>
    </header>
    {#if workspace && contentNeedsAttention}
      <div class="global-error" role="alert">
        <div>
          <strong>Content checkout needs attention</strong>
          <p>
            {workspace.plan.content_status.changed_files} uncommitted files ·
            {workspace.plan.content_status.outgoing_commits ?? "Unknown"} unpushed
            commits
          </p>
          {#if workspace.plan.content_status.error}<p>
              {workspace.plan.content_status.error}
            </p>{/if}
        </div>
        {#if (workspace.plan.content_status.outgoing_commits ?? 0) > 0}
          <button disabled={busy || !!pending} onclick={pushContent}
            >Push now</button
          >
        {/if}
      </div>
    {/if}
    {#if refreshError}<div class="global-error" role="alert">
        <div>
          <strong>Workspace refresh failed</strong>
          <p>
            {refreshError}
            {snapshotAge}.{#if snapshotAt !== null}{" "}Last good snapshot: {new Date(
                snapshotAt,
              ).toLocaleString()}.{/if}
          </p>
        </div>
        <button
          disabled={dirty || unsaved || busy || !!pending}
          onclick={() => void refresh()}>Retry refresh</button
        >
      </div>{/if}
    {#if saveNotice}<div class="global-error" role="alert">
        <p>{saveNotice}</p>
        <button
          aria-label="Dismiss save status"
          onclick={() => (sourceEdit = null)}>Dismiss</button
        >
      </div>{/if}
    {#if error}<div class="global-error" role="alert">
        <div>
          <strong>Something needs attention</strong>
          <p>{error}</p>
        </div>
        <div class="global-error-actions">
          {#if sourceConflict}<button
              disabled={busy}
              onclick={reviewSourceConflict}
              >{!unsaved
                ? "Reload latest"
                : skill || screen === "Global instructions"
                  ? "Review changes…"
                  : "Discard & reload"}</button
            >{/if}
          <button aria-label="Dismiss error" onclick={() => (error = "")}
            >×</button
          >
        </div>
      </div>{/if}
    <main class="main-content" aria-busy={!ready || busy} inert={busy}>
      {#key epoch}
        {#if !ready}<div class="empty-state">
            Opening workspace…
          </div>{:else if screen === "Settings"}<Settings
            bind:this={settings}
            onunsaved={(value) => (unsaved = value)}
            {workspace}
            syncToken={editorSync}
            onupdate={update}
            onerror={fail}
            ondirty={(v) => (dirty = v)}
          />{:else if !workspace}<section class="page onboarding">
            <h1>Connect a workspace</h1>
            <p class="muted">
              Connect a content repository or create one to start sharing
              skills.
            </p>
            <label
              >Content folder
              <div class="form-row">
                <input readonly value={source} /><button
                  onclick={async () => {
                    try {
                      source = (await api.folder()) ?? source;
                    } catch (e) {
                      fail(e);
                    }
                  }}>Choose folder…</button
                >
              </div></label
            ><label>Machine identifier<input bind:value={machine} /></label
            ><label class="checkbox-label"
              ><input type="checkbox" bind:checked={create} />Create a new
              content repository</label
            >{#if !create}<label
                >Git remote (optional)<input bind:value={remote} /></label
              >{#if remote}<label
                  >New checkout folder name<input
                    bind:value={cloneName}
                  /></label
                >
                <p class="muted small">
                  The chosen content folder is the parent for this new checkout.
                </p>{/if}{/if}<button
              class="primary"
              disabled={!source ||
                !machine ||
                busy ||
                (!create && !!remote && !cloneName)}
              onclick={connect}>Connect workspace</button
            >{#if error}<button
                onclick={() => {
                  void refresh();
                }}>Retry loading workspace</button
              >{/if}
          </section>{:else if screen === "Skills"}{#if skill}{#key `${skill.project}:${skill.name}`}{#await loadEditor()}
                <p class="empty-state">Opening editor…</p>
              {:then { default: SkillEditor }}<SkillEditor
                  bind:this={editor}
                  {skill}
                  {workspace}
                  syncToken={editorSync}
                  onupdate={update}
                  onerror={fail}
                  onclearerror={() => (error = "")}
                  ondirty={(v) => (dirty = v)}
                  onrenamed={(s) => (skill = s)}
                  onarchived={(w) => {
                    skill = null;
                    dirty = false;
                    unsaved = false;
                    update(w);
                  }}
                  onunsaved={(value) => (unsaved = value)}
                />{:catch e}<p role="alert" class="error-message">
                  Editor failed to load: {errorText(e)}
                </p>{/await}{/key}{:else}<Library
              {workspace}
              initialScope={scope}
              onopen={open}
              onupdate={update}
              onerror={fail}
              ondirty={(v) => (dirty = v)}
            />{/if}{:else if screen === "Global instructions"}{#await loadInstructions()}
            <p class="empty-state">Opening global instructions…</p>
          {:then { default: Instructions }}<Instructions
              bind:this={instructions}
              onunsaved={(value) => (unsaved = value)}
              {workspace}
              syncToken={editorSync}
              onupdate={update}
              onerror={fail}
              onclearerror={() => (error = "")}
              ondirty={(v) => (dirty = v)}
            />{:catch e}<p role="alert" class="error-message">
              Global instructions failed to load: {errorText(e)}
            </p>{/await}{:else if screen === "Needs attention"}<Review
            {workspace}
            onupdate={update}
            onerror={fail}
            ondirty={(v) => (dirty = v)}
          />{:else if screen === "Projects"}<Projects
            {workspace}
            onupdate={update}
            onerror={fail}
            ondirty={(v) => (dirty = v)}
            onbrowse={(root) => {
              scope = root;
              screen = "Skills";
            }}
          />{:else if screen === "Agents & machines"}<Agents
            bind:this={agents}
            onunsaved={(value) => (unsaved = value)}
            {workspace}
            syncToken={editorSync}
            onupdate={update}
            onerror={fail}
            ondirty={(v) => (dirty = v)}
          />{:else if screen === "Activity"}<Activity
            onrefresh={refresh}
            {workspace}
            onupdate={update}
            onerror={fail}
            ondirty={(v) => (dirty = v)}
          />{/if}
      {/key}
    </main>
  </div>
</div>
<ReportIssue
  bind:open={reportOpen}
  onbusychange={(busy) => (reportBusy = busy)}
/>
{#if pending}<Dialog
    title="You have unsaved changes"
    onclose={() => {
      pending = null;
      closeAfterDiscard = false;
    }}
    ><p>
      Save your work first, or discard your changes to {closeAfterDiscard
        ? "close this window"
        : "leave this screen"}.
    </p>
    <footer class="dialog-actions">
      <button
        class="primary"
        onclick={() => {
          const action = pending;
          pending = null;
          dirty = false;
          action?.();
        }}>Discard and continue</button
      ><button
        onclick={() => {
          pending = null;
          closeAfterDiscard = false;
        }}>Keep editing</button
      >
    </footer></Dialog
  >{/if}
