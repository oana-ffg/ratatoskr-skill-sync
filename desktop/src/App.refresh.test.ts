import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { flushSync } from "svelte";
import { test, expect, vi, beforeEach, afterEach, type Mock } from "vitest";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { fixture, fixtureIPC, oracle } from "../tests/fixture";
import App from "./App.svelte";
import { emit } from "@tauri-apps/api/event";
import type {
  Snapshot,
  ApplyReply,
  SourceDocument,
  StructuredSource,
  Table,
} from "./api";
const native = vi.hoisted(() => ({
  close: new Set<(event: { preventDefault: () => void }) => void>(),
  visible: true,
  minimized: false,
  focus: new Set<(event: { payload: boolean }) => void>(),
  resize: new Set<() => void>(),
  shown: new Set<() => void>(),
  destroy: vi.fn(async () => {}),
  stopFocus: vi.fn(),
  stopResize: vi.fn(),
  stopShown: vi.fn(),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    destroy: native.destroy,
    isVisible: async () => native.visible,
    isMinimized: async () => native.minimized,
    onFocusChanged: async (callback: (event: { payload: boolean }) => void) => {
      native.focus.add(callback);
      return () => {
        native.focus.delete(callback);
        native.stopFocus();
      };
    },
    onResized: async (callback: () => void) => {
      native.resize.add(callback);
      return () => {
        native.resize.delete(callback);
        native.stopResize();
      };
    },
    listen: async (_event: string, callback: () => void) => {
      native.shown.add(callback);
      return () => {
        native.shown.delete(callback);
        native.stopShown();
      };
    },
    onCloseRequested: async (
      callback: (event: { preventDefault: () => void }) => void,
    ) => {
      native.close.add(callback);
      return () => native.close.delete(callback);
    },
  }),
}));
let reads: Mock<() => Snapshot | Promise<Snapshot>>;
let current: Snapshot;
let applyReply: ApplyReply | undefined;
beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  clearMocks();
  vi.stubGlobal("isTauri", true);
  native.close.clear();
  native.destroy.mockClear();
  native.visible = true;
  native.minimized = false;
  native.focus.clear();
  native.resize.clear();
  native.shown.clear();
  native.stopFocus.mockClear();
  native.stopResize.mockClear();
  native.stopShown.mockClear();
  applyReply = undefined;
  current = structuredClone(fixture.workspace);
  reads = vi.fn<() => Snapshot | Promise<Snapshot>>(() => current);
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "apply_workspace" && applyReply) return applyReply;
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  vi.setSystemTime(new Date("2026-10-20T12:00:00Z"));
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
async function start() {
  const view = render(App);
  await screen.findByRole("heading", { name: /Skills/ });
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(1));
  return view;
}
async function focus() {
  native.focus.forEach((callback) => callback({ payload: true }));
  await Promise.resolve();
  await Promise.resolve();
  flushSync();
}
test("native focus and explicit tray show refresh header, review and counts without navigating", async () => {
  await start();
  await fireEvent.click(
    screen.getByRole("button", { name: /Needs attention/ }),
  );
  current = {
    ...current,
    plan: {
      ...current.plan,
      mode: "live",
      changes: [],
      conflicts: [],
      conflict_details: [],
    },
    legacy: [],
  };
  // Switching back right away reuses the snapshot, which is still fresh.
  await focus();
  expect(reads).toHaveBeenCalledTimes(1);
  vi.setSystemTime(Date.now() + 20_000);
  await focus();
  expect(await screen.findByText("Live")).toBeVisible();
  expect(
    screen.getByRole("heading", { name: /^Needs attention/ }),
  ).toBeVisible();
  expect(
    screen.queryByRole("region", { name: "Older Codex copies" }),
  ).toBeNull();
  native.visible = false;
  native.resize.forEach((callback) => callback());
  await Promise.resolve();
  await Promise.resolve();
  native.visible = true;
  native.shown.forEach((callback) => callback());
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(3));
});
test("polls every minute only while natively visible, including minimized and blurred windows", async () => {
  const view = await start();
  await vi.advanceTimersByTimeAsync(30_000);
  native.resize.forEach((callback) => callback());
  await vi.advanceTimersByTimeAsync(30_000);
  expect(reads).toHaveBeenCalledTimes(2);
  native.focus.forEach((callback) => callback({ payload: false }));
  await vi.advanceTimersByTimeAsync(60_000);
  expect(reads).toHaveBeenCalledTimes(3);
  native.visible = false;
  native.resize.forEach((callback) => callback());
  await Promise.resolve();
  await Promise.resolve();
  await vi.advanceTimersByTimeAsync(180_000);
  expect(reads).toHaveBeenCalledTimes(3);
  native.visible = true;
  native.shown.forEach((callback) => callback());
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(4));
  native.minimized = true;
  native.resize.forEach((callback) => callback());
  await vi.advanceTimersByTimeAsync(180_000);
  expect(reads).toHaveBeenCalledTimes(4);
  native.minimized = false;
  native.resize.forEach((callback) => callback());
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(5));
  view.unmount();
  await vi.advanceTimersByTimeAsync(120_000);
  expect(reads).toHaveBeenCalledTimes(5);
  expect(native.stopFocus).toHaveBeenCalledOnce();
  expect(native.stopResize).toHaveBeenCalledOnce();
  expect(native.stopShown).toHaveBeenCalledOnce();
});
test.each(["Settings", "Agents & machines", "Skill editor"])(
  "preserves %s edits quietly and catches up after discard",
  async (editor) => {
    await start();
    let input: HTMLElement;
    if (editor === "Skill editor") {
      await fireEvent.click(
        screen.getByRole("button", { name: /recordings.*Enabled/ }),
      );
      input = await screen.findByLabelText("Description");
      await fireEvent.input(input, {
        target: { value: "My unsaved description" },
      });
    } else if (editor === "Settings") {
      await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
      input = await screen.findByLabelText("Open Ratatoskr at login");
      await fireEvent.click(input);
    } else {
      await fireEvent.click(
        screen.getByRole("button", { name: /Agents & machines/ }),
      );
      input = (await screen.findAllByRole("textbox", { name: "Home" }))[0];
      await fireEvent.input(input, { target: { value: "/my/unsaved/home" } });
    }
    await screen.findByRole("button", { name: "Save" });
    await focus();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(reads).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Refresh paused while editing")).toBeNull();
    expect(screen.queryByText("Status may be out of date")).toBeNull();
    if (editor === "Settings") expect(input).toBeChecked();
    else
      expect(input).toHaveValue(
        editor === "Skill editor"
          ? "My unsaved description"
          : "/my/unsaved/home",
      );
    expect(screen.getByRole("button", { name: "Save" })).toBeVisible();
    await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(reads).toHaveBeenCalledTimes(2));
    expect(screen.queryByText("Refresh paused while editing")).toBeNull();
  },
);
test("as-of ages during a visible refresh failure, retains last good time and recovers", async () => {
  current.jobs.last_run!.finished_at = Date.now() / 1000;
  await start();
  expect(screen.getByText("As of just now")).toBeVisible();
  expect(screen.getByText("Synced just now")).toBeVisible();
  reads.mockRejectedValue(new Error("Cannot read sync history"));
  await vi.advanceTimersByTimeAsync(120_000);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Workspace refresh failed");
  expect(alert).toHaveTextContent("Cannot read sync history");
  expect(alert).toHaveTextContent("As of 2 min ago");
  expect(alert).toHaveTextContent("Last good snapshot:");
  expect(screen.getByText("Status may be out of date")).toBeVisible();
  expect(screen.getByText("Synced 2 min ago")).toBeVisible();
  reads.mockImplementation(() => current);
  await fireEvent.click(screen.getByRole("button", { name: "Retry refresh" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByText("As of just now")).toBeVisible();
});

test("both relative clocks tick while a dirty draft defers workspace refresh", async () => {
  current.jobs.last_run!.finished_at = Date.now() / 1000 - 120;
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  await fireEvent.click(
    await screen.findByLabelText("Open Ratatoskr at login"),
  );
  expect(screen.getByText("Synced 2 min ago")).toBeVisible();
  expect(screen.getByText("As of just now")).toBeVisible();
  await vi.advanceTimersByTimeAsync(120_000);
  expect(reads).toHaveBeenCalledTimes(1);
  expect(screen.getByText("Synced 4 min ago")).toBeVisible();
  expect(screen.getByText("As of 2 min ago")).toBeVisible();
});
test("coalesces slow focus/show/timer refreshes and rejects a response if editing started during IPC", async () => {
  await start();
  let finish!: (workspace: Snapshot) => void;
  reads.mockImplementationOnce(
    () => new Promise<Snapshot>((resolve) => (finish = resolve)),
  );
  await focus();
  await focus();
  native.shown.forEach((callback) => callback());
  await vi.advanceTimersByTimeAsync(120_000);
  expect(reads).toHaveBeenCalledTimes(2);
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  await fireEvent.click(
    await screen.findByLabelText("Open Ratatoskr at login"),
  );
  finish({ ...current, plan: { ...current.plan, mode: "live" } });
  expect(screen.queryByText("Refresh paused while editing")).toBeNull();
  expect(screen.getByText("Staging")).toBeVisible();
  expect(screen.getByLabelText("Open Ratatoskr at login")).toBeChecked();
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(3));
});
test("initial read failure never claims ready-to-sync and can be retried", async () => {
  reads.mockRejectedValue(new Error("Configuration unreadable"));
  render(App);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "No good snapshot yet",
  );
  expect(screen.queryByText("Ready to sync")).toBeNull();
  reads.mockImplementation(() => current);
  await fireEvent.click(screen.getByRole("button", { name: "Retry refresh" }));
  expect(await screen.findByRole("heading", { name: /Skills/ })).toBeVisible();
});

