import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/svelte";
import { Channel } from "@tauri-apps/api/core";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import App from "../App.svelte";
import { RETRY_WINDOW_MS, type ReportPhase } from "../report-issue";
import { fixtureIPC } from "../../tests/fixture";
import ReportIssue from "./ReportIssue.svelte";

const context = {
  project: "ratatoskr-skill-sync",
  appVersion: "0.2.27",
  os: "macos/aarch64",
};
const diagnosticText =
  "Last recorded sync: failed (Git)\nHelper updater: failure recorded";
const unavailable = {
  message: "Issue reporting is temporarily unavailable.",
  retry: "allowed",
  retryAfterSeconds: 0,
  fallback: true,
};

function mockReports(
  handler: (name: string, args: Record<string, unknown>) => unknown,
) {
  const calls = vi.fn((name: string, args: Record<string, unknown>) => {
    if (name === "report_context") return context;
    return handler(name, args);
  });
  mockIPC((name, args) => calls(name, args as Record<string, unknown>));
  return calls;
}

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function fillDescription(text = "Sync stopped after saving.") {
  await fireEvent.input(screen.getByLabelText("Description"), {
    target: { value: text },
  });
}

test("Report Issue opens from the app top bar and sends a text-only report by default", async () => {
  vi.stubGlobal("isTauri", true);
  mockWindows("main");
  const calls = mockReports((name, args) => {
    if (name === "startup_update" || name === "plugin:window|is_minimized")
      return false;
    if (name === "plugin:window|is_visible") return true;
    if (name.startsWith("plugin:event|")) return 1;
    if (name === "submit_issue_report") return { ok: true, duplicate: false };
    return fixtureIPC(name, args);
  });
  const busyCalls = () =>
    calls.mock.calls.filter(([name]) => name === "set_desktop_busy");
  render(App);
  await screen.findByRole("heading", { name: /Skills/ });
  await fireEvent.click(screen.getByRole("button", { name: "Report Issue" }));
  const dialog = within(screen.getByRole("dialog", { name: "Report Issue" }));
  expect(
    dialog.getByRole("checkbox", { name: "Include diagnostic logs" }),
  ).not.toBeChecked();
  expect(dialog.queryByLabelText("Diagnostic preview")).toBeNull();
  expect(
    await dialog.findByText(
      "Always included: Ratatoskr 0.2.27 · macos/aarch64 (sent to FireFun Games).",
    ),
  ).toBeVisible();
  expect(busyCalls()).toEqual([["set_desktop_busy", { busy: false }]]);
  expect(dialog.getByRole("button", { name: "Submit report" })).toBeDisabled();
  await fillDescription();
  expect(busyCalls().at(-1)).toEqual(["set_desktop_busy", { busy: true }]);
  await fireEvent.click(dialog.getByRole("button", { name: "Submit report" }));
  expect(await dialog.findByText("Your report was submitted.")).toBeVisible();
  expect(busyCalls().at(-1)).toEqual(["set_desktop_busy", { busy: false }]);
  expect(calls.mock.calls.some(([name]) => name === "report_diagnostics")).toBe(
    false,
  );
  const request = calls.mock.calls.find(
    ([name]) => name === "submit_issue_report",
  )?.[1].report;
  expect(request).toEqual({
    reportId: expect.stringMatching(
      /^[\da-f]{8}-(?:[\da-f]{4}-)4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/,
    ),
    summary: "",
    message: "Sync stopped after saving.",
    replyTo: "",
    includeLogs: false,
  });
  await fireEvent.click(dialog.getByRole("button", { name: "Done" }));
  await fireEvent.click(screen.getByRole("button", { name: "Report Issue" }));
  expect(screen.getByLabelText("Description")).toHaveValue("");
});

test("shows the exact diagnostic text and keeps email and diagnostics out of Copy Report", async () => {
  const calls = mockReports((name) => {
    if (name === "report_diagnostics") return diagnosticText;
    if (name === "submit_issue_report") throw unavailable;
  });
  render(ReportIssue, { open: true });
  await fireEvent.input(screen.getByLabelText(/Summary/), {
    target: { value: "Sync problem" },
  });
  await fireEvent.input(screen.getByLabelText(/Reply email/), {
    target: { value: "private@example.test" },
  });
  await fillDescription();
  await fireEvent.click(
    screen.getByRole("checkbox", { name: "Include diagnostic logs" }),
  );
  expect(await screen.findByLabelText("Diagnostic preview")).toHaveValue(
    diagnosticText,
  );
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    unavailable.message,
  );
  expect(screen.getByLabelText(/Reply email/)).toHaveValue(
    "private@example.test",
  );

  const request = calls.mock.calls.find(
    ([name]) => name === "submit_issue_report",
  )?.[1].report as {
    reportId: string;
    logs: string;
    includeLogs: boolean;
  };
  expect(request).toMatchObject({ includeLogs: true, logs: diagnosticText });
  await fireEvent.click(screen.getByRole("button", { name: "Copy Report" }));
  await screen.findByText("Report copied.");
  expect(calls).toHaveBeenCalledWith("copy_issue_text", {
    text: `Project: ratatoskr-skill-sync\nApp version: 0.2.27\nOS: macos/aarch64\nReport ID: ${request.reportId}\nSummary: Sync problem\n\nSync stopped after saving.`,
  });
  await fireEvent.click(
    screen.getByRole("button", { name: "Copy Diagnostics" }),
  );
  expect(calls).toHaveBeenCalledWith("copy_issue_text", {
    text: diagnosticText,
  });
  await fireEvent.click(
    screen.getByRole("button", { name: "Open Public GitHub Issues" }),
  );
  expect(calls.mock.calls.some(([name]) => name === "open_issue_tracker")).toBe(
    true,
  );
});

