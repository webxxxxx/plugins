/**
 * FlowResultForm 的表单状态与提交编排：字段值、fallback JSON 解析、本地错误与
 * 动作回调都在这里；组件只渲染当前值并转发用户事件。
 */
import { schemaDefaultValue } from "./form-schema.ts";
import { parseFormValues, parseJsonPayload, setValueAtPath } from "./form-values.ts";
import type { JsonValue } from "../../../shared/json";
import type { RunFormState } from "./run-types";

export interface FlowRunFormActions {
  readonly onSubmit: (values: JsonValue) => Promise<void>;
  readonly onApprove: () => Promise<void>;
  readonly onSignal: (payload: JsonValue) => Promise<void>;
}

function initialValues(form: RunFormState): JsonValue {
  if (
    (form.kind === "human" || form.kind === "wait_signal") &&
    form.schema !== null
  ) {
    return schemaDefaultValue(form.schema);
  }
  return {};
}

function errorsByPath(errors: readonly { path: string; message: string }[]): Record<string, string> {
  return Object.fromEntries(errors.map((error) => [error.path, error.message]));
}

export class FlowRunFormController {
  values = $state<JsonValue>({});
  rawPayload = $state("{}");
  localErrors = $state<Record<string, string>>({});
  localMessage = $state("");

  constructor(form: RunFormState) {
    this.values = initialValues(form);
  }

  setRawPayload(value: string): void {
    this.rawPayload = value;
  }

  setValue(path: string, next: JsonValue): void {
    this.values = path === "" || path === "/" ? next : setValueAtPath(this.values, path, next);
    if (path in this.localErrors) {
      const remaining = { ...this.localErrors };
      delete remaining[path];
      this.localErrors = remaining;
    }
  }

  async submit(form: RunFormState, actions: FlowRunFormActions): Promise<void> {
    if (form.lock !== "editable") return;
    this.localMessage = "";
    this.localErrors = {};
    if (form.kind === "human") {
      await this.submitSchema(form.schema ?? { type: "object", properties: {} }, actions.onSubmit);
      return;
    }
    if (form.kind === "wait_signal") {
      if (form.schema !== null) {
        await this.submitSchema(form.schema, actions.onSignal);
        return;
      }
      const parsed = parseJsonPayload(this.rawPayload);
      if (parsed.error !== undefined || parsed.value === undefined) {
        this.localMessage = parsed.error ?? "payload 不合法";
        return;
      }
      await actions.onSignal(parsed.value);
    }
  }

  async approve(form: RunFormState, actions: FlowRunFormActions): Promise<void> {
    if (form.lock !== "editable") return;
    await actions.onApprove();
  }

  private async submitSchema(
    schema: unknown,
    action: (values: JsonValue) => Promise<void>,
  ): Promise<void> {
    const parsed = parseFormValues(schema, this.values);
    if (parsed.errors.length > 0) {
      this.localErrors = errorsByPath(parsed.errors);
      return;
    }
    await action(parsed.values);
  }
}

export function createFlowRunFormController(form: RunFormState): FlowRunFormController {
  return new FlowRunFormController(form);
}