test("deferred catch-up waits until the hidden window is shown", async () => {
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  await fireEvent.click(
    await screen.findByLabelText("Open Ratatoskr at login"),
  );
  await screen.findByRole("button", { name: "Save" });
  await focus();
  expect(screen.queryByText("Refresh paused while editing")).toBeNull();
  native.visible = false;
  native.resize.forEach((callback) => callback());
  await Promise.resolve();
  await Promise.resolve();
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  await vi.advanceTimersByTimeAsync(120_000);
  expect(reads).toHaveBeenCalledTimes(1);
  native.visible = true;
  native.shown.forEach((callback) => callback());
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(2));
});

test.each([
  "Cannot reopen workspace: Cannot show main window",
  "Desktop update diagnostics failed: configuration unreadable",
])(
  "shows native app errors through the shared handler: %s",
  async (message) => {
    await start();
    await emit("app-error", message);
    expect(await screen.findByRole("alert")).toHaveTextContent(message);
    // Successful updater diagnostics must not dismiss an unrelated app failure.
    await emit("app-error", null);
    expect(screen.getByRole("alert")).toHaveTextContent(message);
  },
);

test("native close prompts before losing unsaved changes", async () => {
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  await fireEvent.click(
    await screen.findByLabelText("Check for updates automatically"),
  );
  await screen.findByRole("button", { name: "Save" });
  const preventDefault = vi.fn();
  native.close.forEach((callback) => callback({ preventDefault }));
  flushSync();
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(
    screen.getByRole("dialog", { name: "You have unsaved changes" }),
  ).toBeVisible();
});

