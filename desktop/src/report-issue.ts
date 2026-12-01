import { Channel, invoke } from "@tauri-apps/api/core";

export const RETRY_WINDOW_MS = 23 * 60 * 60 * 1000;

interface ReportContext {
  project: string;
  appVersion: string;
  os: string;
}

export interface ReportDetails {
  summary: string;
  message: string;
  replyTo: string;
  includeLogs: boolean;
  logs?: string;
}

export type ReportPhase = "preparing" | "sending";
export interface ReportFailure {
  message: string;
  retry: "allowed" | "edit_required" | "not_allowed" | "cancelled";
  retryAfterSeconds: number;
  fallback: boolean;
}

export const reportApi = {
  context: () => invoke<ReportContext>("report_context"),
  diagnostics: () => invoke<string>("report_diagnostics"),
  submit: (
    reportId: string,
    details: ReportDetails,
    onPhase: Channel<ReportPhase>,
  ) =>
    invoke<{ ok: true; reportId: string; duplicate: boolean }>(
      "submit_issue_report",
      { report: { reportId, ...details }, onPhase },
    ),
  cancel: (channelId: number) =>
    invoke<void>("cancel_issue_report", { channelId }),
  copy: (text: string) => invoke<void>("copy_issue_text", { text }),
  openIssues: () => invoke<void>("open_issue_tracker"),
};

export function reportId(): string {
  // getRandomValues is available on custom webview schemes even when randomUUID
  // is unavailable outside a secure context.
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
  return [
    hex.slice(0, 8),
    hex.slice(8, 12),
    hex.slice(12, 16),
    hex.slice(16, 20),
    hex.slice(20),
  ].join("-");
}

export function asReportFailure(error: unknown): ReportFailure {
  if (
    error &&
    typeof error === "object" &&
    "message" in error &&
    typeof error.message === "string" &&
    "retry" in error &&
    (error.retry === "allowed" ||
      error.retry === "edit_required" ||
      error.retry === "not_allowed" ||
      error.retry === "cancelled") &&
    "retryAfterSeconds" in error &&
    typeof error.retryAfterSeconds === "number" &&
    Number.isFinite(error.retryAfterSeconds) &&
    error.retryAfterSeconds >= 0 &&
    "fallback" in error &&
    typeof error.fallback === "boolean"
  ) {
    return {
      message: error.message,
      retry: error.retry,
      retryAfterSeconds: error.retryAfterSeconds,
      fallback: error.fallback,
    };
  }
  return {
    message: "Delivery could not be confirmed. Retry the same report.",
    retry: "allowed",
    retryAfterSeconds: 0,
    fallback: false,
  };
}

export function copyableReport(
  context: ReportContext,
  id: string,
  { summary, message }: ReportDetails,
): string {
  return [
    `Project: ${context.project}`,
    `App version: ${context.appVersion}`,
    `OS: ${context.os}`,
    `Report ID: ${id}`,
    ...(summary ? [`Summary: ${summary}`] : []),
    "",
    message,
  ].join("\n");
}
