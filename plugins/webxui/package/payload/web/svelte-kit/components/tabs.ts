/**
 * `tabs` 配置的归一化、当前选中下标与键盘导航：AOT/组件、运行时适配器共用
 * 同一套 key/禁用/关闭规则，避免两处各写一遍后行为漂移。
 */
import { nextEnabledIndex } from "./roving";

export interface TabItem {
  readonly label: string;
  /** 标签的唯一键：优先取 `key`/`value`，缺省用下标字符串。 */
  readonly key: string;
  /** 可选的 Lucide 图标名；有自定义 header 插槽时不渲染。 */
  readonly icon: string | undefined;
  /** 是否声明了自定义页签标题组件（header 为组件 id）。 */
  readonly header: boolean;
  readonly disabled: boolean;
  readonly closable: boolean;
}

export function normalizeTabs(input: unknown, globalClosable = false): TabItem[] {
  if (!Array.isArray(input)) return [];
  return input.flatMap((entry, index) => {
    if (typeof entry === "string") {
      return [
        {
          label: entry,
          key: String(index),
          icon: undefined,
          header: false,
          disabled: false,
          closable: globalClosable,
        },
      ];
    }
    if (typeof entry !== "object" || entry === null) return [];
    const record = entry as Record<string, unknown>;
    // `title` 是 svelte-a2ui tabs slot 的线上字段，`label` 是 WebxUI 文档字段。
    const label = record.label ?? record.title;
    const rawKey = record.key ?? record.value;
    return [
      {
        label: typeof label === "string" ? label : "标签",
        key: typeof rawKey === "string" && rawKey !== "" ? rawKey : String(index),
        icon:
          typeof record.icon === "string" && record.icon.trim() !== ""
            ? record.icon.trim()
            : undefined,
        header: typeof record.header === "string" && record.header.trim() !== "",
        disabled: record.disabled === true,
        // 单项显式 closable:false 可以关掉全局 closable。
        closable: typeof record.closable === "boolean" ? record.closable : globalClosable,
      },
    ];
  });
}

/**
 * 当前应展示的标签下标：activeKey 命中且未禁用时优先，否则按下标回退；
 * 回退项禁用时退到第一个可用项。空集合返回 0。
 */
export function activeTabIndex(
  items: readonly TabItem[],
  activeKey: string,
  selected: number,
): number {
  if (items.length === 0) return 0;
  if (activeKey !== "") {
    const matched = items.findIndex((item) => item.key === activeKey);
    if (matched >= 0 && !items[matched]!.disabled) return matched;
  }
  const fallback = Math.min(Math.max(0, Math.trunc(selected)), items.length - 1);
  if (!items[fallback]!.disabled) return fallback;
  const firstEnabled = items.findIndex((item) => !item.disabled);
  return firstEnabled >= 0 ? firstEnabled : fallback;
}

/** 键盘导航的目标下标；没有可用标签时返回 undefined。 */
export function nextTabIndex(
  items: readonly TabItem[],
  current: number,
  key: string,
): number | undefined {
  const enabled = items.flatMap((item, index) => (item.disabled ? [] : [index]));
  return enabled.length === 0 ? undefined : nextEnabledIndex(enabled, current, key);
}