test("dirty close keeps editing, then explicit discard destroys the window", async () => {
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  await fireEvent.click(
    await screen.findByLabelText("Check for updates automatically"),
  );
  const preventDefault = vi.fn();
  native.close.forEach((callback) => callback({ preventDefault }));
  flushSync();
  await fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  expect(native.destroy).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
  native.close.forEach((callback) => callback({ preventDefault }));
  flushSync();
  await fireEvent.click(
    screen.getByRole("button", { name: "Discard and continue" }),
  );
  await waitFor(() => expect(native.destroy).toHaveBeenCalledOnce());
});

test("plan-changed refresh preserves an unrelated save error", async () => {
  current.schedule_installed = false;
  current.plan.conflicts = [];
  current.plan.conflict_details = [];
  current.legacy = [];
  const fresh = structuredClone(current);
  fresh.plan.changes = [];
  applyReply = { status: "plan_changed", workspace: fresh };
  await start();
  await emit("app-error", "A previous save failed: source changed");
  await fireEvent.click(
    screen.getByRole("button", { name: /Needs attention/ }),
  );
  await fireEvent.click(
    await screen.findByRole("button", { name: /Write .*files/ }),
  );
  expect(
    await screen.findByText("Already installed by background sync."),
  ).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("A previous save failed");
  expect(screen.queryByText(/Workspace changed since preview/)).toBeNull();
});

test("clean global instructions auto-reload on refresh and focus without rescanning workspace", async () => {
  let instructions = structuredClone(
    oracle("read_global_instructions") as SourceDocument,
  );
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_global_instructions") return instructions;
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(
    screen.getByRole("button", { name: /Global instructions/ }),
  );
  const editor = await screen.findByRole("textbox", {
    name: "Global instructions editor",
  });
  expect(editor).not.toHaveTextContent("Pulled from another machine.");

  // Background sync updates the file on disk while the editor is clean; quick focus
  // refreshes the open file without rescanning the entire workspace.
  instructions = {
    ...instructions,
    text: `${instructions.text}\nPulled from another machine.\n`,
    hash: "updated-hash-1",
  };
  await focus();
  await waitFor(() =>
    expect(editor).toHaveTextContent("Pulled from another machine."),
  );
  expect(reads).toHaveBeenCalledTimes(1);

  // Minute-timer workspace refresh also picks up later disk edits while clean.
  instructions = {
    ...instructions,
    text: `${instructions.text}Second background update.\n`,
    hash: "updated-hash-2",
  };
  await vi.advanceTimersByTimeAsync(60_000);
  await waitFor(() =>
    expect(editor).toHaveTextContent("Second background update."),
  );
  expect(reads).toHaveBeenCalledTimes(2);
});

test("stale focus reloads clean instructions before the workspace scan finishes", async () => {
  const instructions = vi.fn(() =>
    structuredClone(oracle("read_global_instructions") as SourceDocument),
  );
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_global_instructions") return instructions();
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(
    screen.getByRole("button", { name: /Global instructions/ }),
  );
  const editor = await screen.findByRole("textbox", {
    name: "Global instructions editor",
  });
  const updated = {
    ...instructions.mock.results[0].value,
    text: "Pulled while the window was away.",
    hash: "updated-hash",
  };
  instructions.mockReturnValue(updated);
  let finish!: (value: Snapshot) => void;
  reads.mockReturnValueOnce(new Promise((resolve) => (finish = resolve)));

  vi.setSystemTime(Date.now() + 20_000);
  await focus();
  expect(reads).toHaveBeenCalledTimes(2);
  await waitFor(() => expect(editor).toHaveTextContent(updated.text));
  expect(instructions).toHaveBeenCalledTimes(2);
  expect(screen.getByText("Staging")).toBeVisible();

  finish({ ...current, plan: { ...current.plan, mode: "live" } });
  expect(await screen.findByText("Live")).toBeVisible();
  expect(instructions).toHaveBeenCalledTimes(2);
});

