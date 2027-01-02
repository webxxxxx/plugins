/**
 * `options` 的归一化：ChoicePicker / RadioGroup 共用。
 *
 * 支持两种写法：纯字符串数组，或 `{ label, value }[]`；脏项整条丢弃，
 * 不因一条坏数据让整组选项消失。`label` 缺省时退回 `value`。
 */
export interface Choice {
  readonly label: string;
  readonly value: string;
  /** 单项禁用；RadioGroup 映射到 radio.disabled，ChoicePicker 映射到 option[disabled]。 */
  readonly disabled?: boolean;
}

export function normalizeChoices(input: unknown): Choice[] {
  if (!Array.isArray(input)) return [];
  const seen = new Set<string>();
  const choices: Choice[] = [];
  for (const entry of input) {
    const choice =
      typeof entry === "string"
        ? { label: entry, value: entry }
        : objectChoice(entry);
    if (choice === null || seen.has(choice.value)) continue;
    seen.add(choice.value);
    choices.push(choice);
  }
  return choices;
}

function objectChoice(entry: unknown): Choice | null {
  if (typeof entry !== "object" || entry === null) return null;
  const record = entry as Record<string, unknown>;
  const valueText = record.value;
  const labelText = record.label ?? valueText;
  if (typeof valueText !== "string") return null;
  return {
    label: String(labelText ?? valueText),
    value: valueText,
    ...(record.disabled === true ? { disabled: true } : {}),
  };
}
