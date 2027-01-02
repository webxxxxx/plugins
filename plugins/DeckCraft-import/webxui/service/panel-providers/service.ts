import type { PanelDescriptor, PanelProvider, PanelProvidersService } from "./types";
import { panelKeyOf, validatePanelDescriptor } from "./types";
import type { PanelPlacement } from "./protocol";
import type { ServiceScope } from "../service-scope";

declare module "../service-scope" {
  interface ServiceMap {
    readonly panelProviders: PanelProvidersService;
  }
}

class PanelProvidersServiceImpl implements PanelProvidersService {
  private readonly providers = new Map<string, PanelProvider>();
  private readonly unsubscriptions = new Map<string, () => void>();
  private readonly listeners = new Set<() => void>();
  private disposed = false;

  register(provider: PanelProvider): () => void {
    if (this.disposed) throw new Error("panelProviders 服务已销毁，不能继续注册 provider");
    if (typeof provider.id !== "string" || provider.id.trim() === "") {
      throw new Error("panel provider 必须提供非空 id");
    }
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(provider.id)) {
      throw new Error(`panel provider id 不合法：${provider.id}`);
    }
    if (this.providers.has(provider.id)) {
      throw new Error(`panel provider id 冲突：${provider.id}`);
    }
    if (provider.active === undefined && provider.getActive === undefined) {
      throw new Error("panel provider 必须提供 active() 或 getActive()");
    }
    const current = provider.active?.() ?? provider.getActive?.();
    if (current !== undefined && current !== null) {
      validatePanelDescriptor(current, provider.id);
    }
    this.providers.set(provider.id, provider);
    if (provider.subscribe !== undefined) {
      this.unsubscriptions.set(provider.id, provider.subscribe(() => this.notify()));
    }
    this.notify();
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.unsubscriptions.get(provider.id)?.();
      this.unsubscriptions.delete(provider.id);
      this.providers.delete(provider.id);
      this.notify();
    };
  }

  list(): readonly PanelProvider[] {
    return [...this.providers.values()];
  }

  active(): readonly PanelDescriptor[] {
    const panels: PanelDescriptor[] = [];
    for (const provider of this.providers.values()) {
      const raw = provider.active?.() ?? provider.getActive?.();
      if (raw === undefined || raw === null) continue;
      panels.push(validatePanelDescriptor(raw, provider.id));
    }
    return panels;
  }

  activeForPlacement(placement: PanelPlacement): readonly PanelDescriptor[] {
    return this.active().filter((panel) => panel.placement === placement);
  }

  resolve(providerId: string): PanelProvider | undefined {
    return this.providers.get(providerId);
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const unsubscribe of this.unsubscriptions.values()) unsubscribe();
    this.unsubscriptions.clear();
    this.providers.clear();
    this.listeners.clear();
  }

  private notify(): void {
    for (const listener of [...this.listeners]) {
      try {
        listener();
      } catch {
        // 通知失败不能阻断其他订阅者。
      }
    }
  }
}

export function createPanelProvidersService(): PanelProvidersService {
  return new PanelProvidersServiceImpl();
}

export function providePanelProviders(
  scope: ServiceScope,
  service: PanelProvidersService = createPanelProvidersService(),
): PanelProvidersService {
  scope.provide("panelProviders", service);
  return service;
}

export function installPanelProviders(scope: ServiceScope): PanelProvidersService {
  const service = providePanelProviders(scope);
  scope.effect(() => () => service.dispose());
  return service;
}

export { panelKeyOf, validatePanelDescriptor };
