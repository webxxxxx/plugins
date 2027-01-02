import { accessibilityAttributes } from "./accessibility";

/**
 * 控件类组件（TextField/NumberField）的 @accessibility 拆分：
 * `aria-label`/`aria-description` 属于真正的 input，`role`/`aria-hidden`
 * 属于外层容器。两份类型相同，抽出来避免再各写一遍。
 */
export interface ControlAccessibility {
  readonly field: Record<string, string>;
  readonly input: Record<string, string>;
}

export function splitControlAccessibility(a11y: unknown): ControlAccessibility {
  const attrs = accessibilityAttributes(a11y);
  const field: Record<string, string> = {};
  const input: Record<string, string> = {};
  for (const [key, value] of Object.entries(attrs)) {
    if (key === "aria-label" || key === "aria-description") input[key] = value;
    else field[key] = value;
  }
  return { field, input };
}
