import { getContext, setContext } from "svelte";
import type { PanelDescriptor, PanelProvidersService } from "../../service/panel-providers";

export interface PanelHostContext {
  get active(): PanelDescriptor | undefined;
  get panels(): readonly PanelDescriptor[];
  get contextValue(): unknown;
  get providers(): PanelProvidersService | undefined;
  open(panel: PanelDescriptor): void;
  close(): void;
}

const PANEL_HOST_CONTEXT = Symbol("webxui-panel-host-context");

export function setPanelHostContext(context: PanelHostContext): void {
  try {
    setContext(PANEL_HOST_CONTEXT, context);
  } catch {
    // AOT SSR 的运行时上下文不可用时忽略；PanelHost/PanelDock 在 SSR 渲染空状态。
  }
}

export function getPanelHostContext(): PanelHostContext | undefined {
  try {
    return getContext<PanelHostContext | undefined>(PANEL_HOST_CONTEXT);
  } catch {
    return undefined;
  }
}
