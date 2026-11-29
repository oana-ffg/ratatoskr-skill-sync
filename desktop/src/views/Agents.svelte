<script lang="ts">
  import { onMount, untrack } from "svelte";
  import {
    api,
    agentName,
    title,
    type Snapshot,
    type StructuredSource,
    type Table,
    type Preset,
    type AgentTarget,
  } from "../api";
  import FolderField from "../components/FolderField.svelte";
  import Capabilities from "../components/Capabilities.svelte";
  import Chips from "../components/Chips.svelte";
  import Dialog from "../components/Dialog.svelte";
  let {
    workspace,
    syncToken = 0,
    onupdate,
    onerror,
    ondirty,
    onunsaved,
  }: {
    workspace: Snapshot;
    syncToken?: number;
    onupdate: (w: Snapshot) => void;
    onerror: (e: unknown) => void;
    ondirty: (v: boolean) => void;
    onunsaved?: (v: boolean) => void;
  } = $props();
  let agents = $state<StructuredSource | null>(null);
  let profiles = $state<StructuredSource[]>([]);
  // What each file the form edits holds on disk, as serialized when last read.
  // A newly added machine profile has no entry until it is first written.
  let saved = $state.raw<Record<string, string> | null>(null);
  // Saves whose outcome is unknown, by file: the hash they replaced and the
  // values sent, serialized. Such a file may hold them on disk although its
  // baseline does not, so it stays unsaved until a save has reconciled it
  // and read the workspace, or a discard has read the workspace and files.
  let attempts = $state.raw<Record<string, { hash: string; values: string }>>(
    {},
  );
  let adding = $state<"agent" | "machine" | null>(null);
  let target = $state<AgentTarget>({
    tag: "",
    global_folder: "",
    project_folder: "",
    instructions_file: "",
    instructions_folder: null,
  });
  let agentPreview = $state<{ text: string; hash: string } | null>(null);
  let newMachine = $state("");
  let busy = $state(false);
  let valueNames = $state<Record<string, string>>({});
  let disposed = false;
  let loadRequest = 0;
  let lastSync: number | null = null;
  const unsaved = $derived.by(() => {
    const baseline = saved;
    if (!baseline) return [];
    return (agents ? [agents, ...profiles] : profiles).filter(
      (source) =>
        source.file in attempts ||
        JSON.stringify(source) !== baseline[source.file],
    );
  });
  const dirty = $derived(unsaved.length > 0);
  $effect(() => onunsaved?.(dirty));
  $effect(() => ondirty(dirty || adding !== null || busy));
  onMount(() => {
    void load();
    return () => {
      disposed = true;
    };
  });
  $effect(() => {
    const token = syncToken;
    if (lastSync === null) {
      lastSync = token;
      return;
    }
    if (token === lastSync) return;
    lastSync = token;
    if (
      !untrack(() => saved) ||
      untrack(() => dirty || busy || adding !== null)
    )
      return;
    untrack(() => void load(true));
  });
  async function load(background = false): Promise<boolean> {
    const request = ++loadRequest;
    try {
      const a = await api.source("harnesses.toml");
      const p = await Promise.all(
        workspace.source_files
          .filter((f) => f.startsWith("machines/"))
          .map(api.source),
      );
      if (disposed || request !== loadRequest) return false;
      if (background && (dirty || busy || adding !== null)) return false;
      const next = Object.fromEntries(
        [a, ...p].map((source) => [source.file, JSON.stringify(source)]),
      );
      if (background && sameFiles(next, saved)) return true;
      agents = a;
      profiles = p;
      saved = next;
      attempts = {};
      return true;
    } catch (e) {
      if (!disposed && request === loadRequest) onerror(e);
      return false;
    }
  }
  function sameFiles(
    next: Record<string, string>,
    current: Record<string, string> | null,
  ) {
    const files = Object.keys(next);
    return (
      !!current &&
      files.length === Object.keys(current).length &&
      files.every((file) => next[file] === current[file])
    );
  }
  export async function discard(): Promise<boolean> {
    adding = null;
    await refreshUnconfirmed();
    return load();
  }
  export async function save() {
    busy = true;
    try {
      // Settle every unconfirmed save before writing anything, so a conflict
      // is reported while no other file has been written. The saves stay
      // unconfirmed until the workspace is read too, so a failed read leaves
      // them to the next retry.
      const pending: StructuredSource[] = [];
      for (const source of unsaved) pending.push(await reconcile(source));
      await refreshUnconfirmed();
      attempts = {};
      for (const source of pending)
        if (JSON.stringify(source) !== saved?.[source.file])
          await write(source);
      await load();
    } finally {
      busy = false;
    }
  }
  // Every file is its own backend write, so a later file can still fail after
  // this one is on disk. Re-read it straight away: the retry then sends only
  // the files that were not written, each against its current hash. Until
  // that read succeeds, the save is an attempt whose outcome is unknown.
  async function write(source: StructuredSource) {
    attempts = {
      ...attempts,
      [source.file]: {
        hash: source.hash,
        values: JSON.stringify(source.values),
      },
    };
    onupdate(await api.saveSource(source));
    adopt(await api.source(source.file));
    settle(source.file);
  }
  // An unconfirmed save may have created a file the workspace does not list
  // yet, and load() reads the profiles the workspace lists. Reads the
  // workspace only while such a save is unconfirmed.
  async function refreshUnconfirmed() {
    if (Object.keys(attempts).length === 0) return;
    const w = await api.workspace();
    if (w) onupdate(w);
  }
  // The backend compares an unknown save with the file: it returns the file
  // if the save landed or nothing did, which becomes the baseline that
  // further edits are based on, and reports a conflict if anyone else changed
  // it since. Returns the source to save from here.
  async function reconcile(source: StructuredSource) {
    const attempt = attempts[source.file];
    if (!attempt) return source;
    const fresh = await api.reconcileSource(
      source.file,
      attempt.hash,
      JSON.parse(attempt.values),
    );
    // It landed and the form still holds what it sent: nothing is left to do.
    if (
      fresh.hash !== attempt.hash &&
      JSON.stringify(source.values) === attempt.values
    )
      return adopt(fresh);
    saved = { ...saved, [fresh.file]: JSON.stringify(fresh) };
    source.hash = fresh.hash;
    return source;
  }
  // Shows `fresh` as read from disk and takes it as its file's baseline.
  function adopt(fresh: StructuredSource) {
    if (fresh.file === agents?.file) agents = fresh;
    else profiles = profiles.map((p) => (p.file === fresh.file ? fresh : p));
    saved = { ...saved, [fresh.file]: JSON.stringify(fresh) };
    return fresh;
  }
  function settle(file: string) {
    attempts = Object.fromEntries(
      Object.entries(attempts).filter(([pending]) => pending !== file),
    );
  }
  function preset(p: Preset) {
    target = structuredClone(p.target);
    agentPreview = null;
  }
  async function previewAgent() {
    try {
      agentPreview = await api.command("preview_agent", { target });
    } catch (e) {
      onerror(e);
    }
  }
  async function addAgent() {
    if (!agentPreview) return;
    try {
      onupdate(
        await api.command<Snapshot>("add_agent_target", {
          target,
          expectedHash: agentPreview.hash,
        }),
      );
      adding = null;
      await load();
    } catch (e) {
      onerror(e);
    }
  }
  async function addMachine() {
    try {
      const file = `machines/${newMachine}.toml`;
      const source = await api.source(file);
      // The workspace may not list a profile yet that is already on disk.
      if (
        profiles.some((p) => p.file === file) ||
        Object.keys(source.values).length > 0
      )
        throw new Error(`A profile named ${newMachine} already exists`);
      source.values = {
        os: "macos",
        mode: "staging",
        harnesses: [Object.keys(agents?.values ?? {})[0]],
        capabilities: [],
        paths: {},
      };
      profiles = [...profiles, source];
      adding = null;
    } catch (e) {
      onerror(e);
    }
  }
  function machineName(profile: StructuredSource) {
    return profile.file.slice(9, -5);
  }
  function array(profile: StructuredSource, key: string) {
    return (profile.values[key] ?? []) as string[];
  }
  function paths(profile: StructuredSource) {
    if (!profile.values.paths) profile.values.paths = {};
    return profile.values.paths as Table;
  }
  function definition(tag: string) {
    return agents!.values[tag] as Table;
  }
