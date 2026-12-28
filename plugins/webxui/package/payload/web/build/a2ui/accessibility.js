const ACCESSIBILITY_KEYS = [
  "label",
  "description",
  "role",
  "hidden"
];
function normalizeAccessibility(input) {
  if (input === void 0 || input === null) {
    return { ok: true, value: {}, issues: [] };
  }
  if (typeof input !== "object" || Array.isArray(input)) {
    return {
      ok: false,
      value: {},
      issues: [{ path: "@accessibility", code: "TYPE", message: "@accessibility \u5FC5\u987B\u662F\u5BF9\u8C61" }]
    };
  }
  const issues = [];
  const record = input;
  for (const key of Object.keys(record)) {
    if (!ACCESSIBILITY_KEYS.includes(key)) {
      issues.push({
        path: `@accessibility.${key}`,
        code: "UNKNOWN_KEY",
        message: `\u4E0D\u652F\u6301\u7684\u5B57\u6BB5 ${key}\uFF1B\u53EF\u7528\uFF1A${ACCESSIBILITY_KEYS.join(", ")}`
      });
    }
  }
  const value = {};
  for (const key of ["label", "description", "role"]) {
    const raw = record[key];
    if (raw === void 0) continue;
    if (typeof raw !== "string") {
      issues.push({
        path: `@accessibility.${key}`,
        code: "STRING",
        message: `${key} \u5FC5\u987B\u662F\u5B57\u7B26\u4E32`
      });
      continue;
    }
    if (raw.trim() === "") continue;
    value[key] = raw;
  }
  if (record.hidden !== void 0) {
    if (typeof record.hidden !== "boolean") {
      issues.push({
        path: "@accessibility.hidden",
        code: "BOOLEAN",
        message: "hidden \u5FC5\u987B\u662F\u5E03\u5C14\u503C"
      });
    } else if (record.hidden) {
      value.hidden = true;
    }
  }
  return { ok: issues.length === 0, value, issues };
}
function accessibilityAttributes(input) {
  const { value } = normalizeAccessibility(input);
  const attributes = {};
  if (value.label !== void 0) attributes["aria-label"] = value.label;
  if (value.description !== void 0) attributes["aria-description"] = value.description;
  if (value.role !== void 0) attributes.role = value.role;
  if (value.hidden === true) attributes["aria-hidden"] = "true";
  return attributes;
}
export {
  ACCESSIBILITY_KEYS,
  accessibilityAttributes,
  normalizeAccessibility
};