test.each(["installed", "already current", "restart pending", "failed"])(
  "pending desktop update is protected by drafts and handles %s",
  async (outcome) => {
    if (outcome === "restart pending") current.desktop_restart_pending = true;
    else current.jobs.pending_desktop_update = "v999.0.0";
    type Outcome = { available: boolean; installed: boolean };
    let finish!: (value: Outcome) => void;
    let fail!: (error: Error) => void;
    const install = new Promise<Outcome>((resolve, reject) => {
      finish = resolve;
      fail = reject;
    });
    const update = vi.fn((_args: unknown) => install);
    const restart = vi.fn();
    mockIPC(
      (cmd, args) => {
        if (cmd === "read_workspace") return reads();
        if (cmd === "update_desktop") return update(args);
        if (cmd === "restart_desktop") return restart();
        if (cmd === "startup_update" || cmd === "set_desktop_busy")
          return false;
        return fixtureIPC(cmd, args as Record<string, unknown>);
      },
      { shouldMockEvents: true },
    );
    await start();
    const button = screen.getByRole("button", {
      name:
        outcome === "restart pending"
          ? "Restart to finish update"
          : "Update v999.0.0",
    });
    expect(button).toBeEnabled();
    expect(screen.queryByRole("alert")).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
    await fireEvent.click(
      await screen.findByLabelText("Open Ratatoskr at login"),
    );
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute(
      "title",
      "Save or discard changes before updating",
    );
    await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(button).toBeEnabled());

    await fireEvent.click(button);
    expect(update).toHaveBeenCalledExactlyOnceWith({ install: true });
    expect(screen.getByRole("button", { name: "Updating…" })).toBeDisabled();
    if (outcome === "failed") {
      fail(new Error("Download failed"));
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "Download failed",
      );
      expect(button).toBeEnabled();
    } else {
      const installed =
        outcome === "installed" || outcome === "restart pending";
      finish({ available: false, installed });
      if (installed)
        await waitFor(() => expect(restart).toHaveBeenCalledOnce());
      else {
        await waitFor(() => expect(button).not.toBeInTheDocument());
        // The helper may be holding the ledger lock. A stale hint from that
        // refresh must not bring the already-checked button back.
        await waitFor(() => expect(reads).toHaveBeenCalledTimes(2));
      }
    }
    if (outcome === "already current" || outcome === "failed")
      expect(restart).not.toHaveBeenCalled();
  },
);

test("clean Settings auto-reloads on workspace refresh and exposes Discard & reload on save conflict", async () => {
  let local = {
    settings: structuredClone(fixture.local_settings),
    hash: "config-v1",
  };
  let failOnce = true;
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_local_settings") return structuredClone(local);
      if (cmd === "save_local_settings") {
        if (failOnce) {
          failOnce = false;
          throw new Error("Local configuration changed; reload before saving");
        }
        return current;
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  const autoCheck = await screen.findByLabelText(
    "Check for updates automatically",
  );
  expect(autoCheck).toBeChecked();

  // External config edit picked up automatically on refresh while clean.
  local = {
    settings: {
      ...local.settings,
      updates: { ...local.settings.updates, automatic: false },
    },
    hash: "config-v2",
  };
  await vi.advanceTimersByTimeAsync(60_000);
  await waitFor(() => expect(autoCheck).not.toBeChecked());

  // Make an unsaved edit, hit conflict on Save, then use Discard & reload in the banner.
  await fireEvent.click(autoCheck);
  expect(autoCheck).toBeChecked();
  local = {
    settings: {
      ...local.settings,
      updates: { ...local.settings.updates, automatic: false },
    },
    hash: "config-v3",
  };
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Local configuration changed; reload before saving",
  );
  await fireEvent.click(
    screen.getByRole("button", { name: "Discard & reload" }),
  );
  await waitFor(() => expect(autoCheck).not.toBeChecked());
  expect(screen.queryByRole("alert")).toBeNull();
});

test("failed reload during Discard & reload keeps the error visible and preserves the draft", async () => {
  let local = {
    settings: structuredClone(fixture.local_settings),
    hash: "config-v1",
  };
  let failReads = false;
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_local_settings") {
        if (failReads) throw new Error("Disk read failed during reload");
        return structuredClone(local);
      }
      if (cmd === "save_local_settings") {
        throw new Error("Local configuration changed; reload before saving");
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  const autoCheck = await screen.findByLabelText(
    "Check for updates automatically",
  );
  await fireEvent.click(autoCheck);
  expect(autoCheck).not.toBeChecked();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Local configuration changed; reload before saving",
  );
  failReads = true;
  await fireEvent.click(
    screen.getByRole("button", { name: "Discard & reload" }),
  );
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Disk read failed during reload",
  );
  expect(autoCheck).not.toBeChecked();
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Save" })).toBeEnabled(),
  );
});

