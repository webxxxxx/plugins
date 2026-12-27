/**
 * 组件样式契约（受控子集）。
 *
 * 为什么不给自由 CSS：A2UI 的 catalog 契约要求「渲染器用本平台控件原生实现，
 * 不传 HTML/CSS/脚本」（a2ui.org/concepts/catalogs）。一旦允许 CSS 字符串，
 * native 端就永远要带一个 CSS 解析器 + 兼容层。这里给一个**闭合键集**，
 * 值只能是主题令牌、DIP 数字或十六进制颜色——web 直出 CSS 变量，native 映射
 * 到 MaterialTheme / ThemeData（见 `docs/research/2026-12-10-component-props-style-code-mode.md`）。
 *
 * 校验是纯函数、与渲染无关：AOT 编译、编辑器「代码模式」、runtime 共用同一份
 * 结果，未知键报错而不是像 CSS 那样静默忽略。
 *
 * 不做的事：
 * - 没有 `margin`（布局契约 ADR-0003：间距归容器的 gap/padding）；
 * - 没有 `position`/`display`/`transform`/`z-index`——布局语义属于组件类型；
 * - 不接受任意 CSS 属性名。
 */

/** 颜色令牌：与 `design/tokens.json` 的 colors 对齐（`transparent` 是特殊值）。 */
export const STYLE_COLOR_TOKENS = [
  "text",
  "muted",
  "border",
  "bg",
  "surface",
  "surface-2",
  "primary",
  "primary-strong",
  "primary-contrast",
  "success",
  "success-text",
  "success-soft",
  "success-contrast",
  "warning",
  "warning-text",
  "warning-soft",
  "danger",
  "danger-text",
  "danger-soft",
  "danger-contrast",
  "info",
  "info-text",
  "info-soft",
  "transparent",
] as const;

export type StyleColorToken = (typeof STYLE_COLOR_TOKENS)[number];

/** 字号令牌：与 `design/tokens.json` 的 font.size 对齐。 */
export const STYLE_FONT_SIZE_TOKENS = ["xs", "sm", "md", "lg", "xl", "xxl"] as const;

export type StyleFontSizeToken = (typeof STYLE_FONT_SIZE_TOKENS)[number];

/** 字重令牌：与 `design/tokens.json` 的 font.weight 对齐。 */
export const STYLE_FONT_WEIGHTS = ["normal", "medium", "semibold", "bold"] as const;

export type StyleFontWeight = (typeof STYLE_FONT_WEIGHTS)[number];

/** 阴影令牌：与 `design/tokens.json` 的 shadow 对齐（`none` 表示去掉阴影）。 */
export const STYLE_SHADOWS = ["none", "sm", "card", "popover"] as const;

export type StyleShadow = (typeof STYLE_SHADOWS)[number];

/**
 * 变量引用：样式值可以指向项目文件里的一个 token（例如 `color.primary`）。
 *
 * 引用只存路径，不存解析后的值；切换主题只改 `data-theme`，snapshot 不变。
 * 渲染侧把它编译成 `var(--wx-color-primary)`，AOT 产物仍然无 runtime。
 */
export interface StyleTokenRef {
  readonly $token: string;
}

export type StyleColorValue = StyleColorToken | string | StyleTokenRef;
export type StyleFontSizeValue = StyleFontSizeToken | number | StyleTokenRef;
export type StyleFontWeightValue = StyleFontWeight | StyleTokenRef;
export type StyleShadowValue = StyleShadow | StyleTokenRef;
export type StyleNumberValue = number | StyleTokenRef;

export const STYLE_TEXT_ALIGNS = ["start", "center", "end"] as const;

export type StyleTextAlign = (typeof STYLE_TEXT_ALIGNS)[number];

/** 一个组件实例可以带的样式；所有键都是可选的。 */
export interface ComponentStyle {
  color?: StyleColorValue;
  background?: StyleColorValue;
  borderColor?: StyleColorValue;
  /** 边框宽度（DIP）；不给宽度时 `borderColor` 只影响已有边框。 */
  borderWidth?: StyleNumberValue;
  /** 圆角（DIP）。 */
  borderRadius?: StyleNumberValue;
  /** 字号：令牌、DIP 或变量引用。 */
  fontSize?: StyleFontSizeValue;
  fontWeight?: StyleFontWeightValue;
  /** 行高倍数（1.5 = 1.5× 字号）。 */
  lineHeight?: StyleNumberValue;
  /** 字间距（DIP），可为负。 */
  letterSpacing?: StyleNumberValue;
  textAlign?: StyleTextAlign;
  /** 0..1。 */
  opacity?: StyleNumberValue;
  shadow?: StyleShadowValue;
}