</script>

<section class="page">
  <div class="page-heading">
    <div>
      <h1>Agents & machines</h1>
    </div>
  </div>
  <div class="section-heading">
    <h2>Agents</h2>
    <button
      disabled={dirty}
      onclick={() => {
        adding = "agent";
        agentPreview = null;
      }}>＋ Add agent</button
    >
  </div>
  <div class="agent-grid">
    {#if agents}{#each Object.keys(agents.values) as tag}<article
          class="panel agent-card"
        >
          <div class="section-heading">
            <h2><span class="agent-mark {tag}">◆</span> {agentName(tag)}</h2>
            <span class="status-pill">{tag}</span>
          </div>
          <p class="muted">
            Enabled on {profiles.filter((p) =>
              array(p, "harnesses").includes(tag),
            ).length}
            {profiles.filter((p) => array(p, "harnesses").includes(tag))
              .length === 1
              ? "machine"
              : "machines"}
          </p>
          <details>
            <summary>Agent folders & instructions</summary><label
              >Skills folder<input
                value={definition(tag).skills_dir as string}
                oninput={(e) =>
                  (definition(tag).skills_dir = e.currentTarget.value)}
              /></label
            ><label
              >Project folder<input
                value={definition(tag).project_root as string}
                oninput={(e) =>
                  (definition(tag).project_root = e.currentTarget.value)}
              /></label
            ><label
              >Instructions filename<input
                value={definition(tag).global_file as string}
                oninput={(e) =>
                  (definition(tag).global_file = e.currentTarget.value)}
              /></label
            >{#if definition(tag).global_root !== undefined}<label
                >Global instructions folder<input
                  value={definition(tag).global_root as string}
                  oninput={(e) =>
                    (definition(tag).global_root = e.currentTarget.value)}
                /></label
              >{/if}{#each Object.keys((definition(tag).roots ?? {}) as Table) as os}<label
                >{title(os)} global folder<input
                  value={(definition(tag).roots as Table)[os] as string}
                  oninput={(e) =>
                    ((definition(tag).roots as Table)[os] =
                      e.currentTarget.value)}
                /></label
              >{/each}
          </details>
        </article>{/each}{/if}
  </div>
  <div class="section-heading machine-heading">
    <h2>Machine profiles</h2>
    <button
      disabled={dirty}
      onclick={() => {
        adding = "machine";
        newMachine = "";
      }}>＋ Add machine</button
    >
  </div>
  {#each profiles as profile}<article class="panel machine-card">
      <div class="section-heading">
        <h2>
          <span class="machine-symbol">▣</span>
          {title(machineName(profile))}
        </h2>
        <span
          class="status-pill {profile.values.mode === 'live' ? 'warning' : ''}"
          >{profile.values.mode === "live" ? "Live" : "Staging"}{machineName(
            profile,
          ) === workspace.plan.machine
            ? " · This machine"
            : ""}</span
        >
      </div>
      <div class="form-row">
        <label
          >System<select bind:value={profile.values.os}
            ><option value="macos">macOS</option><option value="windows"
              >Windows</option
            ><option value="linux">Linux</option></select
          ></label
        ><label
          >Install mode<select bind:value={profile.values.mode}
            ><option value="staging">Staging</option><option value="live"
              >Live</option
            ></select
          ></label
        ><FolderField
          label="Home"
          value={(profile.values.home ?? "") as string}
          onchange={(value) => (profile.values.home = value)}
          {onerror}
        />
      </div>
      <Chips
        label="Agents"
        options={Object.keys(agents?.values ?? {})}
        selected={array(profile, "harnesses")}
        dimension="agent"
        onchange={(values) => {
          profile.values.harnesses = values;
          if (Object.hasOwn(profile.values, "project_harnesses")) {
            profile.values.project_harnesses = array(
              profile,
              "project_harnesses",
            ).filter((tag) => values.includes(tag));
          }
        }}
      />
      <label class="checkbox-label">
        <input
          type="checkbox"
          checked={!Object.hasOwn(profile.values, "project_harnesses")}
          onchange={(event) => {
            if (event.currentTarget.checked)
              delete profile.values.project_harnesses;
            else
              profile.values.project_harnesses = [
                ...array(profile, "harnesses"),
              ];
          }}
        />
        Use all enabled agents for project skills
      </label>
      {#if Object.hasOwn(profile.values, "project_harnesses")}
        <Chips
          label="Project agents"
          options={array(profile, "harnesses")}
          selected={array(profile, "project_harnesses")}
          dimension="agent"
          onchange={(values) => (profile.values.project_harnesses = values)}
        />
      {/if}
      <Capabilities
        selected={array(profile, "capabilities")}
        onchange={(values) => (profile.values.capabilities = values)}
      />
      <div class="section-heading">
        <h3>
          Values <span class="muted small">Named paths for this machine</span>
        </h3>
      </div>
      {#each Object.keys((profile.values.paths ?? {}) as Table) as key}<div
          class="key-value-row"
        >
          <FolderField
            label={title(key)}
            value={paths(profile)[key] as string}
            onchange={(value) => (paths(profile)[key] = value)}
            {onerror}
          /><button
            class="subtle"
            aria-label={`Remove ${title(key)} value from ${title(machineName(profile))}`}
            onclick={() => {
              delete paths(profile)[key];
            }}>Remove</button
          >
        </div>{/each}
      <div class="form-row">
        <label
          >New value name<input bind:value={valueNames[profile.file]} /></label
        ><button
          disabled={!valueNames[profile.file]}
          onclick={() => {
            const key = valueNames[profile.file];
            if (Object.hasOwn(paths(profile), key)) {
              onerror("That value already exists.");
              return;
            }
            paths(profile)[key] = "";
            valueNames[profile.file] = "";
          }}>Add value</button
        >
      </div>
    </article>{/each}
</section>
{#if adding === "agent"}<Dialog
    title="Add an agent"
    onclose={() => (adding = null)}
    ><label
      >Start with a preset<select
        onchange={(e) => {
          const p = workspace.presets.find(
            (p) => p.target.tag === e.currentTarget.value,
          );
          if (p) preset(p);
        }}
        ><option value="">Custom agent</option
        >{#each workspace.presets as p}<option value={p.target.tag}
            >{p.title}</option
          >{/each}</select
      ></label
    >
    <div oninput={() => (agentPreview = null)}>
      <label>Agent tag<input bind:value={target.tag} /></label><label
        >Global folder<input bind:value={target.global_folder} /></label
      ><label>Project folder<input bind:value={target.project_folder} /></label
      ><label
        >Instructions filename<input
          bind:value={target.instructions_file}
        /></label
      ><label
        >Separate instructions folder<input
          value={target.instructions_folder ?? ""}
          oninput={(e) =>
            (target.instructions_folder = e.currentTarget.value || null)}
        /></label
      >
    </div>
    {#if agentPreview}<p class="success-message">
        Definition validated. Enable this agent in the intended machine profiles
        after adding it.
      </p>
      <details>
        <summary>Source preview</summary>
        <pre>{agentPreview.text}</pre>
      </details>{/if}
    <footer class="dialog-actions">
      {#if agentPreview}<button class="primary" onclick={addAgent}
          >Add agent</button
        >{:else}<button class="primary" onclick={previewAgent}
          >Review agent</button
        >{/if}<button onclick={() => (adding = null)}>Cancel</button>
    </footer></Dialog
  >{/if}
{#if adding === "machine"}<Dialog
    title="Add a machine profile"
    onclose={() => (adding = null)}
    ><label>Machine identifier<input bind:value={newMachine} /></label>
    <p class="muted">
      The profile starts in staging. Fill in its system, agents and values, then
      save.
    </p>
    <footer class="dialog-actions">
      <button
        class="primary"
        disabled={!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(newMachine)}
        onclick={addMachine}>Create profile</button
      ><button onclick={() => (adding = null)}>Cancel</button>
    </footer></Dialog
  >{/if}
