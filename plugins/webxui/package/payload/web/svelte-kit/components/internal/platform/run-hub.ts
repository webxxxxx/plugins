/**
 * 宿主动作桥与工作流运行订阅者之间的起跑通知通道（兼容旧的 run 恢复路径）。
 *
 * 生成的入口表单仍然是普通 WebXUI Button，action 为固定宿主函数 `flow.start`；
 * 桥成功后把 `{flow, version, runId}` 发到这里，对应工作流的运行面板据此开始
 * 读取起跑文档快照并订阅 SSE。挂在 globalThis 上，AOT 岛/编辑器预览即使各自
 * 打了一份 runtime bundle 也能收到同一条通知。
 */
import type { RunStartedNotice } from "./run-types";

type StartListener = (notice: RunStartedNotice) => void;

interface RunHub {
  readonly listeners: Map<string, Set<StartListener>>;
}

const HUB_KEY = Symbol.for("webxui.run-hub");

function hub(): RunHub {
  const scope = globalThis as unknown as Record<symbol, RunHub | undefined>;
  let current = scope[HUB_KEY];
  if (current === undefined) {
    current = { listeners: new Map() };
    scope[HUB_KEY] = current;
  }
  return current;
}

export function publishRunStarted(notice: RunStartedNotice): void {
  const flow = notice.flow.trim();
  if (flow === "" || notice.runId.trim() === "") return;
  const payload: RunStartedNotice = { ...notice, flow };
  for (const listener of [...(hub().listeners.get(flow) ?? [])]) {
    try {
      listener(payload);
    } catch {
      /* 单个组件监听失败不能影响起跑结果上报 */
    }
  }
}

/** 订阅某个 flow 的起跑通知；返回取消订阅函数。 */
export function subscribeRunStarted(flow: string, listener: StartListener): () => void {
  const key = flow.trim();
  if (key === "") return () => {};
  const map = hub().listeners;
  const set = map.get(key) ?? new Set<StartListener>();
  set.add(listener);
  map.set(key, set);
  return () => {
    const current = map.get(key);
    if (current === undefined) return;
    current.delete(listener);
    if (current.size === 0) map.delete(key);
  };
}
