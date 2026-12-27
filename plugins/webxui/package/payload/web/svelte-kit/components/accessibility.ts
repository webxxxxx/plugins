/**
 * `@accessibility` 信封键（A2UI v1.0 公共字段）。
 *
 * A2UI 允许组件实例带 `@` 前缀的公共键；`@accessibility` 表达「这个节点对
 * 辅助技术是什么」，与语义 props / 样式分开：语义 props 决定长什么样，这里
 * 决定读屏怎么念。
 *
 * 我们把它映射成 ARIA 属性（web）与 native 的无障碍标签；内容受控、可校验，
 * 未知键报错，避免写成「想放什么都行」的口袋。
 */

export interface Accessibility {
  /** 读屏念的名字；对应 `aria-label`。 */
  readonly label?: string;
  /** 更长的说明；对应 `aria-description`。 */
  readonly description?: string;
  /** 语义角色；对应 `role`。 */
  readonly role?: string;
  /** 对辅助技术隐藏；对应 `aria-hidden="true"`。 */
  readonly hidden?: boolean;
}

export type AccessibilityIssueCode = "TYPE" | "STRING" | "BOOLEAN" | "UNKNOWN_KEY";

export interface AccessibilityIssue {
  readonly path: string;
  readonly code: AccessibilityIssueCode;
  readonly message: string;
}

export interface NormalizedAccessibility {
  readonly ok: boolean;
  readonly value: Readonly<Accessibility>;
  readonly issues: readonly AccessibilityIssue[];
}

export const ACCESSIBILITY_KEYS: readonly (keyof Accessibility)[] = [
  "label",
  "description",
  "role",
  "hidden",
];

/** 校验并规范化；非法键/值被丢弃，渲染侧永远拿到干净对象。 */
export function normalizeAccessibility(input: unknown): NormalizedAccessibility {
  if (input === undefined || input === null) {
    return { ok: true, value: {}, issues: [] };
  }
  if (typeof input !== "object" || Array.isArray(input)) {
    return {
      ok: false,
      value: {},
      issues: [{ path: "@accessibility", code: "TYPE", message: "@accessibility 必须是对象" }],
    };
  }

  const issues: AccessibilityIssue[] = [];
  const record = input as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (!(ACCESSIBILITY_KEYS as readonly string[]).includes(key)) {
      issues.push({
        path: `@accessibility.${key}`,
        code: "UNKNOWN_KEY",
        message: `不支持的字段 ${key}；可用：${ACCESSIBILITY_KEYS.join(", ")}`,
      });
    }
  }

  const value: Accessibility = {};
  for (const key of ["label", "description", "role"] as const) {
    const raw = record[key];
    if (raw === undefined) continue;
    if (typeof raw !== "string") {
      issues.push({
        path: `@accessibility.${key}`,
        code: "STRING",
        message: `${key} 必须是字符串`,
      });
      continue;
    }
    if (raw.trim() === "") continue;
    (value as Record<string, string>)[key] = raw;
  }

  if (record.hidden !== undefined) {
    if (typeof record.hidden !== "boolean") {
      issues.push({
        path: "@accessibility.hidden",
        code: "BOOLEAN",
        message: "hidden 必须是布尔值",
      });
    } else if (record.hidden) {
      (value as Record<string, boolean>).hidden = true;
    }
  }

  return { ok: issues.length === 0, value, issues };
}

/**
 * 折成可以摊到根元素上的 ARIA 属性；没有内容时返回空对象（Svelte 的
 * `{...attrs}` 遇到空对象不会产出属性）。
 */
export function accessibilityAttributes(input: unknown): Record<string, string> {
  const { value } = normalizeAccessibility(input);
  const attributes: Record<string, string> = {};
  if (value.label !== undefined) attributes["aria-label"] = value.label;
  if (value.description !== undefined) attributes["aria-description"] = value.description;
  if (value.role !== undefined) attributes.role = value.role;
  if (value.hidden === true) attributes["aria-hidden"] = "true";
  return attributes;
}