test("clean Agents & machines auto-reloads on workspace refresh", async () => {
  let home = "/fixture-home";
  let hash = "profile-v1";
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (
        cmd === "read_structured_source" &&
        (args as { file: string }).file === "machines/brunnr.toml"
      ) {
        const result = structuredClone(
          fixtureIPC(cmd, args as Record<string, unknown>),
        ) as { hash: string; values: Record<string, unknown> };
        result.hash = hash;
        result.values.home = home;
        return result;
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(
    screen.getByRole("button", { name: /Agents & machines/ }),
  );
  const homeField = (
    await screen.findAllByRole("textbox", { name: "Home" })
  )[0];
  expect(homeField).toHaveValue("/fixture-home");
  home = "/synced-home";
  hash = "profile-v2";
  await vi.advanceTimersByTimeAsync(60_000);
  await waitFor(() => expect(homeField).toHaveValue("/synced-home"));
});

// Data as the backend compares it: TOML tables have no key order.
function canonical(value: unknown): string {
  const sorted = (value: unknown): unknown =>
    Array.isArray(value)
      ? value.map(sorted)
      : value && typeof value === "object"
        ? Object.fromEntries(
            Object.keys(value)
              .sort()
              .map((key) => [
                key,
                sorted((value as Record<string, unknown>)[key]),
              ]),
          )
        : value;
  return JSON.stringify(sorted(value));
}

// Structured sources as the backend stores them: each save is checked against
// the hash it replaces, and an unconfirmed save reconciles against the file.
function mockStructuredSources() {
  const disk = new Map<string, Omit<StructuredSource, "file">>();
  const writes: { file: string; hash: string }[] = [];
  const faults = {
    reject: (_file: string): string | null => null,
    // The next read of this file after it is written fails once.
    failReadAfterWrite: null as string | null,
    // Writing this file succeeds once, but the snapshot after it fails.
    failSnapshotAfterWrite: null as string | null,
  };
  let failRead: string | null = null;
  let version = 0;
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_structured_source") {
        const file = (args as { file: string }).file;
        if (file === failRead) {
          failRead = null;
          throw new Error(`Cannot read ${file}`);
        }
        if (!disk.has(file)) {
          const { hash, values } = fixtureIPC(
            cmd,
            args as Record<string, unknown>,
          ) as StructuredSource;
          disk.set(file, { hash, values });
        }
        return structuredClone({ file, ...disk.get(file)! });
      }
      if (cmd === "save_structured_source") {
        const source = args as unknown as StructuredSource;
        writes.push({ file: source.file, hash: source.hash });
        // IPC args arrive as Svelte state proxies, which structuredClone rejects.
        const values = JSON.stringify(source.values);
        const stored = disk.get(source.file);
        if (source.hash !== stored?.hash)
          throw new Error("Source changed; reload before saving");
        const rejection = faults.reject(source.file);
        if (rejection) throw new Error(rejection);
        disk.set(source.file, {
          hash: `${source.file}-v${++version}`,
          values: JSON.parse(values),
        });
        if (!current.source_files.includes(source.file))
          current = {
            ...current,
            source_files: [...current.source_files, source.file],
          };
        if (source.file === faults.failReadAfterWrite) {
          faults.failReadAfterWrite = null;
          failRead = source.file;
        }
        if (source.file === faults.failSnapshotAfterWrite) {
          faults.failSnapshotAfterWrite = null;
          throw new Error("Cannot read the workspace");
        }
        return current;
      }
      if (cmd === "reconcile_structured_source") {
        const { file, hash, values } = args as unknown as StructuredSource;
        const stored = disk.get(file)!;
        if (
          hash !== stored.hash &&
          canonical(values) !== canonical(stored.values)
        )
          throw new Error("Source changed; reload before saving");
        return structuredClone({ file, ...stored });
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  return { disk, writes, faults };
}

async function openAgents() {
  await start();
  await fireEvent.click(
    screen.getByRole("button", { name: /Agents & machines/ }),
  );
  const home = (await screen.findAllByRole("textbox", { name: "Home" }))[0];
  return { home, skillsFolder: screen.getAllByLabelText("Skills folder")[0] };
}

test("Agents save that fails partway keeps unwritten edits and retries only them", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.reject = (file) =>
    file === "machines/brunnr.toml" ? "home must be an absolute path" : null;
  const { home, skillsFolder } = await openAgents();
  const harnessesHash = disk.get("harnesses.toml")!.hash;
  const brunnrHash = disk.get("machines/brunnr.toml")!.hash;

  // harnesses.toml is written first, then the brunnr profile is rejected.
  await fireEvent.input(skillsFolder, { target: { value: "agent-skills" } });
  await fireEvent.input(home, { target: { value: "relative-home" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "home must be an absolute path",
  );
  expect(screen.queryByRole("button", { name: "Discard & reload" })).toBeNull();
  expect(writes).toEqual([
    { file: "harnesses.toml", hash: harnessesHash },
    { file: "machines/brunnr.toml", hash: brunnrHash },
  ]);
  expect(disk.get("harnesses.toml")!.values.claude).toMatchObject({
    skills_dir: "agent-skills",
  });
  expect(skillsFolder).toHaveValue("agent-skills");
  expect(home).toHaveValue("relative-home");
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  // Fixing the profile and saving again sends only the profile, unconflicted.
  faults.reject = () => null;
  await fireEvent.input(home, { target: { value: "/fixed-home" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(writes.slice(2)).toEqual([
    { file: "machines/brunnr.toml", hash: brunnrHash },
  ]);
  expect(disk.get("machines/brunnr.toml")!.values.home).toBe("/fixed-home");
  expect(home).toHaveValue("/fixed-home");
  expect(skillsFolder).toHaveValue("agent-skills");
});

test("Agents save whose read-back fails after a write retries without losing the remaining edits", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.failReadAfterWrite = "harnesses.toml";
  const { home, skillsFolder } = await openAgents();
  const harnessesHash = disk.get("harnesses.toml")!.hash;
  const brunnrHash = disk.get("machines/brunnr.toml")!.hash;

  // harnesses.toml lands, but reading it back fails before the profile is sent.
  await fireEvent.input(skillsFolder, { target: { value: "agent-skills" } });
  await fireEvent.input(home, { target: { value: "/new-home" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read harnesses.toml",
  );
  expect(writes).toEqual([{ file: "harnesses.toml", hash: harnessesHash }]);
  expect(skillsFolder).toHaveValue("agent-skills");
  expect(home).toHaveValue("/new-home");
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  // Editing the written file again before the retry bases the edit on what
  // landed, so it is written against the new hash instead of conflicting.
  const landedHash = disk.get("harnesses.toml")!.hash;
  await fireEvent.input(skillsFolder, { target: { value: "shared-skills" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "Discard & reload" })).toBeNull();
  expect(writes.slice(1)).toEqual([
    { file: "harnesses.toml", hash: landedHash },
    { file: "machines/brunnr.toml", hash: brunnrHash },
  ]);
  expect(disk.get("harnesses.toml")!.values.claude).toMatchObject({
    skills_dir: "shared-skills",
  });
  expect(disk.get("machines/brunnr.toml")!.values.home).toBe("/new-home");
  expect(skillsFolder).toHaveValue("shared-skills");
  expect(home).toHaveValue("/new-home");
});

test("Agents edit reverted after an unconfirmed save stays unsaved and is written back", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.failReadAfterWrite = "harnesses.toml";
  const { skillsFolder } = await openAgents();
  const original = (skillsFolder as HTMLInputElement).value;

  await fireEvent.input(skillsFolder, { target: { value: "agent-skills" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read harnesses.toml",
  );
  const landedHash = disk.get("harnesses.toml")!.hash;

  // The form matches the old baseline again, but the file holds the edit.
  await fireEvent.input(skillsFolder, { target: { value: original } });
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(writes.slice(1)).toEqual([
    { file: "harnesses.toml", hash: landedHash },
  ]);
  expect(disk.get("harnesses.toml")!.values.claude).toMatchObject({
    skills_dir: original,
  });
});

test("Agents edit reverted after an unconfirmed save that was then changed elsewhere reports a conflict", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.failReadAfterWrite = "harnesses.toml";
  const { skillsFolder } = await openAgents();
  const original = (skillsFolder as HTMLInputElement).value;

  await fireEvent.input(skillsFolder, { target: { value: "agent-skills" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read harnesses.toml",
  );

  // Someone else changes the file; the form is reverted to the old baseline.
  const changed = structuredClone(disk.get("harnesses.toml")!);
  (changed.values.claude as Table).skills_dir = "elsewhere";
  disk.set("harnesses.toml", { ...changed, hash: "external" });
  await fireEvent.input(skillsFolder, { target: { value: original } });
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Source changed; reload before saving",
  );
  expect(
    screen.getByRole("button", { name: "Discard & reload" }),
  ).toBeInTheDocument();
  expect(writes).toHaveLength(1);
  expect(disk.get("harnesses.toml")!.hash).toBe("external");
  expect(skillsFolder).toHaveValue(original);
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
});

test("Agents retry of a new profile whose snapshot failed after it was written keeps the profile", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.failSnapshotAfterWrite = "machines/eir.toml";
  await openAgents();

  await fireEvent.click(screen.getByRole("button", { name: "＋ Add machine" }));
  await fireEvent.input(screen.getByLabelText("Machine identifier"), {
    target: { value: "eir" },
  });
  await fireEvent.click(screen.getByRole("button", { name: "Create profile" }));
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read the workspace",
  );
  expect(disk.has("machines/eir.toml")).toBe(true);
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  // The retry finds the profile on disk, so it writes nothing and keeps it.
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(writes.map((write) => write.file)).toEqual(["machines/eir.toml"]);
  expect(screen.getByRole("heading", { name: /Eir$/ })).toBeInTheDocument();
});

// Adds the machine profile `eir` with a custom Home and saves it; the write
// lands, but the workspace snapshot after it fails.
async function saveNewProfileWithFailedSnapshot(
  faults: ReturnType<typeof mockStructuredSources>["faults"],
) {
  faults.failSnapshotAfterWrite = "machines/eir.toml";
  await openAgents();
  await fireEvent.click(screen.getByRole("button", { name: "＋ Add machine" }));
  await fireEvent.input(screen.getByLabelText("Machine identifier"), {
    target: { value: "eir" },
  });
  await fireEvent.click(screen.getByRole("button", { name: "Create profile" }));
  const homes = screen.getAllByRole("textbox", { name: "Home" });
  await fireEvent.input(homes[homes.length - 1], {
    target: { value: "/eir-home" },
  });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read the workspace",
  );
}

test("Agents retry of a new profile whose workspace read fails stays retryable", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  await saveNewProfileWithFailedSnapshot(faults);

  // The retry reconciles the profile, but the workspace cannot be read.
  reads.mockImplementationOnce(() => {
    throw new Error("Workspace unavailable");
  });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Workspace unavailable",
    ),
  );
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();

  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(writes.map((write) => write.file)).toEqual(["machines/eir.toml"]);
  expect(screen.getByRole("heading", { name: /Eir$/ })).toBeInTheDocument();
  expect(disk.get("machines/eir.toml")!.values.home).toBe("/eir-home");
});

test("Agents discard after a new profile whose snapshot failed shows the profile from disk", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  await saveNewProfileWithFailedSnapshot(faults);

  // A discard that cannot read the workspace keeps the unconfirmed save.
  reads.mockImplementationOnce(() => {
    throw new Error("Workspace unavailable");
  });
  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Workspace unavailable",
    ),
  );
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  await fireEvent.click(screen.getByRole("button", { name: "Discard" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("heading", { name: /Eir$/ })).toBeInTheDocument();
  const homes = screen.getAllByRole("textbox", { name: "Home" });
  expect(homes[homes.length - 1]).toHaveValue("/eir-home");

  // Adding the profile again cannot replace it with defaults.
  await fireEvent.click(screen.getByRole("button", { name: "＋ Add machine" }));
  await fireEvent.input(screen.getByLabelText("Machine identifier"), {
    target: { value: "eir" },
  });
  await fireEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect((await screen.findAllByRole("alert"))[0]).toHaveTextContent(
    "A profile named eir already exists",
  );
  expect(writes.map((write) => write.file)).toEqual(["machines/eir.toml"]);
  expect(disk.get("machines/eir.toml")!.values.home).toBe("/eir-home");
});

