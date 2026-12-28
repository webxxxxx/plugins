/**
 * 把校验过的组件样式折成 CSS 声明（web 渲染侧）。
 *
 * 契约与校验在 `src/components/component-style.ts`：这里只做「令牌 → CSS 变量」的映射，
 * 不重复判断合法性。`styleDeclarationsOf` 接受任意输入（runtime 的 props 是
 * 原始 JSON），先规范化再映射，非法键被静默丢弃——错误由编辑器代码模式展示，
 * 渲染侧不应该因为一个坏样式白屏。
 */

import {
  isStyleTokenRef,
  normalizeComponentStyle,
  type ComponentStyle,
  type StyleColorToken,
  type StyleColorValue,
  type StyleFontSizeToken,
  type StyleNumberValue,
  type StyleFontWeight,
  type StyleShadow,
} from "./component-style";

/** 颜色令牌 → CSS 变量；`transparent` 是特殊值，不是令牌。 */
const COLOR_VALUES: Record<StyleColorToken, string> = {
  text: "var(--wx-color-text)",
  muted: "var(--wx-color-muted)",
  border: "var(--wx-color-border)",
  bg: "var(--wx-color-bg)",
  surface: "var(--wx-color-surface)",
  "surface-2": "var(--wx-color-surface-2)",
  primary: "var(--wx-color-primary)",
  "primary-strong": "var(--wx-color-primary-strong)",
  "primary-contrast": "var(--wx-color-primary-contrast)",
  success: "var(--wx-color-success)",
  "success-text": "var(--wx-color-success-text)",
  "success-soft": "var(--wx-color-success-soft)",
  "success-contrast": "var(--wx-color-success-contrast)",
  warning: "var(--wx-color-warning)",
  "warning-text": "var(--wx-color-warning-text)",
  "warning-soft": "var(--wx-color-warning-soft)",
  danger: "var(--wx-color-danger)",
  "danger-text": "var(--wx-color-danger-text)",
  "danger-soft": "var(--wx-color-danger-soft)",
  "danger-contrast": "var(--wx-color-danger-contrast)",
  info: "var(--wx-color-info)",
  "info-text": "var(--wx-color-info-text)",
  "info-soft": "var(--wx-color-info-soft)",
  transparent: "transparent",
};

/** 字号令牌 → CSS 变量。 */
const FONT_SIZE_VALUES: Record<StyleFontSizeToken, string> = {
  xs: "var(--wx-font-size-xs)",
  sm: "var(--wx-font-size-sm)",
  md: "var(--wx-font-size-md)",
  lg: "var(--wx-font-size-lg)",
  xl: "var(--wx-font-size-xl)",
  xxl: "var(--wx-font-size-xxl)",
};

const FONT_WEIGHT_VALUES: Record<StyleFontWeight, string> = {
  normal: "var(--wx-font-weight-normal)",
  medium: "var(--wx-font-weight-medium)",
  semibold: "var(--wx-font-weight-semibold)",
  bold: "var(--wx-font-weight-bold)",
};

const SHADOW_VALUES: Record<StyleShadow, string> = {
  none: "none",
  sm: "var(--wx-shadow-sm)",
  card: "var(--wx-shadow-card)",
  popover: "var(--wx-shadow-popover)",
};

/**
 * 合并多段声明：跳过空串/假值，用 `;` 连接。
 * 布局契约（`layoutStyleOf`）与样式契约（`styleDeclarationsOf`）各产出一段，
 * 组件只需 `joinDeclarations(...)`，不必关心谁为空。
 */
export function joinDeclarations(
  ...parts: readonly (string | false | null | undefined)[]
): string {
  return parts
    .filter((part): part is string => typeof part === "string" && part.length > 0)
    .join(";");
}

/**
 * 多行截断的声明串（`maxLines` 语义 prop 用）。
 *
 * 用 `-webkit-box` + `-webkit-line-clamp`：这是目前唯一跨浏览器的多行截断方案。
 * 抽成纯函数是为了可单测——happy-dom 不认这两个属性，DOM 断言只能看
 * `data-max-lines`，真正拼出来的声明在这里验证。
 */
export function lineClampDeclarations(maxLines: number | undefined): string {
  if (maxLines === undefined || !Number.isFinite(maxLines) || maxLines <= 0) return "";
  const lines = Math.trunc(maxLines);
  return `display:-webkit-box;-webkit-line-clamp:${lines};-webkit-box-orient:vertical;overflow:hidden`;
}