export type StyleIssueCode =
  | "STYLE_TYPE"
  | "UNKNOWN_KEY"
  | "COLOR"
  | "NUMBER"
  | "RANGE"
  | "ENUM"
  | "TOKEN";

export interface StyleIssue {
  /** 出问题的键，例如 `style.color`。 */
  readonly path: string;
  readonly code: StyleIssueCode;
  readonly message: string;
}

export interface NormalizedStyle {
  /** 没有任何 issue 时为 true。 */
  readonly ok: boolean;
  /** 只包含合法键；非法键被丢弃，渲染侧永远拿到干净对象。 */
  readonly style: Readonly<ComponentStyle>;
  readonly issues: readonly StyleIssue[];
}

/** 契约键顺序固定：文档、面板、测试都按这个顺序展示。 */
export const STYLE_KEYS: readonly (keyof ComponentStyle)[] = [
  "color",
  "background",
  "borderColor",
  "borderWidth",
  "borderRadius",
  "fontSize",
  "fontWeight",
  "lineHeight",
  "letterSpacing",
  "textAlign",
  "opacity",
  "shadow",
];

const HEX_COLOR_RE = /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const STYLE_TOKEN_RE = /^[a-z][a-z0-9-]*(?:\.[a-z0-9-]+)+$/;

/** 形状判断：只认 `{ "$token": "..." }`，额外键不算 token 引用。 */
export function isStyleTokenRef(value: unknown): value is StyleTokenRef {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  if (Object.keys(value).length !== 1) return false;
  return typeof (value as { $token?: unknown }).$token === "string";
}

/**
 * 校验并规范化一个 `style` 对象。
 *
 * - 非对象（数组/null/字符串…）→ `STYLE_TYPE`，返回空样式；
 * - 未知键 → `UNKNOWN_KEY`（不静默忽略：代码模式要能指出写错了哪个键）；
 * - 非法值 → 对应 code，该键被丢弃，其余合法键保留；
 * - 十六进制颜色统一小写，方便比较与快照。
 */
export function normalizeComponentStyle(input: unknown): NormalizedStyle {
  if (input === undefined || input === null) {
    return { ok: true, style: {}, issues: [] };
  }
  if (typeof input !== "object" || Array.isArray(input)) {
    return {
      ok: false,
      style: {},
      issues: [{ path: "style", code: "STYLE_TYPE", message: "style 必须是对象" }],
    };
  }

  const issues: StyleIssue[] = [];
  const style: ComponentStyle = {};
  const record = input as Record<string, unknown>;

  for (const key of Object.keys(record)) {
    if (!(STYLE_KEYS as readonly string[]).includes(key)) {
      issues.push({
        path: `style.${key}`,
        code: "UNKNOWN_KEY",
        message: `不支持的样式键 ${key}；可用：${STYLE_KEYS.join(", ")}`,
      });
    }
  }

  assignColor(record, "color", style, issues);
  assignColor(record, "background", style, issues);
  assignColor(record, "borderColor", style, issues);

  const borderWidth = readNumber(record, "borderWidth", issues, { min: 0 });
  if (borderWidth !== null) style.borderWidth = borderWidth;

  const borderRadius = readNumber(record, "borderRadius", issues, { min: 0 });
  if (borderRadius !== null) style.borderRadius = borderRadius;

  const fontSize = readFontSize(record, issues);
  if (fontSize !== null) style.fontSize = fontSize;

  const fontWeightToken = readTokenRef(record, "fontWeight", issues);
  if (fontWeightToken !== undefined) {
    if (fontWeightToken !== null) style.fontWeight = fontWeightToken;
  } else {
    const fontWeight = readEnum(record, "fontWeight", STYLE_FONT_WEIGHTS, issues);
    if (fontWeight !== null) style.fontWeight = fontWeight;
  }

  const lineHeight = readNumber(record, "lineHeight", issues, { min: 0, exclusiveMin: true });
  if (lineHeight !== null) style.lineHeight = lineHeight;

  const letterSpacing = readNumber(record, "letterSpacing", issues, {});
  if (letterSpacing !== null) style.letterSpacing = letterSpacing;

  const textAlign = readEnum(record, "textAlign", STYLE_TEXT_ALIGNS, issues);
  if (textAlign !== null) style.textAlign = textAlign;

  const opacity = readNumber(record, "opacity", issues, { min: 0, max: 1 });
  if (opacity !== null) style.opacity = opacity;

  const shadowToken = readTokenRef(record, "shadow", issues);
  if (shadowToken !== undefined) {
    if (shadowToken !== null) style.shadow = shadowToken;
  } else {
    const shadow = readEnum(record, "shadow", STYLE_SHADOWS, issues);
    if (shadow !== null) style.shadow = shadow;
  }

  return { ok: issues.length === 0, style, issues };
}

