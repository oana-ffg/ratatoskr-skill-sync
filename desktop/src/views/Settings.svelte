<script lang="ts">
  import BackgroundSync from "../components/BackgroundSync.svelte";
  import { onMount, untrack } from "svelte";
  import {
    api,
    type Snapshot,
    type LocalSettings,
    type SecretReference,
  } from "../api";
  let {
    workspace,
    syncToken = 0,
    onupdate,
    onerror,
    ondirty,
    onunsaved,
  }: {
    workspace: Snapshot | null;
    syncToken?: number;
    onupdate: (w: Snapshot) => void;
    onerror: (e: unknown) => void;
    ondirty: (v: boolean) => void;
    onunsaved?: (v: boolean) => void;
  } = $props();
  let runtimeOS = $state("");
  let trayMode = $state(false);
  let updates = $state<Snapshot["updates"] | null>(null);
  type LocalConfig = { settings: LocalSettings; hash: string };
  let settings = $state<LocalSettings | null>(null);
  // The local configuration and the login item are separate writes, so each
  // keeps its own saved baseline.
  let savedConfig = $state("");
  let configHash = $state("");
  // A configuration save whose outcome is unknown: the hash it replaced, the
  // candidate sent and the form it was sent from, serialized. The file may
  // hold it although the baseline does not, so the form stays unsaved until
  // the next save reconciles it.
  let attempt = $state.raw<{
    hash: string;
    candidate: string;
    form: string;
  } | null>(null);
  let login = $state(false);
  let savedLogin = $state(false);
  let message = $state("");
  let updateAvailable = $state(false);
  let updateInstalled = $state(false);
  let busy = $state(false);
  let alertKind = $state("none");
  let defaultSecret = $state<SecretReference>({
    kind: "environment",
    variable: "",
  });
  let token = $state<SecretReference>({ kind: "environment", variable: "" });
  let user = $state<SecretReference>({ kind: "environment", variable: "" });
  let topic = $state("");
  let authenticated = $state(false);
  import SecretField from "../components/SecretField.svelte";
  function changeDelivery() {
    token = { ...defaultSecret };
    user = { ...defaultSecret };
    topic = "";
    authenticated = false;
  }
  let command = $state<string[]>([]);
  let profileHash = "";
  let disposed = false;
  let loadRequest = 0;
  let lastSync: number | null = null;
  const config = $derived(
    JSON.stringify({
      settings,
      alertKind,
      token,
      user,
      topic,
      authenticated,
      command,
    }),
  );
  const dirty = $derived(
    !!savedConfig &&
      (attempt !== null || config !== savedConfig || login !== savedLogin),
  );
  $effect(() => onunsaved?.(dirty));
  $effect(() => ondirty(dirty || busy));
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
    if (!untrack(() => workspace) || untrack(() => dirty || busy)) return;
    untrack(() => void load(true));
  });
  async function load(background = false): Promise<boolean> {
    const request = ++loadRequest;
    try {
      const nextOS = await api.command<string>("runtime_platform");
      const nextUpdates = await api.command<Snapshot["updates"]>(
        "read_update_settings",
      );
      if (disposed || request !== loadRequest) return false;
      if (!workspace) {
        if (!background) {
          runtimeOS = nextOS;
          updates = nextUpdates;
        }
        return true;
      }
      const [candidate, enabled, profile] = await Promise.all([
        readConfig(),
        nextOS === "macos"
          ? Promise.resolve(false)
          : api.command<boolean>("login_enabled"),
        api.source(`machines/${workspace.plan.machine}.toml`),
      ]);
      if (disposed || request !== loadRequest) return false;
      if (background && (dirty || busy)) return false;
      if (
        background &&
        settings &&
        candidate.hash === configHash &&
        profile.hash === profileHash &&
        enabled === savedLogin &&
        nextOS === runtimeOS &&
        JSON.stringify(nextUpdates) === JSON.stringify(updates)
      )
        return true;
      runtimeOS = nextOS;
      updates = nextUpdates;
      profileHash = profile.hash;
      login = enabled;
      savedLogin = login;
      defaultSecret = (
        profile.values.capabilities as string[] | undefined
      )?.includes("gopass")
        ? { kind: "gopass", entry: "" }
        : profile.values.os === "macos"
          ? { kind: "keychain", service: "", account: "" }
          : profile.values.os === "windows"
            ? { kind: "windows-credential", target: "" }
            : { kind: "environment", variable: "" };
      applyConfig(candidate);
      return true;
    } catch (e) {
      if (!disposed && request === loadRequest) onerror(e);
      return false;
    }
  }
  // The form fields that edit `settings`, in the order `config` serializes.
  function formOf(settings: LocalSettings) {
    const alert = settings.alert;
    return {
      settings,
      alertKind:
        alert?.kind ?? (settings.alert_command.length ? "custom" : "none"),
      token:
        alert && alert.kind !== "system" && alert.token
          ? alert.token
          : { ...defaultSecret },
      user: alert?.kind === "pushover" ? alert.user : { ...defaultSecret },
      topic: alert?.kind === "ntfy" ? alert.url : "",
      authenticated: alert?.kind === "ntfy" && !!alert.token,
      command: [...settings.alert_command],
    };
  }
  function applyConfig(candidate: LocalConfig) {
    const form = formOf(candidate.settings);
    ({ settings, alertKind, token, user, topic, authenticated, command } =
      form);
    configHash = candidate.hash;
    savedConfig = JSON.stringify(form);
    attempt = null;
  }
  // The backend compares an unknown save with the file: it returns the file
  // if the save landed or nothing did, which becomes the baseline that
  // further edits are based on, and reports a conflict if anyone else changed
  // it since.
  async function reconcile() {
    if (!attempt) return;
    const fresh = await api.command<LocalConfig>("reconcile_local_settings", {
      candidate: JSON.parse(attempt.candidate),
      expectedHash: attempt.hash,
    });
    // It landed and the form still holds what it sent: nothing is left to do.
    if (fresh.hash !== attempt.hash && config === attempt.form)
      return applyConfig(fresh);
    configHash = fresh.hash;
    savedConfig = JSON.stringify(formOf(fresh.settings));
    attempt = null;
  }
  function readConfig() {
    return api.command<LocalConfig>("read_local_settings");
  }
  export async function discard(): Promise<boolean> {
    return load();
  }
  export async function save() {
    if (!settings) return;
    busy = true;
    try {
      await reconcile();
      if (config !== savedConfig) {
        const alert: LocalSettings["alert"] =
          alertKind === "pushover"
            ? { kind: "pushover", token, user }
            : alertKind === "ntfy"
              ? {
                  kind: "ntfy",
                  url: topic,
                  ...(authenticated ? { token } : {}),
                }
              : alertKind === "system"
                ? { kind: "system" }
                : null;
        // Built apart from the form, which keeps its fields as edited.
        const candidate = $state.snapshot({
          ...settings,
          alert,
          alert_command: alertKind === "custom" ? command : [],
        });
        attempt = {
          hash: configHash,
          candidate: JSON.stringify(candidate),
          form: config,
        };
        onupdate(
          await api.command<Snapshot>("save_local_settings", {
            candidate,
            expectedHash: configHash,
          }),
        );
        // The login item can still fail after this. Take the written
        // configuration as the baseline, so editing it again before the
        // retry uses its new hash. Until this read succeeds, the save is an
        // attempt whose outcome is unknown.
        applyConfig(await readConfig());
      }
      if (runtimeOS !== "macos" && login !== savedLogin) {
        login = await api.command<boolean>("set_login_enabled", {
          enabled: login,
        });
        savedLogin = login;
      }
      await load();
    } finally {
      busy = false;
    }
  }
  async function update(install: boolean) {
    if (dirty) {
      onerror("Save or discard your changes before updating.");
      return;
    }
    busy = true;
    try {
      const result = await api.command<{
        message: string;
        available: boolean;
        installed: boolean;
      }>("update_desktop", { install });
      message = result.message;
      updateAvailable = result.available;
      updateInstalled ||= result.installed;
    } catch (e) {
      onerror(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="page settings-page">
  <div class="page-heading">
    <div>
      <h1>Settings</h1>
    </div>
  </div>
  {#if updates}<article class="panel">
      <div class="section-heading">
        <h2>Updates</h2>
        <span
          class="status-pill {updates.override_active ? 'warning' : 'success'}"
          >{updates.override_active
            ? "Custom override active"
            : "Official signed updates"}</span
        >
      </div>
      <p class="muted">
        Signed desktop and helper releases from the configured update source.
      </p>
      {#if settings}<label class="checkbox-label"
          ><input
            type="checkbox"
            bind:checked={settings.updates.automatic}
          />Check for updates automatically</label
        ><label class="time-field"
          >Nightly time <small>Local time on this machine</small><input
            type="time"
            bind:value={settings.updates.time}
          /></label
        >
        {#if runtimeOS === "macos"}<label class="checkbox-label"
            ><input
              type="checkbox"
              disabled={!settings.updates.automatic}
              bind:checked={settings.updates.restart_open_app}
            /><span
              >Restart to update when Ratatoskr isn’t in focus <small
                >The window reopens in the background. When off, updates wait
                until you close it.</small
              ></span
            ></label
          >{/if}
      {:else}<p class="muted">
          Automatic updates are {updates.automatic ? "on" : "off"}. Nightly
          time: {updates.time} local time. Connect a workspace to customize the schedule.
        </p>{/if}
      {#if runtimeOS === "macos" && (settings?.updates.automatic ?? updates.automatic) && !workspace?.schedule_installed}
        <p class="warning-message" role="status">
          Automatic updates need Background sync enabled. Check for updates and
          Install signed update in Settings still work manually.
        </p>
      {/if}
      <details>
        <summary>Update source</summary>
        <p class="path">{updates.endpoint}</p>
      </details>
      <div class="form-row">
        <button disabled={busy || dirty} onclick={() => update(false)}
          >Check for updates</button
        >{#if updateAvailable && !updateInstalled}<button
            disabled={busy || dirty}
            onclick={() => update(true)}>Install signed update</button
          >{/if}{#if updateInstalled}<button
            disabled={busy || dirty}
            onclick={() => api.command("restart_desktop").catch(onerror)}
            >Restart app</button
          >{/if}
      </div>
      {#if message}<p role="status" class="success-message">{message}</p>{/if}
    </article>{/if}
  {#if settings}<BackgroundSync
      {onerror}
      onstatus={(status) => {
        trayMode = status !== null;
        if (status && !dirty) {
          login = status.login_enabled;
          savedLogin = login;
        }
      }}
    />
    {#if runtimeOS !== "macos"}
      <article class="panel">
        <div class="section-heading">
          <div>
            <h2>Startup</h2>
          </div>
        </div>
        <label class="checkbox-label"
          ><input type="checkbox" bind:checked={login} />Open Ratatoskr at login</label
        >
      </article>
    {/if}
    <article class="panel">
      <h2>{trayMode ? "Additional alerts" : "Alerts"}</h2>
      <p class="muted">
        {trayMode
          ? "Tray notifications report errors and recovery. Remote and custom alerts are optional."
          : "Get a message when background work fails or recovers."}
      </p>
      <label
        >Delivery<select bind:value={alertKind} onchange={changeDelivery}
          ><option value="none"
            >{trayMode ? "No additional alerts" : "No notifications"}</option
          ><option value="system">System notification</option><option
            value="pushover">Pushover</option
          ><option value="ntfy">ntfy</option><option value="custom"
            >Custom command</option
          ></select
        ></label
      >
      {#if alertKind === "pushover"}
        <SecretField
          label="Application token"
          value={token}
          onchange={(value) => (token = value)}
        />
        <SecretField
          label="User key"
          value={user}
          onchange={(value) => (user = value)}
        />
      {:else if alertKind === "ntfy"}
        <p class="muted">
          ntfy sends push notifications to a topic URL you subscribe to in the
          ntfy app.
        </p>
        <label>Topic URL<input type="url" bind:value={topic} /></label>
        <label class="checkbox-label"
          ><input type="checkbox" bind:checked={authenticated} />Topic requires
          a bearer token</label
        >
        {#if authenticated}<SecretField
            label="Bearer token"
            value={token}
            onchange={(value) => (token = value)}
          />{/if}
      {:else if alertKind === "custom"}<label
          >Executable<input
            value={command[0] ?? ""}
            oninput={(e) =>
              (command = [e.currentTarget.value, ...command.slice(1)])}
          /></label
        >{#each command.slice(1) as arg, i}<div class="key-value-row">
            <label
              >Argument {i + 1}<input
                value={arg}
                oninput={(e) => (command[i + 1] = e.currentTarget.value)}
              /></label
            ><button
              onclick={() =>
                (command = command.filter((_, index) => index !== i + 1))}
              >Remove</button
            >
          </div>{/each}<button onclick={() => (command = [...command, ""])}
          >Add argument</button
        >
        <p class="muted small">
          The alert message is appended as the last argument. No shell is used.
        </p>{/if}
      {#if alertKind === "pushover" || alertKind === "ntfy"}<p
          class="muted small"
        >
          Only secret references are saved. Ratatoskr reads credentials from the
          selected store each time it sends an alert. Resolution failures appear
          in Activity.
        </p>{/if}
    </article>{/if}
</section>