test("Agents retry reports a conflict on an unconfirmed save before writing other files", async () => {
  const { disk, writes, faults } = mockStructuredSources();
  faults.failReadAfterWrite = "machines/brunnr.toml";
  const { home, skillsFolder } = await openAgents();
  const harnesses = structuredClone(disk.get("harnesses.toml")!);

  await fireEvent.input(home, { target: { value: "/new-home" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read machines/brunnr.toml",
  );

  // Someone else changes the profile; harnesses.toml is then edited here.
  const changed = structuredClone(disk.get("machines/brunnr.toml")!);
  changed.values.home = "/elsewhere";
  disk.set("machines/brunnr.toml", { ...changed, hash: "external" });
  await fireEvent.input(skillsFolder, { target: { value: "agent-skills" } });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Source changed; reload before saving",
    ),
  );
  expect(writes.map((write) => write.file)).toEqual(["machines/brunnr.toml"]);
  expect(disk.get("harnesses.toml")).toEqual(harnesses);
  expect(skillsFolder).toHaveValue("agent-skills");
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
});

// The local configuration as the backend stores it; see mockStructuredSources.
// Like the backend, it omits an unset alert.
function mockLocalSettings() {
  let local = {
    settings: structuredClone(fixture.local_settings),
    hash: "config-v1",
  };
  const expectedHashes: string[] = [];
  const faults = { login: false, readAfterWrite: false };
  let failRead = false;
  let login = false;
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_local_settings") {
        if (failRead) {
          failRead = false;
          throw new Error("Cannot read the local configuration");
        }
        return structuredClone(local);
      }
      if (cmd === "save_local_settings") {
        const { candidate, expectedHash } = args as {
          candidate: typeof local.settings;
          expectedHash: string;
        };
        expectedHashes.push(expectedHash);
        if (expectedHash !== local.hash)
          throw new Error("Local configuration changed; reload before saving");
        local = {
          settings: stored(candidate),
          hash: `config-v${Number(local.hash.slice(8)) + 1}`,
        };
        failRead = faults.readAfterWrite;
        faults.readAfterWrite = false;
        return current;
      }
      if (cmd === "reconcile_local_settings") {
        const { candidate, expectedHash } = args as {
          candidate: typeof local.settings;
          expectedHash: string;
        };
        if (
          expectedHash !== local.hash &&
          canonical(stored(candidate)) !== canonical(local.settings)
        )
          throw new Error("Local configuration changed; reload before saving");
        return structuredClone(local);
      }
      if (cmd === "login_enabled") return login;
      if (cmd === "set_login_enabled") {
        if (faults.login) throw new Error("Could not register the login item");
        login = (args as { enabled: boolean }).enabled;
        return login;
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  function stored(candidate: typeof local.settings) {
    const settings = structuredClone(candidate);
    if (settings.alert === null) delete settings.alert;
    return settings;
  }
  return {
    local: () => local,
    setLocal: (next: typeof local) => {
      local = next;
    },
    login: () => login,
    expectedHashes,
    faults,
  };
}