/** 只读查询：把单个颜色令牌换成 CSS 值（面板预览、文档示例共用）。 */
export function styleColorValue(token: StyleColorToken): string {
  return COLOR_VALUES[token];
}

/**
 * 组件样式 → 内联 CSS 声明串（`a:b;c:d`），顺序固定，便于快照与调试。
 *
 * 合并规则：
 * - `borderWidth` 有值才写边框三件套（width/style/color），颜色缺省 `--wx-color-border`；
 *   只给 `borderColor` 时写 `border-color`，不影响没有边框的元素；
 * - `lineHeight` 是倍数，直接给数字；`letterSpacing` 是 DIP，补 `px`。
 */
export function styleDeclarationsOf(input: unknown): string {
  const { style } = normalizeComponentStyle(input);
  return declarationsOf(style);
}

/**
 * token path → CSS 变量。集合的 `css` 前缀必须等于 token 前缀把点换成横线
 * （`font.size` → `font-size`），由 tokens.json 校验保证。
 */
export function styleTokenVariable(path: string): string {
  return `var(--wx-${path.replaceAll(".", "-")})`;
}

function declarationsOf(style: Readonly<ComponentStyle>): string {
  const declarations: string[] = [];

  if (style.color !== undefined) declarations.push(`color:${colorValue(style.color)}`);
  if (style.background !== undefined) {
    declarations.push(`background:${colorValue(style.background)}`);
  }

  // 用长属性而不是 `border` 简写：简写里带 `var()` 时 CSSOM 会拆成互不一致的
  // 长属性（happy-dom 甚至把 var 塞进 border-width），长属性三件套最稳。
  if (style.borderWidth !== undefined) {
    declarations.push(`border-width:${lengthValue(style.borderWidth)}`);
    declarations.push("border-style:solid");
    const color =
      style.borderColor === undefined ? COLOR_VALUES.border : colorValue(style.borderColor);
    declarations.push(`border-color:${color}`);
  } else if (style.borderColor !== undefined) {
    declarations.push(`border-color:${colorValue(style.borderColor)}`);
  }

  if (style.borderRadius !== undefined) {
    declarations.push(`border-radius:${lengthValue(style.borderRadius)}`);
  }

  if (style.fontSize !== undefined) {
    const size = isStyleTokenRef(style.fontSize)
      ? styleTokenVariable(style.fontSize.$token)
      : typeof style.fontSize === "number"
        ? `${trim(style.fontSize)}px`
        : FONT_SIZE_VALUES[style.fontSize];
    declarations.push(`font-size:${size}`);
  }

  if (style.fontWeight !== undefined) {
    declarations.push(
      `font-weight:${isStyleTokenRef(style.fontWeight)
        ? styleTokenVariable(style.fontWeight.$token)
        : FONT_WEIGHT_VALUES[style.fontWeight]}`,
    );
  }

  if (style.lineHeight !== undefined) {
    declarations.push(`line-height:${numberValue(style.lineHeight)}`);
  }
  if (style.letterSpacing !== undefined) {
    declarations.push(`letter-spacing:${unitValue(style.letterSpacing, "px")}`);
  }

  if (style.textAlign !== undefined) {
    // start/end 交给 CSS 的书写方向，web 侧用 left/right 等价映射。
    const align = style.textAlign === "start" ? "left" : style.textAlign === "end" ? "right" : "center";
    declarations.push(`text-align:${align}`);
  }

  if (style.opacity !== undefined) {
    declarations.push(`opacity:${numberValue(style.opacity)}`);
  }

  if (style.shadow !== undefined) {
    declarations.push(
      `box-shadow:${isStyleTokenRef(style.shadow)
        ? styleTokenVariable(style.shadow.$token)
        : SHADOW_VALUES[style.shadow]}`,
    );
  }

  return declarations.join(";");
}

function colorValue(color: StyleColorValue): string {
  if (isStyleTokenRef(color)) return styleTokenVariable(color.$token);
  return color.startsWith("#") ? color : COLOR_VALUES[color as StyleColorToken] ?? color;
}

function lengthValue(value: StyleNumberValue): string {
  return isStyleTokenRef(value) ? styleTokenVariable(value.$token) : `${trim(value)}px`;
}

function numberValue(value: StyleNumberValue): string {
  return isStyleTokenRef(value) ? styleTokenVariable(value.$token) : trim(value);
}

function unitValue(value: StyleNumberValue, unit: string): string {
  return isStyleTokenRef(value) ? styleTokenVariable(value.$token) : `${trim(value)}${unit}`;
}

function trim(value: number): string {
  return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(3)));
}
