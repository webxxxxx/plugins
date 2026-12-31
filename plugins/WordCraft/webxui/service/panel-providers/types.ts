import { PANEL_PLACEMENTS, type PanelEnvelope, type PanelPlacement } from "./protocol";
import { isRecord } from "../../shared/json";

export interface PanelDescriptor {
  readonly providerId: string;
  readonly id: string;
  readonly pluginId: string;
  readonly entry: string;
  readonly title: string;
  readonly description?: string;
  readonly placement: PanelPlacement;
  readonly icon?: string;
  readonly permissions?: readonly string[];
}

export interface PanelMessageContext {
  readonly panel: PanelDescriptor;
  readonly providerId: string;
}

export interface PanelProvider {
  /** 面板提供方 id；与 descriptor.providerId 一致，也用作面板身份命名空间。 */
  readonly id: string;
  /** 可选别名，兼容返回 active panel 的 provider。 */
  active?(): PanelDescriptor | undefined;
  getActive?(): PanelDescriptor | undefined;
  subscribe?(listener: () => void): () => void;
  /** provider-specific 消息由 provider 自己校验 schema/权限。 */
  onMessage?(
    message: PanelEnvelope,
    context: PanelMessageContext,
  ): void | Promise<void>;
}

export interface PanelProvidersService {
  register(provider: PanelProvider): () => void;
  list(): readonly PanelProvider[];
  active(): readonly PanelDescriptor[];
  activeForPlacement(placement: PanelPlacement): readonly PanelDescriptor[];
  resolve(providerId: string): PanelProvider | undefined;
  subscribe(listener: () => void): () => void;
  dispose(): void;
}

export function panelKeyOf(panel: Pick<PanelDescriptor, "providerId" | "id">): string {
  return `${panel.providerId}:${panel.id}`;
}

/** 校验并归一化 provider 返回的 active panel 描述符。 */
export function validatePanelDescriptor(raw: unknown, providerId: string): PanelDescriptor {
  const value = isRecord(raw) ? raw : {};
  const rawProviderId = value["providerId"];
  if (
    rawProviderId !== undefined &&
    (typeof rawProviderId !== "string" || rawProviderId !== providerId)
  ) {
    throw new Error(`panel.providerId 必须是 ${providerId}`);
  }
  const id = requiredText(value["id"], "panel.id");
  const pluginId = requiredText(value["pluginId"], "panel.pluginId");
  const entry = requiredText(value["entry"], "panel.entry");
  const title = requiredText(value["title"], "panel.title");
  if (entry.startsWith("/") || /^[a-z][a-z0-9+.-]*:/i.test(entry) || /[\u0000-\u001f\u007f\\]/.test(entry)) {
    throw new Error("panel.entry 必须是插件 web 根下的相对路径");
  }
  if (entry.split("/").some((segment) => segment === "..")) {
    throw new Error("panel.entry 不能逃出插件 web 根");
  }
  const placement = value["placement"];
  if (typeof placement !== "string" || !PANEL_PLACEMENTS.includes(placement as PanelPlacement)) {
    throw new Error(`panel.placement 不合法：${String(placement)}`);
  }
  const permissions = value["permissions"];
  if (
    permissions !== undefined &&
    (!Array.isArray(permissions) || permissions.some((item) => typeof item !== "string"))
  ) {
    throw new Error("panel.permissions 必须是字符串数组");
  }
  const description = value["description"];
  if (description !== undefined && typeof description !== "string") {
    throw new Error("panel.description 必须是字符串");
  }
  const icon = value["icon"];
  if (icon !== undefined && typeof icon !== "string") {
    throw new Error("panel.icon 必须是字符串");
  }
  return {
    providerId,
    id,
    pluginId,
    entry,
    title,
    placement: placement as PanelPlacement,
    ...(description === undefined ? {} : { description }),
    ...(icon === undefined ? {} : { icon }),
    ...(permissions === undefined ? {} : { permissions: permissions as readonly string[] }),
  };
}

function requiredText(value: unknown, field: string): string {
  if (typeof value !== "string" || value.trim() === "") {
    throw new Error(`${field} 必须是非空字符串`);
  }
  return value.trim();
}
