import type {
  CompletionProvider,
  CompletionProvidersService,
  CompletionSession,
} from "./types";
import type { ServiceScope } from "../service-scope";

declare module "../service-scope" {
  interface ServiceMap {
    readonly completionProviders: CompletionProvidersService;
  }
}

export class CompletionRegistry implements CompletionProvidersService {
  private readonly providers: CompletionProvider[] = [];
  private readonly ids = new Set<string>();
  private readonly listeners = new Set<() => void>();
  private disposed = false;

  register(provider: CompletionProvider): () => void {
    if (this.disposed) throw new Error("completionProviders 服务已销毁，不能继续注册 provider");
    if (typeof provider.id !== "string" || provider.id.trim() === "") {
      throw new Error("completion provider 必须提供非空 id");
    }
    if (this.ids.has(provider.id)) {
      throw new Error(`completion provider id 冲突：${provider.id}`);
    }
    this.ids.add(provider.id);
    this.providers.push(provider);
    this.notify();
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.ids.delete(provider.id);
      const index = this.providers.indexOf(provider);
      if (index >= 0) this.providers.splice(index, 1);
      this.notify();
    };
  }

  list(): readonly CompletionProvider[] {
    return [...this.providers];
  }

  find(text: string, caret: number): CompletionSession | undefined {
    const end = Math.max(0, Math.min(text.length, caret));
    const start = tokenStart(text, end);
    const trigger = text.charAt(start);
    if (trigger === "" || !this.providers.some((provider) => provider.triggers.includes(trigger))) {
      return undefined;
    }
    const query = text.slice(start + 1, end);
    for (const provider of this.providers) {
      if (!provider.triggers.includes(trigger)) continue;
      let candidates: ReturnType<CompletionProvider["candidates"]> = [];
      try {
        candidates = provider.candidates({ text, caret: end, trigger, query });
      } catch {
        candidates = [];
      }
      if (candidates.length > 0) {
        return { providerId: provider.id, trigger, query, start, end, candidates };
      }
    }
    return undefined;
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
    this.providers.length = 0;
    this.ids.clear();
    this.listeners.clear();
  }

  private notify(): void {
    for (const listener of [...this.listeners]) {
      try {
        listener();
      } catch {
        // 通知失败不能阻断其它订阅者。
      }
    }
  }
}

function tokenStart(text: string, end: number): number {
  let start = end;
  while (start > 0 && !/\s/.test(text.charAt(start - 1))) start -= 1;
  return start;
}

export function createCompletionProvidersService(): CompletionProvidersService {
  return new CompletionRegistry();
}

export function provideCompletionProviders(
  scope: ServiceScope,
  service: CompletionProvidersService = createCompletionProvidersService(),
): CompletionProvidersService {
  scope.provide("completionProviders", service);
  return service;
}

export function installCompletionProviders(scope: ServiceScope): CompletionProvidersService {
  const service = provideCompletionProviders(scope);
  scope.effect(() => () => service.dispose());
  return service;
}
