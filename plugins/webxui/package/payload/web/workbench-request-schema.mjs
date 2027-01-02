// Flow Request 的表单 schema 子集、字段描述与客户端答案校验（ADR-0189）。
// 纯逻辑：不碰 DOM/网络；服务端仍是最终校验者。

const UNSUPPORTED_KEYS = new Set([
  "oneOf",
  "anyOf",
  "allOf",
  "not",
  "$ref",
  "pattern",
  "dependentSchemas",
  "dependencies",
  "if",
  "then",
  "else",
  "propertyNames",
]);

const DECISION_LABELS = { approve: "批准", deny: "拒绝" };
const COMMAND_LABELS = {
  retry: "重试 Attempt",
  fail: "标记失败",
  mark_success: "标记成功（需提供 output）",
  cancel: "取消 WorkUnit",
};
const RECOVERY_COMMANDS = ["retry", "fail", "mark_success", "cancel"];

export const REQUEST_KIND_LABELS = {
  question: "问题",
  approval: "工具审批",
  gate: "人工门",
  recovery: "恢复裁决",
};

export const REQUEST_TEMPLATE_LABELS = {
  question: "问题模板",
  approval: "审批模板",
  gate: "门确认模板",
  recovery: "恢复模板",
  generic: "通用表单",
};

