import type { LifecycleEvent } from "../host/lifecycle";
import type { CapabilityRuntime } from "./capability/types";
import type { HostService } from "./host";

export interface ServiceMap {
  readonly host: HostService;
  readonly capability: CapabilityRuntime;
}

export interface EventMap {
  readonly lifecycle: LifecycleEvent;
}

export type ServiceScopeErrorHandler = (error: unknown) => void;
export type Cleanup = () => void | Promise<void>;

export type ServiceScopeErrorCode =
  | "SERVICE_NOT_FOUND"
  | "SERVICE_ALREADY_PROVIDED"
  | "SCOPE_DISPOSED";

export class ServiceScopeError extends Error {
  readonly code: ServiceScopeErrorCode;

  constructor(code: ServiceScopeErrorCode, message: string) {
    super(message);
    this.name = "ServiceScopeError";
    this.code = code;
  }
}

export interface ServiceScopeOptions {
  readonly onError?: ServiceScopeErrorHandler;
}

export interface ServiceScopeForkOptions {
  readonly onError?: ServiceScopeErrorHandler;
}

type ResolvedService<Services extends object, Name extends string> = Name extends keyof Services
  ? Services[Name]
  : unknown;
type ResolvedEvent<Events extends object, Name extends string> = Name extends keyof Events
  ? Events[Name]
  : unknown;

export interface ServiceScope<
  Services extends object = ServiceMap,
  Events extends object = EventMap,
> {
  readonly parent: ServiceScope<Services, Events> | undefined;
  readonly disposed: boolean;

  provide<Name extends string>(
    name: Name,
    service: ResolvedService<Services, Name>,
  ): void;
  require<Name extends string>(name: Name): ResolvedService<Services, Name>;
  get<Name extends string>(name: Name): ResolvedService<Services, Name> | undefined;

  effect(setup: () => Cleanup | void): void;

  on<Name extends string>(
    name: Name,
    listener: (payload: ResolvedEvent<Events, Name>) => void,
  ): () => void;
  emit<Name extends string>(name: Name, payload: ResolvedEvent<Events, Name>): void;

  fork(options?: ServiceScopeForkOptions): ServiceScope<Services, Events>;
  dispose(): Promise<void>;
}

export function createServiceScope<
  Services extends object = ServiceMap,
  Events extends object = EventMap,
>(options: ServiceScopeOptions = {}): ServiceScope<Services, Events> {
  return new ServiceScopeImpl<Services, Events>(options, undefined, new Map(), undefined);
}

type ScopeState = "active" | "disposing" | "disposed";

interface ListenerRegistration {
  readonly listener: (payload: unknown) => void;
  readonly report: (error: unknown, errors: unknown[]) => void;
}

interface ListenerRecord {
  readonly event: string;
  readonly registration: ListenerRegistration;
}

type RootBus = Map<string, Set<ListenerRegistration>>;

