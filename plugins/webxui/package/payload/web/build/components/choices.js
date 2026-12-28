function normalizeChoices(input) {
  if (!Array.isArray(input)) return [];
  const seen = /* @__PURE__ */ new Set();
  const choices = [];
  for (const entry of input) {
    const choice = typeof entry === "string" ? { label: entry, value: entry } : objectChoice(entry);
    if (choice === null || seen.has(choice.value)) continue;
    seen.add(choice.value);
    choices.push(choice);
  }
  return choices;
}
function objectChoice(entry) {
  if (typeof entry !== "object" || entry === null) return null;
  const record = entry;
  const valueText = record.value;
  const labelText = record.label ?? valueText;
  if (typeof valueText !== "string") return null;
  return {
    label: String(labelText ?? valueText),
    value: valueText,
    ...record.disabled === true ? { disabled: true } : {}
  };
}
export {
  normalizeChoices
};
