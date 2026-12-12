const STYLE_COLOR_TOKENS = [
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
  "transparent"
];
const STYLE_FONT_SIZE_TOKENS = ["xs", "sm", "md", "lg", "xl", "xxl"];
const STYLE_FONT_WEIGHTS = ["normal", "medium", "semibold", "bold"];
const STYLE_SHADOWS = ["none", "sm", "card", "popover"];
const STYLE_TEXT_ALIGNS = ["start", "center", "end"];
const STYLE_KEYS = [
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
  "shadow"
];
const HEX_COLOR_RE = /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
function normalizeComponentStyle(input) {
  if (input === void 0 || input === null) {
    return { ok: true, style: {}, issues: [] };
  }
  if (typeof input !== "object" || Array.isArray(input)) {
    return {
      ok: false,
      style: {},
      issues: [{ path: "style", code: "STYLE_TYPE", message: "style \u5FC5\u987B\u662F\u5BF9\u8C61" }]
    };
  }
  const issues = [];
  const style = {};
  const record = input;
  for (const key of Object.keys(record)) {
    if (!STYLE_KEYS.includes(key)) {
      issues.push({
        path: `style.${key}`,
        code: "UNKNOWN_KEY",
        message: `\u4E0D\u652F\u6301\u7684\u6837\u5F0F\u952E ${key}\uFF1B\u53EF\u7528\uFF1A${STYLE_KEYS.join(", ")}`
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
  const fontWeight = readEnum(record, "fontWeight", STYLE_FONT_WEIGHTS, issues);
  if (fontWeight !== null) style.fontWeight = fontWeight;
  const lineHeight = readNumber(record, "lineHeight", issues, { min: 0, exclusiveMin: true });
  if (lineHeight !== null) style.lineHeight = lineHeight;
  const letterSpacing = readNumber(record, "letterSpacing", issues, {});
  if (letterSpacing !== null) style.letterSpacing = letterSpacing;
  const textAlign = readEnum(record, "textAlign", STYLE_TEXT_ALIGNS, issues);
  if (textAlign !== null) style.textAlign = textAlign;
  const opacity = readNumber(record, "opacity", issues, { min: 0, max: 1 });
  if (opacity !== null) style.opacity = opacity;
  const shadow = readEnum(record, "shadow", STYLE_SHADOWS, issues);
  if (shadow !== null) style.shadow = shadow;
  return { ok: issues.length === 0, style, issues };
}
function isStyleColorToken(value) {
  return STYLE_COLOR_TOKENS.includes(value);
}
function assignColor(record, key, style, issues) {
  const value = record[key];
  if (value === void 0) return;
  const color = normalizeColor(value);
  if (color === null) {
    issues.push({
      path: `style.${key}`,
      code: "COLOR",
      message: `${key} \u5FC5\u987B\u662F\u989C\u8272\u4EE4\u724C\u6216 #rrggbb\uFF1A${JSON.stringify(value)}`
    });
    return;
  }
  style[key] = color;
}
function normalizeColor(value) {
  if (typeof value !== "string") return null;
  if (isStyleColorToken(value)) return value;
  return HEX_COLOR_RE.test(value) ? value.toLowerCase() : null;
}
function readFontSize(record, issues) {
  const value = record.fontSize;
  if (value === void 0) return null;
  if (typeof value === "string" && STYLE_FONT_SIZE_TOKENS.includes(value)) {
    return value;
  }
  if (typeof value === "number" && Number.isFinite(value) && value > 0) return value;
  issues.push({
    path: "style.fontSize",
    code: "ENUM",
    message: `fontSize \u5FC5\u987B\u662F\u5B57\u53F7\u4EE4\u724C\uFF08${STYLE_FONT_SIZE_TOKENS.join(", ")}\uFF09\u6216\u6B63\u6570 DIP`
  });
  return null;
}
function readNumber(record, key, issues, range) {
  const value = record[key];
  if (value === void 0) return null;
  if (typeof value !== "number" || !Number.isFinite(value)) {
    issues.push({ path: `style.${key}`, code: "NUMBER", message: `${key} \u5FC5\u987B\u662F\u6709\u9650\u6570\u5B57` });
    return null;
  }
  const { min, max, exclusiveMin } = range;
  const belowMin = min !== void 0 && (exclusiveMin === true ? value <= min : value < min);
  const aboveMax = max !== void 0 && value > max;
  if (belowMin || aboveMax) {
    const bounds = [];
    if (min !== void 0) bounds.push(`${exclusiveMin === true ? ">" : "\u2265"} ${min}`);
    if (max !== void 0) bounds.push(`\u2264 ${max}`);
    issues.push({
      path: `style.${key}`,
      code: "RANGE",
      message: `${key} \u5FC5\u987B ${bounds.join(" \u4E14 ")}\uFF0C\u6536\u5230 ${value}`
    });
    return null;
  }
  return value;
}
function readEnum(record, key, allowed, issues) {
  const value = record[key];
  if (value === void 0) return null;
  if (typeof value === "string" && allowed.includes(value)) {
    return value;
  }
  issues.push({
    path: `style.${key}`,
    code: "ENUM",
    message: `${key} \u5FC5\u987B\u662F ${allowed.join(" / ")} \u4E4B\u4E00\uFF0C\u6536\u5230 ${JSON.stringify(value)}`
  });
  return null;
}
export {
  STYLE_COLOR_TOKENS,
  STYLE_FONT_SIZE_TOKENS,
  STYLE_FONT_WEIGHTS,
  STYLE_KEYS,
  STYLE_SHADOWS,
  STYLE_TEXT_ALIGNS,
  isStyleColorToken,
  normalizeComponentStyle
};
