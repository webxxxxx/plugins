import {
  normalizeComponentStyle
} from "../a2ui/style.js";
const COLOR_VALUES = {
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
  transparent: "transparent"
};
const FONT_SIZE_VALUES = {
  xs: "var(--wx-font-size-xs)",
  sm: "var(--wx-font-size-sm)",
  md: "var(--wx-font-size-md)",
  lg: "var(--wx-font-size-lg)",
  xl: "var(--wx-font-size-xl)",
  xxl: "var(--wx-font-size-xxl)"
};
const FONT_WEIGHT_VALUES = {
  normal: "var(--wx-font-weight-normal)",
  medium: "var(--wx-font-weight-medium)",
  semibold: "var(--wx-font-weight-semibold)",
  bold: "var(--wx-font-weight-bold)"
};
const SHADOW_VALUES = {
  none: "none",
  sm: "var(--wx-shadow-sm)",
  card: "var(--wx-shadow-card)",
  popover: "var(--wx-shadow-popover)"
};
function joinDeclarations(...parts) {
  return parts.filter((part) => typeof part === "string" && part.length > 0).join(";");
}
function lineClampDeclarations(maxLines) {
  if (maxLines === void 0 || !Number.isFinite(maxLines) || maxLines <= 0) return "";
  const lines = Math.trunc(maxLines);
  return `display:-webkit-box;-webkit-line-clamp:${lines};-webkit-box-orient:vertical;overflow:hidden`;
}
function styleColorValue(token) {
  return COLOR_VALUES[token];
}
function styleDeclarationsOf(input) {
  const { style } = normalizeComponentStyle(input);
  return declarationsOf(style);
}
function declarationsOf(style) {
  const declarations = [];
  if (style.color !== void 0) declarations.push(`color:${colorValue(style.color)}`);
  if (style.background !== void 0) {
    declarations.push(`background:${colorValue(style.background)}`);
  }
  if (style.borderWidth !== void 0) {
    declarations.push(`border-width:${trim(style.borderWidth)}px`);
    declarations.push("border-style:solid");
    const color = style.borderColor === void 0 ? COLOR_VALUES.border : colorValue(style.borderColor);
    declarations.push(`border-color:${color}`);
  } else if (style.borderColor !== void 0) {
    declarations.push(`border-color:${colorValue(style.borderColor)}`);
  }
  if (style.borderRadius !== void 0) {
    declarations.push(`border-radius:${trim(style.borderRadius)}px`);
  }
  if (style.fontSize !== void 0) {
    const size = typeof style.fontSize === "number" ? `${trim(style.fontSize)}px` : FONT_SIZE_VALUES[style.fontSize];
    declarations.push(`font-size:${size}`);
  }
  if (style.fontWeight !== void 0) {
    declarations.push(`font-weight:${FONT_WEIGHT_VALUES[style.fontWeight]}`);
  }
  if (style.lineHeight !== void 0) declarations.push(`line-height:${trim(style.lineHeight)}`);
  if (style.letterSpacing !== void 0) {
    declarations.push(`letter-spacing:${trim(style.letterSpacing)}px`);
  }
  if (style.textAlign !== void 0) {
    const align = style.textAlign === "start" ? "left" : style.textAlign === "end" ? "right" : "center";
    declarations.push(`text-align:${align}`);
  }
  if (style.opacity !== void 0) declarations.push(`opacity:${trim(style.opacity)}`);
  if (style.shadow !== void 0) declarations.push(`box-shadow:${SHADOW_VALUES[style.shadow]}`);
  return declarations.join(";");
}
function colorValue(color) {
  return color.startsWith("#") ? color : COLOR_VALUES[color] ?? color;
}
function trim(value) {
  return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(3)));
}
export {
  joinDeclarations,
  lineClampDeclarations,
  styleColorValue,
  styleDeclarationsOf
};