function isObject(value) {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function hasUnsupportedKeywords(schema) {
  return isObject(schema) && Object.keys(schema).some((key) => UNSUPPORTED_KEYS.has(key));
}

function rawType(schema) {
  if (!isObject(schema)) return null;
  return typeof schema.type === "string" ? schema.type : null;
}

function stringEnum(value) {
  if (!Array.isArray(value) || value.length === 0) return null;
  return value.every((item) => typeof item === "string") ? value : null;
}

function optionLabel(name, value, optionLabels) {
  if (optionLabels && Object.prototype.hasOwnProperty.call(optionLabels, value)) {
    return optionLabels[value];
  }
  const labels =
    name === "decision"
      ? DECISION_LABELS
      : name === "command"
        ? COMMAND_LABELS
        : optionLabels ?? {};
  return labels[value] || value;
}

/** 从 Agent question description 的 `- id: label` 行还原可读选项名。 */
export function parseOptionLabels(description) {
  const labels = {};
  const text = String(description ?? "");
  const pattern = /^\s*[-*]\s*([^:：\n]+?)\s*[:：]\s*(.+?)\s*$/gm;
  for (const match of text.matchAll(pattern)) {
    const id = match[1].trim();
    const label = match[2].trim();
    if (id && label) labels[id] = label;
  }
  return labels;
}

/** 只保留 question 自定义题干，去掉 Agent 拼在 description 里的选项与推荐块。 */
export function questionDescriptionIntro(description) {
  const text = String(description ?? "");
  const match = text.match(/(^|\n)选项：\s*\n/);
  if (!match) return text.trim();
  return text.slice(0, match.index).trim();
}

function fieldBase(name, schema, context) {
  const title =
    isObject(schema) && typeof schema.title === "string" && schema.title.trim()
      ? schema.title.trim()
      : context.label || name;
  return {
    name,
    label: title,
    description:
      isObject(schema) && typeof schema.description === "string" ? schema.description : "",
    required: Boolean(context.required),
    defaultValue: isObject(schema) ? schema.default : undefined,
    kind: "json",
    multiline: false,
    options: [],
    minItems: undefined,
    maxItems: undefined,
    minLength: undefined,
    maxLength: undefined,
    minimum: undefined,
    maximum: undefined,
    integer: false,
    schema: isObject(schema) ? schema : null,
  };
}

function optionsFor(name, values, context) {
  return values.map((value) => {
    const option = { value, label: optionLabel(name, value, context.optionLabels) };
    if (context.recommended?.has?.(value)) option.recommended = true;
    return option;
  });
}

function describeValueField(name, schema, context) {
  const field = fieldBase(name, schema, context);
  if (!isObject(schema) || hasUnsupportedKeywords(schema)) {
    return {
      ...field,
      label: isObject(schema) && schema.title ? field.label : context.label || name,
    };
  }
  if (Array.isArray(schema.type)) return field;

  const type = rawType(schema);
  const enumValues = stringEnum(schema.enum);
  if (type === "array") {
    const items = schema.items;
    if (isObject(items) && !hasUnsupportedKeywords(items) && rawType(items) === "string") {
      const itemEnum = stringEnum(items.enum);
      if (itemEnum) {
        const recommended = Array.isArray(schema.default)
          ? new Set(schema.default.filter((value) => typeof value === "string"))
          : new Set();
        return {
          ...field,
          kind: "enum-array",
          options: optionsFor(name, itemEnum, {
            ...context,
            recommended: context.markRecommended ? recommended : new Set(),
          }),
          multiple: schema.maxItems !== 1,
          minItems: schema.minItems,
          maxItems: schema.maxItems,
        };
      }
    }
    return field;
  }
  if ((type === "string" || (!type && enumValues)) && enumValues) {
    return {
      ...field,
      kind: "enum",
      options: optionsFor(name, enumValues, {
        ...context,
        recommended:
          context.markRecommended && typeof schema.default === "string"
            ? new Set([schema.default])
            : new Set(),
      }),
    };
  }
  if (!type && typeof schema.const === "string") {
    return {
      ...field,
      kind: "enum",
      defaultValue: schema.default ?? schema.const,
      options: optionsFor(name, [schema.const], context),
    };
  }
  if (type === "string") {
    const multiline =
      name !== "decision" &&
      (/(freeText|note|description|prompt|message|text)/i.test(name) ||
        (Number.isFinite(schema.maxLength) && schema.maxLength > 160));
    return {
      ...field,
      kind: "string",
      multiline,
      minLength: schema.minLength,
      maxLength: schema.maxLength,
    };
  }
  if (type === "number" || type === "integer") {
    return {
      ...field,
      kind: "number",
      integer: type === "integer",
      minimum: schema.minimum,
      maximum: schema.maximum,
    };
  }
  if (type === "boolean") {
    return { ...field, kind: "boolean", defaultValue: schema.default };
  }
  return field;
}

function rootJsonField(label, description) {
  return {
    name: "__value",
    label: label || "答案",
    description: description || "",
    required: true,
    defaultValue: undefined,
    kind: "json",
    multiline: true,
    options: [],
    schema: null,
  };
}

/** 将任意 Flow Request schema 描述为可渲染的表单字段。 */
export function describeRequestSchema(request) {
  const schema = request?.schema;
  const label = request?.title || "答案";
  const description = request?.description || "";
  if (schema === null || schema === undefined) {
    return { mode: "json", fields: [rootJsonField(label, description)], schema };
  }
  if (!isObject(schema) || hasUnsupportedKeywords(schema) || Array.isArray(schema.type)) {
    return { mode: "json", fields: [rootJsonField(label, description)], schema };
  }
  const type = rawType(schema);
  if (type === "object" || (!type && isObject(schema.properties))) {
    if (schema.additionalProperties !== undefined && schema.additionalProperties !== false) {
      return { mode: "json", fields: [rootJsonField(label, description)], schema };
    }
    if (schema.properties !== undefined && !isObject(schema.properties)) {
      return { mode: "json", fields: [rootJsonField(label, description)], schema };
    }
    const optionLabels = parseOptionLabels(description);
    const markRecommended = templateForRequest(request) === "question";
    const required = new Set(Array.isArray(schema.required) ? schema.required : []);
    const properties = isObject(schema.properties) ? schema.properties : {};
    const template = templateForRequest(request);
    const recovery = template === "recovery";
    const fields = Object.entries(properties).map(([name, property]) => {
      const field = describeValueField(name, property, {
        required: required.has(name),
        label: name,
        optionLabels,
        markRecommended,
      });
      if (recovery && name === "command") field.label = "恢复动作";
      if (recovery && name === "output") field.label = "输出";
      return field;
    });
    if (markRecommended) {
      const order = (field) =>
        field.name === "selected" ? 0 : field.name === "freeText" ? 2 : 1;
      fields.sort((left, right) => order(left) - order(right));
    }
    return { mode: "object", fields, required, schema };
  }
  if (type === "object") {
    return { mode: "object", fields: [], required: new Set(), schema };
  }
  const optionLabels = parseOptionLabels(description);
  const field = describeValueField("__value", schema, {
    required: true,
    label,
    optionLabels,
    markRecommended: templateForRequest(request) === "question",
  });
  return { mode: "scalar", fields: [field], schema };
}

/** 生成表单初值；枚举数组保留推荐默认值，JSON 字段以可编辑文本保留默认值。 */
export function initialDraft(request) {
  const form = describeRequestSchema(request);
  const fields = {};
  for (const field of form.fields) {
    const value = field.defaultValue;
    if (field.kind === "json") {
      fields[field.name] = value === undefined ? "" : JSON.stringify(value, null, 2);
    } else if (field.kind === "enum-array") {
      fields[field.name] = Array.isArray(value) ? [...value] : [];
    } else if (field.kind === "boolean") {
      fields[field.name] = value === true;
    } else if (field.kind === "number") {
      fields[field.name] = value === undefined ? "" : String(value);
    } else {
      fields[field.name] = value === undefined ? "" : String(value);
    }
  }
  return { fields };
}

function deepEqual(left, right) {
  return JSON.stringify(left) === JSON.stringify(right);
}

function matchesType(type, value) {
  if (type === "null") return value === null;
  if (type === "array") return Array.isArray(value);
  if (type === "object") return isObject(value);
  if (type === "integer") return Number.isInteger(value);
  if (type === "number") return typeof value === "number" && Number.isFinite(value);
  return typeof value === type;
}

/** 按 flow 共享表单子集做客户端校验；返回错误文案或 null。 */
export function validateSchemaValue(schema, value, path = "$") {
  if (!isObject(schema) || hasUnsupportedKeywords(schema)) return null;
  const types = Array.isArray(schema.type)
    ? schema.type
    : typeof schema.type === "string"
      ? [schema.type]
      : [];
  if (types.length > 0 && !types.some((type) => matchesType(type, value))) {
    return `${path} 类型应为 ${types.join(" 或 ")}`;
  }
  if (Array.isArray(schema.enum) && !schema.enum.some((item) => deepEqual(item, value))) {
    return `${path} 必须是允许的选项`;
  }
  if (Object.prototype.hasOwnProperty.call(schema, "const") && !deepEqual(schema.const, value)) {
    return `${path} 必须等于固定值`;
  }
  if (typeof value === "string") {
    if (Number.isFinite(schema.minLength) && value.length < schema.minLength) {
      return `${path} 至少 ${schema.minLength} 个字符`;
    }
    if (Number.isFinite(schema.maxLength) && value.length > schema.maxLength) {
      return `${path} 最多 ${schema.maxLength} 个字符`;
    }
  }
  if (typeof value === "number") {
    if (Number.isFinite(schema.minimum) && value < schema.minimum) {
      return `${path} 不能小于 ${schema.minimum}`;
    }
    if (Number.isFinite(schema.maximum) && value > schema.maximum) {
      return `${path} 不能大于 ${schema.maximum}`;
    }
  }
  if (Array.isArray(value)) {
    if (Number.isFinite(schema.minItems) && value.length < schema.minItems) {
      return `${path} 至少选择 ${schema.minItems} 项`;
    }
    if (Number.isFinite(schema.maxItems) && value.length > schema.maxItems) {
      return `${path} 最多选择 ${schema.maxItems} 项`;
    }
    if (isObject(schema.items)) {
      for (let index = 0; index < value.length; index += 1) {
        const error = validateSchemaValue(schema.items, value[index], `${path}[${index}]`);
        if (error) return error;
      }
    }
  }
  if (isObject(value)) {
    const properties = isObject(schema.properties) ? schema.properties : {};
    if (Array.isArray(schema.required)) {
      for (const key of schema.required) {
        if (!Object.prototype.hasOwnProperty.call(value, key)) {
          return `${path}.${key} 必填`;
        }
      }
    }
    for (const [key, item] of Object.entries(value)) {
      if (!Object.prototype.hasOwnProperty.call(properties, key)) {
        if (schema.additionalProperties === false) return `${path}.${key} 不是允许的字段`;
        continue;
      }
      const error = validateSchemaValue(properties[key], item, `${path}.${key}`);
      if (error) return error;
    }
  }
  return null;
}

function coerceField(field, raw, { forceRequired = false, includeEmpty = false } = {}) {
  const required = Boolean(field.required || forceRequired);
  if (field.kind === "json") {
    const text = typeof raw === "string" ? raw : raw === undefined ? "" : JSON.stringify(raw);
    if (!text.trim()) {
      return required
        ? { error: `${field.label} 需要填写 JSON 值（可为 null）` }
        : { present: false };
    }
    try {
      return { present: true, value: JSON.parse(text) };
    } catch (error) {
      return { error: `${field.label} 不是合法 JSON：${error.message}` };
    }
  }
  if (field.kind === "enum-array") {
    const value = Array.isArray(raw) ? raw.filter((item) => typeof item === "string") : [];
    if (!required && !includeEmpty && field.defaultValue === undefined && value.length === 0) {
      return { present: false };
    }
    return { present: true, value };
  }
  if (field.kind === "enum") {
    const value = raw === undefined || raw === null ? "" : String(raw);
    if (!value) return required ? { error: `请选择 ${field.label}` } : { present: false };
    return { present: true, value };
  }
  if (field.kind === "boolean") {
    const value = raw === true;
    if (!required && field.defaultValue === undefined && !value) return { present: false };
    return { present: true, value };
  }
  if (field.kind === "number") {
    const text = raw === undefined || raw === null ? "" : String(raw).trim();
    if (!text) return required ? { error: `请填写 ${field.label}` } : { present: false };
    const value = Number(text);
    if (!Number.isFinite(value)) return { error: `${field.label} 必须是数字` };
    if (field.integer && !Number.isInteger(value)) {
      return { error: `${field.label} 必须是整数` };
    }
    return { present: true, value };
  }
  const value = raw === undefined || raw === null ? "" : String(raw);
  if (required && !value.trim()) return { error: `请填写 ${field.label}` };
  if (!required && value === "" && field.defaultValue === undefined) return { present: false };
  return { present: true, value };
}

/** 按 Request schema 与模板校验并构造单个 Request 的答案值。 */
export function buildRequestAnswer(request, draft) {
  const form = describeRequestSchema(request);
  const values =
    draft?.fields && isObject(draft.fields) ? draft.fields : initialDraft(request).fields;
  const template = templateForRequest(request);
  if (form.mode !== "object") {
    const field = form.fields[0];
    const coerced = coerceField(field, values[field.name], { forceRequired: true });
    if (coerced.error) return { ok: false, errors: [coerced.error] };
    const value = coerced.value;
    if (template === "question" && typeof value === "string" && !value.trim()) {
      return { ok: false, errors: ["请填写答案"] };
    }
    const schemaError = validateSchemaValue(form.schema, value);
    if (schemaError) return { ok: false, errors: [schemaError] };
    return { ok: true, value };
  }

  const answer = {};
  const errors = [];
  const command = typeof values.command === "string" ? values.command : "";
  for (const field of form.fields) {
    if (template === "recovery" && field.name === "output") {
      if (command !== "mark_success") continue;
      const coerced = coerceField(field, values[field.name], { forceRequired: true });
      if (coerced.error) errors.push(coerced.error);
      else answer.output = coerced.value;
      continue;
    }
    const includeEmpty = (template === "question" && field.name === "selected") || Boolean(field.required);
    const coerced = coerceField(field, values[field.name], { includeEmpty });
    if (coerced.error) errors.push(coerced.error);
    else if (coerced.present) answer[field.name] = coerced.value;
  }
  if (template === "question") {
    if (form.fields.some((field) => field.name === "selected") && answer.selected === undefined) {
      answer.selected = [];
    }
    const selected = Array.isArray(answer.selected) ? answer.selected : [];
    const freeText = typeof answer.freeText === "string" ? answer.freeText : "";
    if (selected.length === 0 && !freeText.trim()) {
      errors.push("请选择选项或填写自由文本");
    }
  }
  const schemaError = validateSchemaValue(form.schema, answer);
  if (schemaError) errors.push(schemaError);
  if (errors.length > 0) return { ok: false, errors: [...new Set(errors)] };
  return { ok: true, value: answer };
}

export function templateForRequest(request) {
  const kind = typeof request?.kind === "string" ? request.kind : "";
  if (["question", "approval", "gate", "recovery"].includes(kind)) return kind;
  const schema = request?.schema;
  if (isObject(schema) && isObject(schema.properties)) {
    if (Object.prototype.hasOwnProperty.call(schema.properties, "command")) return "recovery";
    if (Object.prototype.hasOwnProperty.call(schema.properties, "decision")) return "approval";
    if (
      Object.prototype.hasOwnProperty.call(schema.properties, "selected") ||
      Object.prototype.hasOwnProperty.call(schema.properties, "freeText")
    ) {
      return "question";
    }
  }
  return "generic";
}

export { RECOVERY_COMMANDS };