class ServiceScopeImpl<Services extends object, Events extends object>
  implements ServiceScope<Services, Events>
{
  readonly parent: ServiceScope<Services, Events> | undefined;
  private readonly bus: RootBus;
  private readonly localServices = new Map<string, unknown>();
  private readonly children = new Set<ServiceScopeImpl<Services, Events>>();
  private readonly cleanups: Cleanup[] = [];
  private readonly listeners = new Set<ListenerRecord>();
  private readonly errorHandler: ServiceScopeErrorHandler | undefined;
  private state: ScopeState = "active";
  private disposePromise: Promise<void> | undefined;

  constructor(
    options: ServiceScopeOptions,
    parent: ServiceScopeImpl<Services, Events> | undefined,
    bus: RootBus,
    inheritedErrorHandler: ServiceScopeErrorHandler | undefined,
  ) {
    this.parent = parent;
    this.bus = bus;
    this.errorHandler = options.onError ?? inheritedErrorHandler;
  }

  get disposed(): boolean {
    return this.state === "disposed";
  }

  provide<Name extends string>(
    name: Name,
    service: ResolvedService<Services, Name>,
  ): void {
    this.assertActive("provide");
    if (this.localServices.has(name)) {
      this.fail(new ServiceScopeError("SERVICE_ALREADY_PROVIDED", `同一作用域重复提供服务：${name}`));
    }
    this.localServices.set(name, service);
  }

  require<Name extends string>(name: Name): ResolvedService<Services, Name> {
    this.assertUsable("require");
    const service = this.lookup(name);
    if (service === undefined) {
      this.fail(new ServiceScopeError("SERVICE_NOT_FOUND", `未提供服务：${name}`));
    }
    return service as ResolvedService<Services, Name>;
  }

  get<Name extends string>(name: Name): ResolvedService<Services, Name> | undefined {
    this.assertUsable("get");
    return this.lookup(name) as ResolvedService<Services, Name> | undefined;
  }

  effect(setup: () => Cleanup | void): void {
    this.assertActive("effect");
    let cleanup: Cleanup | void;
    try {
      cleanup = setup();
    } catch (error) {
      if (this.errorHandler !== undefined) {
        this.notify(error);
        return;
      }
      throw error;
    }
    if (typeof cleanup === "function") this.cleanups.push(cleanup);
  }

  on<Name extends string>(
    name: Name,
    listener: (payload: ResolvedEvent<Events, Name>) => void,
  ): () => void {
    this.assertActive("on");
    const registration: ListenerRegistration = {
      listener: (payload) => listener(payload as ResolvedEvent<Events, Name>),
      report: (error, errors) => this.collect(error, errors),
    };
    const event = name as string;
    let entries = this.bus.get(event);
    if (entries === undefined) {
      entries = new Set<ListenerRegistration>();
      this.bus.set(event, entries);
    }
    entries.add(registration);
    const record: ListenerRecord = { event, registration };
    this.listeners.add(record);
    return () => {
      if (!this.listeners.delete(record)) return;
      const current = this.bus.get(event);
      if (current === undefined) return;
      current.delete(registration);
      if (current.size === 0) this.bus.delete(event);
    };
  }

  emit<Name extends string>(name: Name, payload: ResolvedEvent<Events, Name>): void {
    this.assertUsable("emit");
    const entries = this.bus.get(name as string);
    if (entries === undefined) return;
    const errors: unknown[] = [];
    for (const registration of [...entries]) {
      if (!entries.has(registration)) continue;
      try {
        registration.listener(payload);
      } catch (error) {
        registration.report(error, errors);
      }
    }
    if (errors.length > 0) {
      throw new AggregateError(errors, "事件监听器执行失败");
    }
  }

  fork(options: ServiceScopeForkOptions = {}): ServiceScope<Services, Events> {
    this.assertActive("fork");
    const child = new ServiceScopeImpl<Services, Events>(
      options,
      this,
      this.bus,
      this.errorHandler,
    );
    this.children.add(child);
    return child;
  }

  dispose(): Promise<void> {
    if (this.disposePromise !== undefined) return this.disposePromise;
    this.state = "disposing";
    this.disposePromise = this.doDispose();
    return this.disposePromise;
  }

  private async doDispose(): Promise<void> {
    const errors: unknown[] = [];
    this.removeListeners();
    const children = [...this.children].reverse();
    for (const child of children) {
      try {
        await child.dispose();
      } catch (error) {
        this.collect(error, errors);
      }
    }
    for (const cleanup of this.cleanups.splice(0).reverse()) {
      try {
        await cleanup();
      } catch (error) {
        this.collect(error, errors);
      }
    }
    this.localServices.clear();
    this.children.clear();
    if (this.parent instanceof ServiceScopeImpl) {
      this.parent.children.delete(this);
    }
    this.state = "disposed";
    if (errors.length > 0) {
      throw new AggregateError(errors, "作用域销毁时出现错误");
    }
  }

  private lookup(name: string): unknown {
    if (this.localServices.has(name)) return this.localServices.get(name);
    return (this.parent as ServiceScopeImpl<Services, Events> | undefined)?.lookup(name);
  }

  private removeListeners(): void {
    for (const record of this.listeners) {
      const entries = this.bus.get(record.event);
      if (entries === undefined) continue;
      entries.delete(record.registration);
      if (entries.size === 0) this.bus.delete(record.event);
    }
    this.listeners.clear();
  }

  private assertActive(action: string): void {
    if (this.state === "active") return;
    this.fail(new ServiceScopeError("SCOPE_DISPOSED", `作用域已不可用，无法执行 ${action}`));
  }

  private assertUsable(action: string): void {
    if (this.state === "disposed") {
      this.fail(new ServiceScopeError("SCOPE_DISPOSED", `作用域已销毁，无法执行 ${action}`));
    }
  }

  private fail(error: ServiceScopeError): never {
    this.notify(error);
    throw error;
  }

  private notify(error: unknown): void {
    if (this.errorHandler === undefined) return;
    try {
      this.errorHandler(error);
    } catch {
      // 保留原始错误，onError 自身的失败不覆盖它。
    }
  }

  private collect(error: unknown, errors: unknown[]): void {
    if (this.errorHandler === undefined) {
      errors.push(error);
      return;
    }
    try {
      this.errorHandler(error);
    } catch (handlerError) {
      errors.push(handlerError);
    }
  }
}
