<script lang="ts">
  import { Channel } from "@tauri-apps/api/core";
  import { SvelteMap } from "svelte/reactivity";
  import Dialog from "./Dialog.svelte";
  import {
    asReportFailure,
    copyableReport,
    reportApi,
    reportId,
    RETRY_WINDOW_MS,
    type ReportDetails,
    type ReportFailure,
    type ReportPhase,
  } from "../report-issue";

  let {
    open = $bindable(false),
    onbusychange,
  }: { open: boolean; onbusychange?: (busy: boolean) => void } = $props();

  interface Attempt {
    id: string;
    firstAttempt: number | null;
    failure: ReportFailure | null;
  }

  let summary = $state("");
  let message = $state("");
  let replyTo = $state("");
  let includeLogs = $state(false);
  let diagnostics = $state<string>();
  let loadingDiagnostics = $state(false);
  let diagnosticError = $state("");
  let context = $state<Awaited<ReturnType<typeof reportApi.context>>>();
  let contextError = $state("");
  let phase = $state<ReportPhase | "starting" | "cancelling">();
  let submissionChannel: Channel<ReportPhase> | undefined;
  let submitted = $state(false);
  let feedback = $state("");
  let actionError = $state("");
  let now = $state(Date.now());
  let retryAfter = $state(0);
  const attempts = new SvelteMap<string, Attempt>();

  const details: ReportDetails = $derived({
    summary: summary.trim(),
    message: message.trim(),
    replyTo: replyTo.trim(),
    includeLogs,
    ...(includeLogs && diagnostics !== undefined ? { logs: diagnostics } : {}),
  });
  const key = $derived(JSON.stringify(details));
  const attempt = $derived(attempts.get(key));
  const failure = $derived(attempt?.failure);
  const terminal = $derived(failure?.retry === "not_allowed");
  const fallback = $derived(failure?.fallback && !phase);
  const retryStartedAt = $derived(
    failure?.retry === "allowed" ? attempt?.firstAttempt : null,
  );
  const expired = $derived(
    retryStartedAt != null && now >= retryStartedAt + RETRY_WINDOW_MS,
  );
  const waitSeconds = $derived(Math.ceil(Math.max(0, retryAfter - now) / 1000));
  const clockNeeded = $derived(
    waitSeconds > 0 || (retryStartedAt != null && !expired),
  );
  const cannotSubmit = $derived(
    !!phase ||
      !details.message ||
      (includeLogs && diagnostics === undefined) ||
      expired ||
      waitSeconds > 0 ||
      terminal ||
      failure?.retry === "edit_required",
  );
  const busy = $derived(
    !!(
      phase ||
      (!submitted &&
        (details.summary || details.message || details.replyTo || includeLogs))
    ),
  );

  $effect(() => onbusychange?.(busy));

  $effect(() => {
    if (open && !context) {
      void reportApi
        .context()
        .then((value) => {
          context = value;
          contextError = "";
        })
        .catch(() => {
          contextError =
            "Could not read the app details for copying the report.";
        });
    }
  });

  $effect(() => {
    if (!open || !clockNeeded) return;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  function selectDiagnostics(checked: boolean) {
    includeLogs = checked;
    diagnosticError = "";
    if (!includeLogs || diagnostics !== undefined || loadingDiagnostics) return;
    loadingDiagnostics = true;
    void reportApi
      .diagnostics()
      .then((text) => {
        if (!text) throw new Error("Empty diagnostic preview");
        diagnostics = text;
      })
      .catch(() => {
        if (includeLogs) {
          includeLogs = false;
          diagnosticError =
            "Could not prepare a diagnostic preview. You can still submit your description.";
        }
      })
      .finally(() => (loadingDiagnostics = false));
  }

  function close() {
    if (phase === "preparing") {
      void cancel();
      return;
    }
    if (phase) return;
    open = false;
    if (submitted) {
      summary = message = replyTo = "";
      includeLogs = submitted = false;
      diagnostics = undefined;
      diagnosticError = feedback = actionError = "";
      // Retain a server-imposed wait across drafts during this app session.
      attempts.clear();
    }
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    now = Date.now();
    if (cannotSubmit) return;
    const startedAt = now;
    const submittedKey = key;
    const sentDetails = $state.snapshot(details);
    const previous = attempt;
    const current = {
      id: previous?.id ?? reportId(),
      firstAttempt: previous?.firstAttempt ?? null,
      failure: null,
    };
    attempts.set(submittedKey, current);
    phase = "starting";
    feedback = actionError = "";
    try {
      const channel = new Channel<ReportPhase>((next) => {
        if (
          submissionChannel === channel &&
          (phase !== "cancelling" || next === "sending")
        )
          phase = next;
      });
      submissionChannel = channel;
      await reportApi.submit(current.id, sentDetails, channel);
      submitted = true;
    } catch (error) {
      const failure = asReportFailure(error);
      if (failure.retry === "cancelled") {
        feedback = failure.message;
        attempts.set(submittedKey, previous ?? current);
      } else {
        const failedAt = Date.now();
        now = failedAt;
        if (failure.retryAfterSeconds)
          retryAfter = Math.max(
            retryAfter,
            failedAt + failure.retryAfterSeconds * 1000,
          );
        attempts.set(submittedKey, {
          ...current,
          firstAttempt:
            current.firstAttempt ??
            (failure.fallback && failure.retry === "allowed"
              ? startedAt
              : null),
          failure,
        });
      }
    } finally {
      submissionChannel = undefined;
      phase = undefined;
    }
  }

  async function cancel() {
    const channel = submissionChannel;
    if (phase !== "preparing" || !channel) return;
    phase = "cancelling";
    try {
      await reportApi.cancel(channel.id);
    } catch {
      if (submissionChannel === channel && phase === "cancelling") {
        phase = "preparing";
        actionError = "Could not cancel report preparation.";
      }
    }
  }

  async function runFallback(
    action: () => Promise<void>,
    success: string,
    error: string,
  ) {
    actionError = feedback = "";
    try {
      await action();
      feedback = success;
    } catch {
      actionError = error;
    }
  }

  function copyReport() {
    if (!context || !attempt) return;
    const text = copyableReport(context, attempt.id, details);
    void runFallback(
      () => reportApi.copy(text),
      "Report copied.",
      "Could not copy the report to the clipboard.",
    );
  }
</script>

{#if open}
  <Dialog
    title="Report Issue"
    onclose={close}
    showError={false}
    closeDisabled={!!phase && phase !== "preparing"}
  >
    {#if submitted}
      <p role="status" class="success-message">Your report was submitted.</p>
      <footer class="dialog-actions">
        <button class="primary" onclick={close}>Done</button>
      </footer>
    {:else}
      <form onsubmit={submit}>
        <fieldset disabled={!!phase}>
          <label>
            Summary <small>Optional</small>
            <input bind:value={summary} maxlength="160" />
          </label>
          <label>
            Description
            <textarea bind:value={message} rows="5" maxlength="4000" required
            ></textarea>
          </label>
          <label>
            Reply email <small>Optional</small>
            <input
              type="text"
              inputmode="email"
              autocomplete="email"
              bind:value={replyTo}
              maxlength="254"
            />
          </label>
          <label class="diagnostics-toggle">
            <input
              type="checkbox"
              checked={includeLogs}
              aria-describedby={includeLogs
                ? "report-diagnostics-hint"
                : undefined}
              onchange={(event) =>
                selectDiagnostics(event.currentTarget.checked)}
            />
            Include diagnostic logs
          </label>
          {#if includeLogs}
            <p class="muted" id="report-diagnostics-hint">
              Turn this off to omit all diagnostics below.
            </p>
            {#if diagnostics !== undefined}
              <textarea
                class="diagnostic-preview"
                aria-label="Diagnostic preview"
                rows="7"
                readonly
                value={diagnostics}></textarea>
            {:else}
              <p role="status">Preparing the diagnostic preview…</p>
            {/if}
          {/if}
        </fieldset>
        <p class="muted">
          Always included: {context
            ? `Ratatoskr ${context.appVersion} · ${context.os}`
            : "Ratatoskr version and OS/architecture"} (sent to FireFun Games).
        </p>
        {#if diagnosticError}<p class="error-message" role="alert">
            {diagnosticError}
          </p>{/if}
        {#if expired}
          <p class="error-message" role="alert">
            The 23-hour retry window has ended. The previous report's delivery
            is unconfirmed. You can copy the report and open public GitHub
            Issues.
          </p>
        {:else if failure}
          <p class="error-message" role="alert">{failure.message}</p>
        {/if}
        {#if contextError && fallback}<p class="error-message" role="alert">
            {contextError}
          </p>{/if}
        {#if actionError}<p class="error-message" role="alert">
            {actionError}
          </p>{/if}
        {#if phase || feedback}
          <p role="status">
            {phase === "sending"
              ? "Sending your report…"
              : phase === "cancelling"
                ? "Cancelling report preparation…"
                : phase
                  ? "Preparing your report…"
                  : feedback}
          </p>
        {/if}
        {#if waitSeconds > 0 && !expired && !terminal}
          <p class="muted">Try again in {waitSeconds} seconds.</p>
        {/if}
        {#if fallback}
          <p class="muted">
            Anything posted on GitHub Issues is publicly visible.
          </p>
        {/if}
        <footer class="dialog-actions">
          {#if !terminal}
            <button type="submit" class="primary" disabled={cannotSubmit}>
              {failure?.retry === "allowed"
                ? "Retry submission"
                : "Submit report"}
            </button>
          {/if}
          {#if phase === "preparing"}
            <button type="button" onclick={cancel}>Cancel preparation</button>
          {:else if !phase}
            <button type="button" onclick={close}>Close</button>
          {/if}
          {#if fallback}
            <button type="button" onclick={copyReport} disabled={!context}
              >Copy Report</button
            >
            {#if includeLogs && diagnostics !== undefined}
              <button
                type="button"
                onclick={() => {
                  const text = diagnostics;
                  if (text !== undefined)
                    void runFallback(
                      () => reportApi.copy(text),
                      "Diagnostics copied.",
                      "Could not copy diagnostics to the clipboard.",
                    );
                }}>Copy Diagnostics</button
              >
            {/if}
            <button
              type="button"
              onclick={() =>
                runFallback(
                  reportApi.openIssues,
                  "",
                  "Could not open public GitHub Issues in your browser.",
                )}>Open Public GitHub Issues</button
            >
          {/if}
        </footer>
      </form>
    {/if}
  </Dialog>
{/if}

<style>
  fieldset {
    padding: 0;
    margin: 0;
    border: 0;
    min-inline-size: 0;
  }
  .diagnostics-toggle {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .diagnostics-toggle input {
    margin: 0;
  }
  .diagnostic-preview {
    display: block;
    max-height: 12rem;
    overflow: auto;
    resize: none;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-family: ui-monospace, SFMono-Regular, Consolas, monospace;
  }
</style>
