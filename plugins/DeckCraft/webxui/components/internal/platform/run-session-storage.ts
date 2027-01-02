/** run 会话的 sessionStorage 读写：记住最近 runId，供刷新页面恢复运行态。 */
import { isRecord } from "../../../shared/json";

export interface RunStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const STORAGE_PREFIX = "webxui.flow-run.v1:";

export function runStorageKey(flow: string): string {
  return `${STORAGE_PREFIX}${flow}`;
}

function defaultStorage(): RunStorage | null {
  try {
    if (typeof sessionStorage === "undefined") return null;
    return sessionStorage;
  } catch {
    return null;
  }
}

export function resolveStorage(option: RunStorage | null | undefined): RunStorage | null {
  return option === undefined ? defaultStorage() : option;
}

export function savedRun(storage: RunStorage | null, flow: string): string | null {
  if (storage === null) return null;
  try {
    const raw = storage.getItem(runStorageKey(flow));
    if (raw === null) return null;
    const parsed: unknown = JSON.parse(raw);
    return isRecord(parsed) && typeof parsed["runId"] === "string" && parsed["runId"] !== ""
      ? parsed["runId"]
      : null;
  } catch {
    return null;
  }
}

export function rememberRun(storage: RunStorage | null, flow: string, runId: string): void {
  if (storage === null) return;
  try {
    storage.setItem(runStorageKey(flow), JSON.stringify({ runId }));
  } catch {
    /* 隐私模式/配额不足不能影响运行 */
  }
}

export function forgetRun(storage: RunStorage | null, flow: string): void {
  if (storage === null) return;
  try {
    storage.removeItem(runStorageKey(flow));
  } catch {
    /* ignore */
  }
}
