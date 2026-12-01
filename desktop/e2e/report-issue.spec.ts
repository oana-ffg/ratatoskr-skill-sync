import { expect, test } from "@playwright/test";
import type { ReportFailure } from "../src/report-issue";
import { fixtureIPC } from "../tests/fixture";
import { installFixture } from "./helpers";

const context = {
  project: "ratatoskr-skill-sync",
  appVersion: "0.2.27",
  os: "macos/aarch64",
};

test("discloses report metadata and shows the public fallback after a service rejection", async ({
  page,
}) => {
  let failure: ReportFailure = {
    message: "Enter a single valid reply email address or leave it blank.",
    retry: "edit_required",
    retryAfterSeconds: 0,
    fallback: false,
  };
  await installFixture(page, (cmd, args) => {
    if (cmd === "report_context") return context;
    if (cmd === "report_diagnostics") return "Last recorded sync: completed";
    if (cmd === "submit_issue_report") return failure;
    return fixtureIPC(cmd, args);
  });
  await page.goto("/");
  await page.evaluate(() => {
    const ipc = window.__TAURI_INTERNALS__;
    const invoke = ipc.invoke;
    // Exposed functions serialize errors, so reject with the IPC object in-page.
    ipc.invoke = async (cmd, args, options) => {
      if (cmd === "submit_issue_report") throw await invoke(cmd, args, options);
      return invoke(cmd, args, options);
    };
  });
  await page.getByRole("button", { name: "Report Issue" }).click();
  const dialog = page.getByRole("dialog", { name: "Report Issue" });
  await expect(
    dialog.getByText(
      "Always included: Ratatoskr 0.2.27 · macos/aarch64 (sent to FireFun Games).",
    ),
  ).toBeVisible();
  await expect(dialog.getByLabel("Summary")).toHaveAttribute(
    "maxlength",
    "160",
  );
  await expect(dialog.getByLabel("Description")).toHaveAttribute(
    "maxlength",
    "4000",
  );
  const replyEmail = dialog.getByLabel("Reply email");
  await expect(replyEmail).toHaveAttribute("maxlength", "254");
  const includeLogs = dialog.getByRole("checkbox", {
    name: "Include diagnostic logs",
  });
  await includeLogs.check();
  await expect(includeLogs).toHaveAccessibleDescription(
    "Turn this off to omit all diagnostics below.",
  );
  await expect(dialog.getByLabel("Diagnostic preview")).toBeVisible();
  await includeLogs.uncheck();
  await expect(dialog.getByLabel("Diagnostic preview")).toHaveCount(0);

  await dialog.getByLabel("Description").fill("Sync stopped after saving.");
  await replyEmail.fill("invalid address");
  const submit = dialog.getByRole("button", { name: "Submit report" });
  const retry = dialog.getByRole("button", { name: "Retry submission" });
  const copy = dialog.getByRole("button", { name: "Copy Report" });
  const github = dialog.getByRole("button", {
    name: "Open Public GitHub Issues",
  });
  await submit.click();
  await expect(dialog.getByRole("alert")).toHaveText(failure.message);
  await expect(submit).toBeDisabled();
  await expect(copy).toHaveCount(0);
  await expect(github).toHaveCount(0);

  failure = {
    message: "The service did not accept the report format.",
    retry: "not_allowed",
    retryAfterSeconds: 0,
    fallback: true,
  };
  await replyEmail.clear();
  await submit.click();
  await expect(dialog.getByRole("alert")).toHaveText(failure.message);
  await expect(retry).toHaveCount(0);
  await expect(copy).toBeEnabled();
  await expect(github).toBeVisible();
  await expect(
    dialog.getByText("Anything posted on GitHub Issues is publicly visible."),
  ).toBeVisible();

  failure = {
    message: "The service already received an identical report.",
    retry: "not_allowed",
    retryAfterSeconds: 300,
    fallback: false,
  };
  await dialog.getByLabel("Description").fill("A separate sync problem.");
  await submit.click();
  await expect(dialog.getByRole("alert")).toHaveText(failure.message);
  await expect(retry).toHaveCount(0);
  await expect(copy).toHaveCount(0);
  await expect(dialog.getByText(/Try again in/)).toHaveCount(0);
  await dialog.getByLabel("Description").fill("Another separate problem.");
  await expect(submit).toBeDisabled();
  await expect(dialog.getByText(/Try again in/)).toBeVisible();
});