/** 是否是受支持的颜色令牌（含 `transparent`）。 */
export function isStyleColorToken(value: string): value is StyleColorToken {
  return (STYLE_COLOR_TOKENS as readonly string[]).includes(value);
}

function readTokenRef(
  record: Record<string, unknown>,
  key: string,
  issues: StyleIssue[],
): StyleTokenRef | null | undefined {
  const value = record[key];
  if (value === undefined) return undefined;
  if (!isStyleTokenRef(value)) {
    if (
      typeof value === "object" &&
      value !== null &&
      !Array.isArray(value) &&
      "$token" in value
    ) {
      issues.push({
        path: `style.${key}`,
        code: "TOKEN",
        message: `${key} 的 $token 必须是单个 token 路径，例如 color.primary`,
      });
      return null;
    }
    return undefined;
  }
  if (!STYLE_TOKEN_RE.test(value.$token)) {
    issues.push({
      path: `style.${key}`,
      code: "TOKEN",
      message: `${key}.$token 必须匹配 ${STYLE_TOKEN_RE.source}`,
    });
    return null;
  }
  return value;
}

function assignColor(
  record: Record<string, unknown>,
  key: "color" | "background" | "borderColor",
  style: ComponentStyle,
  issues: StyleIssue[],
): void {
  const token = readTokenRef(record, key, issues);
  if (token !== undefined) {
    if (token !== null) style[key] = token;
    return;
  }
  const value = record[key];
  if (value === undefined) return;
  const color = normalizeColor(value);
  if (color === null) {
    issues.push({
      path: `style.${key}`,
      code: "COLOR",
      message: `${key} 必须是颜色令牌或 #rrggbb：${JSON.stringify(value)}`,
    });
    return;
  }
  style[key] = color;
}

function normalizeColor(value: unknown): string | null {
  if (typeof value !== "string") return null;
  if (isStyleColorToken(value)) return value;
  return HEX_COLOR_RE.test(value) ? value.toLowerCase() : null;
}

function readFontSize(
  record: Record<string, unknown>,
  issues: StyleIssue[],
): StyleFontSizeValue | null {
  const token = readTokenRef(record, "fontSize", issues);
  if (token !== undefined) return token;
  const value = record.fontSize;
  if (value === undefined) return null;
  if (typeof value === "string" && (STYLE_FONT_SIZE_TOKENS as readonly string[]).includes(value)) {
    return value as StyleFontSizeToken;
  }
  if (typeof value === "number" && Number.isFinite(value) && value > 0) return value;
  issues.push({
    path: "style.fontSize",
    code: "ENUM",
    message: `fontSize 必须是字号令牌（${STYLE_FONT_SIZE_TOKENS.join(", ")}）或正数 DIP`,
  });
  return null;
}

interface NumberRange {
  readonly min?: number;
  readonly max?: number;
  /** true 时要求严格大于 min。 */
  readonly exclusiveMin?: boolean;
}

function readNumber(
  record: Record<string, unknown>,
  key: "borderWidth" | "borderRadius" | "lineHeight" | "letterSpacing" | "opacity",
  issues: StyleIssue[],
  range: NumberRange,
): StyleNumberValue | null {
  const token = readTokenRef(record, key, issues);
  if (token !== undefined) return token;
  const value = record[key];
  if (value === undefined) return null;
  if (typeof value !== "number" || !Number.isFinite(value)) {
    issues.push({ path: `style.${key}`, code: "NUMBER", message: `${key} 必须是有限数字` });
    return null;
  }
  const { min, max, exclusiveMin } = range;
  const belowMin =
    min !== undefined && (exclusiveMin === true ? value <= min : value < min);
  const aboveMax = max !== undefined && value > max;
  if (belowMin || aboveMax) {
    const bounds: string[] = [];
    if (min !== undefined) bounds.push(`${exclusiveMin === true ? ">" : "≥"} ${min}`);
    if (max !== undefined) bounds.push(`≤ ${max}`);
    issues.push({
      path: `style.${key}`,
      code: "RANGE",
      message: `${key} 必须 ${bounds.join(" 且 ")}，收到 ${value}`,
    });
    return null;
  }
  return value;
}

function readEnum<T extends string>(
  record: Record<string, unknown>,
  key: "fontWeight" | "textAlign" | "shadow",
  allowed: readonly T[],
  issues: StyleIssue[],
): T | null {
  const value = record[key];
  if (value === undefined) return null;
  if (typeof value === "string" && (allowed as readonly string[]).includes(value)) {
    return value as T;
  }
  issues.push({
    path: `style.${key}`,
    code: "ENUM",
    message: `${key} 必须是 ${allowed.join(" / ")} 之一，收到 ${JSON.stringify(value)}`,
  });
  return null;
}