async function openSettings() {
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  const autoCheck = await screen.findByLabelText(
    "Check for updates automatically",
  );
  const loginBox = screen.getByLabelText("Open Ratatoskr at login");
  expect(autoCheck).toBeChecked();
  expect(loginBox).not.toBeChecked();
  return { autoCheck, loginBox };
}

test("Settings save that fails on the login item retries without a false conflict", async () => {
  const backend = mockLocalSettings();
  backend.faults.login = true;
  const { autoCheck, loginBox } = await openSettings();

  // The configuration is written, then the login item fails.
  await fireEvent.click(autoCheck);
  await fireEvent.click(loginBox);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Could not register the login item",
  );
  expect(backend.local().settings.updates.automatic).toBe(false);
  expect(autoCheck).not.toBeChecked();
  expect(loginBox).toBeChecked();
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  // Only the login item is still pending, so the retry leaves the
  // configuration alone.
  backend.faults.login = false;
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(backend.expectedHashes).toEqual(["config-v1"]);
  expect(backend.login()).toBe(true);
  expect(loginBox).toBeChecked();
  expect(autoCheck).not.toBeChecked();
});

test("Settings save whose read-back fails after the write still saves the login item on retry", async () => {
  const backend = mockLocalSettings();
  backend.faults.readAfterWrite = true;
  const { autoCheck, loginBox } = await openSettings();

  await fireEvent.click(autoCheck);
  await fireEvent.click(loginBox);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read the local configuration",
  );
  expect(backend.local()).toMatchObject({
    hash: "config-v2",
    settings: { updates: { automatic: false } },
  });
  expect(backend.login()).toBe(false);
  expect(autoCheck).not.toBeChecked();
  expect(loginBox).toBeChecked();
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();

  // Editing the configuration again before the retry bases the edit on what
  // landed, so it is written against the new hash instead of conflicting, and
  // the login item is set.
  await fireEvent.input(screen.getByLabelText(/Nightly time/), {
    target: { value: "04:30" },
  });
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "Discard & reload" })).toBeNull();
  expect(backend.expectedHashes).toEqual(["config-v1", "config-v2"]);
  expect(backend.local()).toMatchObject({
    hash: "config-v3",
    settings: { updates: { automatic: false, time: "04:30" } },
  });
  expect(backend.login()).toBe(true);
  expect(autoCheck).not.toBeChecked();
  expect(loginBox).toBeChecked();
});

