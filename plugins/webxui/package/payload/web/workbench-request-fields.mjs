// Flow Request 表单控件渲染（ADR-0189）：只接收字段描述与当前值。

import { el } from "./workbench-dom.mjs";

function controlId(requestId, fieldName) {
  return `wb-flow-field-${String(requestId).replace(/[^A-Za-z0-9_-]/g, "_")}-${String(
    fieldName,
  ).replace(/[^A-Za-z0-9_-]/g, "_")}`;
}

function requiredMark(field) {
  if (!field.required) return null;
  const mark = el("span", "wb-request-required", " *");
  mark.setAttribute("aria-hidden", "true");
  return mark;
}

function appendFieldLabel(parent, text, field, htmlFor = "") {
  const label = document.createElement(htmlFor ? "label" : "span");
  label.className = "wb-request-field-label";
  if (htmlFor) label.htmlFor = htmlFor;
  label.append(document.createTextNode(text), ...(requiredMark(field) ? [requiredMark(field)] : []));
  parent.append(label);
  return label;
}

function appendFieldDescription(parent, field) {
  if (field.description) parent.append(el("p", "wb-meta wb-request-field-desc", field.description));
  if (field.kind === "json") {
    parent.append(el("p", "wb-hint", "输入合法 JSON（例如 null 或 {\"ok\": true}）。"));
  }
}

function inputValue(value) {
  return value === undefined || value === null ? "" : String(value);
}

function attachRequired(control, field) {
  if (field.required) control.setAttribute("aria-required", "true");
}

function renderTextControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  const id = controlId(requestId, field.name);
  const multiline = field.multiline;
  appendFieldLabel(wrap, field.label, field, id);
  const control = multiline ? document.createElement("textarea") : document.createElement("input");
  if (!multiline) control.type = "text";
  control.id = id;
  control.className = multiline ? "wb-request-textarea" : "wb-request-input";
  if (multiline) control.rows = field.name === "freeText" ? 2 : 3;
  if (Number.isFinite(field.maxLength)) control.maxLength = field.maxLength;
  control.value = inputValue(value);
  control.disabled = disabled;
  control.dataset.requestId = requestId;
  control.dataset.requestField = field.name;
  control.dataset.requestFieldKind = field.kind;
  attachRequired(control, field);
  wrap.append(control);
  appendFieldDescription(wrap, field);
  return wrap;
}

function renderNumberControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  const id = controlId(requestId, field.name);
  appendFieldLabel(wrap, field.label, field, id);
  const control = document.createElement("input");
  control.type = "number";
  control.id = id;
  control.className = "wb-request-input";
  control.step = field.integer ? "1" : "any";
  if (Number.isFinite(field.minimum)) control.min = String(field.minimum);
  if (Number.isFinite(field.maximum)) control.max = String(field.maximum);
  control.value = inputValue(value);
  control.disabled = disabled;
  control.dataset.requestId = requestId;
  control.dataset.requestField = field.name;
  control.dataset.requestFieldKind = "number";
  attachRequired(control, field);
  wrap.append(control);
  appendFieldDescription(wrap, field);
  return wrap;
}

function renderBooleanControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  const label = el("label", "wb-check wb-request-check");
  const control = document.createElement("input");
  control.type = "checkbox";
  control.checked = value === true;
  control.disabled = disabled;
  control.dataset.requestId = requestId;
  control.dataset.requestField = field.name;
  control.dataset.requestFieldKind = "boolean";
  if (field.required) control.setAttribute("aria-required", "true");
  label.append(control, document.createTextNode(field.label), ...(requiredMark(field) ? [requiredMark(field)] : []));
  wrap.append(label);
  appendFieldDescription(wrap, field);
  return wrap;
}

function renderJsonControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  const id = controlId(requestId, field.name);
  appendFieldLabel(wrap, field.label, field, id);
  const control = document.createElement("textarea");
  control.id = id;
  control.className = "wb-request-textarea wb-request-json";
  control.rows = field.name === "output" ? 4 : 3;
  control.spellcheck = false;
  control.placeholder = field.name === "output" ? "null" : '{"key": "value"}';
  control.value = inputValue(value);
  control.disabled = disabled;
  control.dataset.requestId = requestId;
  control.dataset.requestField = field.name;
  control.dataset.requestFieldKind = "json";
  attachRequired(control, field);
  wrap.append(control);
  appendFieldDescription(wrap, field);
  return wrap;
}