test("uses a stable ID for unchanged details and respects Retry-After even after edits", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  const calls = mockReports((name) => {
    if (name === "submit_issue_report")
      throw {
        message: "This report is still being delivered.",
        retry: "allowed",
        retryAfterSeconds: 5,
        fallback: true,
      };
  });
  render(ReportIssue, { open: true });
  await fillDescription();
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  expect(await screen.findByText("Try again in 5 seconds.")).toBeVisible();
  expect(
    screen.getByRole("button", { name: "Retry submission" }),
  ).toBeDisabled();
  await fillDescription("Edited description");
  expect(screen.getByRole("button", { name: "Submit report" })).toBeDisabled();
  await fillDescription("  Sync stopped after saving.  ");
  await act(() => vi.advanceTimersByTimeAsync(5_000));
  const retry = screen.getByRole("button", { name: "Retry submission" });
  expect(retry).toBeEnabled();
  await fireEvent.click(retry);
  await screen.findByText("Try again in 5 seconds.");
  await act(() => vi.advanceTimersByTimeAsync(5_000));
  await fillDescription("A separate report");
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  const reports = calls.mock.calls
    .filter(([name]) => name === "submit_issue_report")
    .map(([, args]) => args.report as { reportId: string; message: string });
  expect(reports).toHaveLength(3);
  expect(reports[1]).toEqual(reports[0]);
  expect(reports[2].reportId).not.toBe(reports[0].reportId);
});

test("stops offering a retry after 23 hours and retains the draft and fallback", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  mockReports((name) => {
    if (name === "submit_issue_report") throw unavailable;
  });
  render(ReportIssue, { open: true });
  await fillDescription();
  const started = Date.now();
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  await screen.findByText(unavailable.message);
  vi.setSystemTime(started + RETRY_WINDOW_MS);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "delivery is unconfirmed",
  );
  expect(
    screen.getByRole("button", { name: "Retry submission" }),
  ).toBeDisabled();
  expect(screen.getByRole("button", { name: "Copy Report" })).toBeEnabled();
  expect(screen.getByLabelText("Description")).toHaveValue(
    "Sync stopped after saving.",
  );
});

test("cancels the preparation and keeps the description ready for another attempt", async () => {
  let cancel: () => void = () => {
    throw new Error("No submission to cancel");
  };
  const calls = mockReports((name, args) => {
    if (name === "cancel_issue_report") cancel();
    if (name === "submit_issue_report") {
      const phase = args.onPhase as Channel<ReportPhase>;
      phase.onmessage("preparing");
      return new Promise((_resolve, reject) => {
        cancel = () =>
          reject({
            message: "Report preparation cancelled.",
            retry: "cancelled",
            retryAfterSeconds: 0,
            fallback: false,
          });
      });
    }
  });
  render(ReportIssue, { open: true });
  await fillDescription();
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  await fireEvent.click(
    await screen.findByRole("button", { name: "Cancel preparation" }),
  );
  expect(
    await screen.findByText("Report preparation cancelled."),
  ).toBeVisible();
  expect(
    calls.mock.calls.some(([name]) => name === "cancel_issue_report"),
  ).toBe(true);
  expect(screen.getByLabelText("Description")).toHaveValue(
    "Sync stopped after saving.",
  );
  expect(screen.getByRole("button", { name: "Submit report" })).toBeEnabled();
});

test("a failed diagnostic preview disables sharing and leaves the text report available", async () => {
  const calls = mockReports((name) => {
    if (name === "report_diagnostics")
      throw new Error("Sensitive internal error");
    if (name === "submit_issue_report") return { ok: true, duplicate: false };
  });
  render(ReportIssue, { open: true });
  await fillDescription();
  const toggle = screen.getByRole("checkbox", {
    name: "Include diagnostic logs",
  });
  await fireEvent.click(toggle);
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Could not prepare a diagnostic preview",
  );
  expect(toggle).not.toBeChecked();
  expect(screen.queryByLabelText("Diagnostic preview")).toBeNull();
  await fireEvent.click(screen.getByRole("button", { name: "Submit report" }));
  await screen.findByText("Your report was submitted.");
  expect(
    calls.mock.calls.find(([name]) => name === "submit_issue_report")?.[1]
      .report,
  ).toMatchObject({ includeLogs: false });
});