test("Settings edit reverted after an unconfirmed save stays unsaved and is written back", async () => {
  const backend = mockLocalSettings();
  backend.faults.readAfterWrite = true;
  const { autoCheck } = await openSettings();

  await fireEvent.click(autoCheck);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read the local configuration",
  );
  expect(backend.local().settings.updates.automatic).toBe(false);

  // The form matches the old baseline again, but the file holds the edit.
  await fireEvent.click(autoCheck);
  expect(autoCheck).toBeChecked();
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByText("Unsaved changes")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(backend.expectedHashes).toEqual(["config-v1", "config-v2"]);
  expect(backend.local()).toMatchObject({
    hash: "config-v3",
    settings: { updates: { automatic: true } },
  });
});

test("Settings edit reverted after an unconfirmed save that was then changed elsewhere reports a conflict", async () => {
  const backend = mockLocalSettings();
  backend.faults.readAfterWrite = true;
  const { autoCheck } = await openSettings();

  await fireEvent.click(autoCheck);
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Cannot read the local configuration",
  );

  // Someone else changes the file; the form is reverted to the old baseline.
  const changed = structuredClone(backend.local());
  changed.settings.updates.time = "05:45";
  backend.setLocal({ ...changed, hash: "config-external" });
  await fireEvent.click(autoCheck);
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
  await fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Local configuration changed; reload before saving",
  );
  expect(
    screen.getByRole("button", { name: "Discard & reload" }),
  ).toBeInTheDocument();
  expect(backend.expectedHashes).toEqual(["config-v1"]);
  expect(backend.local().hash).toBe("config-external");
  expect(autoCheck).toBeChecked();
  expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
});

test("in-flight clean reload never overwrites an edit started before IPC returns", async () => {
  let local = {
    settings: structuredClone(fixture.local_settings),
    hash: "config-v1",
  };
  let finishRead: ((value: typeof local) => void) | undefined;
  let readCount = 0;
  mockIPC(
    (cmd, args) => {
      if (cmd === "read_workspace") return reads();
      if (cmd === "read_local_settings") {
        readCount++;
        if (readCount === 2) {
          return new Promise<typeof local>((resolve) => {
            finishRead = resolve;
          });
        }
        return structuredClone(local);
      }
      if (cmd === "startup_update" || cmd === "set_desktop_busy") return false;
      return fixtureIPC(cmd, args as Record<string, unknown>);
    },
    { shouldMockEvents: true },
  );
  await start();
  await fireEvent.click(screen.getByRole("button", { name: /Settings/ }));
  const login = await screen.findByLabelText("Open Ratatoskr at login");
  expect(login).not.toBeChecked();

  // Trigger a focus reload while clean; start editing before the IPC resolves.
  await focus();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(finishRead).toBeDefined();
  await fireEvent.click(login);
  expect(login).toBeChecked();
  finishRead!({
    settings: {
      ...local.settings,
      updates: { ...local.settings.updates, automatic: false },
    },
    hash: "config-v2",
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(login).toBeChecked();
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
});