function optionInput(requestId, field, option, checked, type, disabled) {
  const label = el("label", "wb-option");
  const input = document.createElement("input");
  input.type = type;
  input.name = `${controlId(requestId, field.name)}-${field.name}`;
  input.value = option.value;
  input.checked = checked;
  input.disabled = disabled;
  input.dataset.requestId = requestId;
  input.dataset.requestField = field.name;
  input.dataset.requestFieldKind = field.kind;
  if (field.multiple) input.dataset.multiple = "1";
  label.append(input, el("span", "wb-option-text", option.label));
  if (option.recommended) {
    label.append(el("span", "wb-badge wb-option-recommended", "推荐"));
  }
  return label;
}

function renderEnumControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  if (field.name === "decision" || field.name === "command") {
    const fieldset = document.createElement("fieldset");
    fieldset.className = "wb-request-options";
    const legend = document.createElement("legend");
    legend.append(document.createTextNode(field.label), ...(requiredMark(field) ? [requiredMark(field)] : []));
    fieldset.append(legend);
    for (const option of field.options) {
      fieldset.append(optionInput(requestId, field, option, value === option.value, "radio", disabled));
    }
    wrap.append(fieldset);
  } else if (field.options.length > 4) {
    const id = controlId(requestId, field.name);
    appendFieldLabel(wrap, field.label, field, id);
    const select = document.createElement("select");
    select.id = id;
    select.className = "wb-request-input";
    select.disabled = disabled;
    select.dataset.requestId = requestId;
    select.dataset.requestField = field.name;
    select.dataset.requestFieldKind = "enum";
    if (!field.required) select.append(new Option("（未选择）", ""));
    for (const option of field.options) {
      select.append(
        new Option(option.recommended ? `${option.label}（推荐）` : option.label, option.value),
      );
    }
    select.value = value ?? "";
    wrap.append(select);
  } else {
    const fieldset = document.createElement("fieldset");
    fieldset.className = "wb-request-options";
    const legend = document.createElement("legend");
    legend.append(document.createTextNode(field.label), ...(requiredMark(field) ? [requiredMark(field)] : []));
    fieldset.append(legend);
    if (!field.required) {
      fieldset.append(
        optionInput(
          requestId,
          field,
          { value: "", label: "（不选）" },
          value === "" || value === undefined || value === null,
          "radio",
          disabled,
        ),
      );
    }
    for (const option of field.options) {
      fieldset.append(optionInput(requestId, field, option, value === option.value, "radio", disabled));
    }
    wrap.append(fieldset);
  }
  appendFieldDescription(wrap, field);
  return wrap;
}

function renderEnumArrayControl(requestId, field, value, disabled) {
  const wrap = el("div", "wb-request-field");
  const fieldset = document.createElement("fieldset");
  fieldset.className = "wb-request-options";
  const legend = document.createElement("legend");
  legend.append(document.createTextNode(field.label), ...(requiredMark(field) ? [requiredMark(field)] : []));
  fieldset.append(legend);
  const selected = new Set(Array.isArray(value) ? value : []);
  const canClear =
    !field.multiple &&
    !field.required &&
    !(Number.isFinite(field.minItems) && field.minItems > 0);
  if (canClear) {
    fieldset.append(
      optionInput(
        requestId,
        field,
        { value: "", label: "（不选）" },
        selected.size === 0,
        "radio",
        disabled,
      ),
    );
  }
  for (const option of field.options) {
    fieldset.append(
      optionInput(
        requestId,
        { ...field, multiple: field.multiple },
        option,
        selected.has(option.value),
        field.multiple ? "checkbox" : "radio",
        disabled,
      ),
    );
  }
  wrap.append(fieldset);
  appendFieldDescription(wrap, field);
  return wrap;
}

export function renderField(requestId, field, value, disabled) {
  let node;
  if (field.kind === "enum-array") node = renderEnumArrayControl(requestId, field, value, disabled);
  else if (field.kind === "enum") node = renderEnumControl(requestId, field, value, disabled);
  else if (field.kind === "boolean") node = renderBooleanControl(requestId, field, value, disabled);
  else if (field.kind === "number") node = renderNumberControl(requestId, field, value, disabled);
  else if (field.kind === "json") node = renderJsonControl(requestId, field, value, disabled);
  else node = renderTextControl(requestId, field, value, disabled);
  node.dataset.requestFieldWrapper = field.name;
  return node;
}
