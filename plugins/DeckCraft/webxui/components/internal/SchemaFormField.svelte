<script lang="ts">
  import { untrack } from "svelte";
  import { classifySchema, schemaDefaultValue } from "../../forms/form-schema";
  import { childPointer } from "../../forms/form-values";
  import { isRecord, type JsonValue } from "../../shared/json";
  import Button from "../Button.svelte";
  import CheckBox from "../CheckBox.svelte";
  import ChoicePicker from "../ChoicePicker.svelte";
  import Field from "../Field.svelte";
  import NumberField from "../NumberField.svelte";
  import RecursiveField from "./SchemaFormField.svelte";
  import Textarea from "../Textarea.svelte";
  import TextField from "../TextField.svelte";

  let {
    schema,
    value = null,
    path = "",
    name = "",
    required = false,
    disabled = false,
    readOnly = false,
    errors = {},
    onChange,
    root = false,
  }: {
    readonly schema: unknown;
    readonly value?: JsonValue;
    readonly path?: string;
    readonly name?: string;
    readonly required?: boolean;
    readonly disabled?: boolean;
    readonly readOnly?: boolean;
    readonly errors?: Readonly<Record<string, string>>;
    readonly onChange: (path: string, value: JsonValue) => void;
    readonly root?: boolean;
  } = $props();

  const cls = $derived(classifySchema(schema));
  const record = $derived(cls.record);
  const title = $derived(
    record !== null && typeof record["title"] === "string" && record["title"].trim() !== ""
      ? record["title"].trim()
      : "",
  );
  const label = $derived(title || name || (cls.kind === "array" ? "列表" : "输入"));
  const description = $derived(
    record !== null && typeof record["description"] === "string"
      ? record["description"].trim()
      : "",
  );
  const help = $derived([description, cls.warning ?? ""].filter((part) => part !== "").join("；"));
  const locked = $derived(disabled || readOnly);
  const error = $derived(errors[path] ?? "");
  const properties = $derived(isRecord(cls.properties) ? (cls.properties as Record<string, unknown>) : {});
  const requiredSet = $derived(new Set(cls.required ?? []));
  const recordValue = $derived(isRecord(value) ? value : {});
  const items = $derived(Array.isArray(value) ? value : []);
  const itemSchema = $derived(cls.itemSchema);
  let nextItemKey = 0;
  const newItemKey = (): string => `wx-schema-item-${nextItemKey++}`;
  let itemKeys = $state<string[]>(
    Array.from({ length: untrack(() => items.length) }, () => newItemKey()),
  );

  function update(next: JsonValue): void {
    onChange(path, next);
  }

  function addItem(): void {
    itemKeys = [...itemKeys, newItemKey()];
    const next = [...items, schemaDefaultValue(itemSchema)];
    update(next as JsonValue);
  }

  function removeItem(index: number): void {
    itemKeys = itemKeys.filter((_item, itemIndex) => itemIndex !== index);
    const next = items.filter((_item, itemIndex) => itemIndex !== index);
    update(next as JsonValue);
  }

  const stringValue = $derived(typeof value === "string" ? value : "");
  const numberValue = $derived(typeof value === "number" && Number.isFinite(value) ? value : 0);
  const boolValue = $derived(value === true);
  const minLength = $derived(typeof record?.["minLength"] === "number" ? record["minLength"] : undefined);
  const maxLength = $derived(typeof record?.["maxLength"] === "number" ? record["maxLength"] : undefined);
  const minimum = $derived(typeof record?.["minimum"] === "number" ? record["minimum"] : undefined);
  const maximum = $derived(typeof record?.["maximum"] === "number" ? record["maximum"] : undefined);
  const minItems = $derived(typeof record?.["minItems"] === "number" ? record["minItems"] : 0);
  const maxItems = $derived(typeof record?.["maxItems"] === "number" ? record["maxItems"] : Infinity);
</script>

{#if cls.kind === "object"}
  {#if root}
    <div class="wx-flow-fields" data-field-path={path}>
      {#each Object.entries(properties) as [key, propSchema] (key)}
        <RecursiveField
          schema={propSchema}
          value={recordValue[key] ?? null}
          path={childPointer(path, key)}
          name={key}
          required={requiredSet.has(key)}
          {disabled}
          {readOnly}
          {errors}
          {onChange}
        />
      {/each}
      {#if error !== ""}
        <p class="wx-flow-error" data-field-error={path} role="alert">{error}</p>
      {/if}
    </div>
  {:else}
    <fieldset class="wx-flow-group" data-field-path={path} data-field-kind="object">
      <legend>{label}{#if required}<span aria-hidden="true"> *</span>{/if}</legend>
      {#if help !== ""}<p class="wx-flow-help">{help}</p>{/if}
      <div class="wx-flow-fields">
        {#each Object.entries(properties) as [key, propSchema] (key)}
          <RecursiveField
            schema={propSchema}
            value={recordValue[key] ?? null}
            path={childPointer(path, key)}
            name={key}
            required={requiredSet.has(key)}
            {disabled}
            {readOnly}
            {errors}
            {onChange}
          />
        {/each}
      </div>
      {#if error !== ""}
        <p class="wx-flow-error" data-field-error={path} role="alert">{error}</p>
      {/if}
    </fieldset>
  {/if}
{:else if cls.kind === "array"}
  <fieldset class="wx-flow-group" data-field-path={path} data-field-kind="array">
    <legend>{label}{#if required}<span aria-hidden="true"> *</span>{/if}</legend>
    {#if help !== ""}<p class="wx-flow-help">{help}</p>{/if}
    <div class="wx-flow-array">
      {#each itemKeys as key, index (key)}
        {@const item = items[index]}
        {#if item !== undefined}
          <div class="wx-flow-array-item" data-array-item={index}>
            <div class="wx-flow-array-content">
              <RecursiveField
                schema={itemSchema}
                value={item}
                path={`${path}/${index}`}
                name={`${label} ${index + 1}`}
                {disabled}
                {readOnly}
                {errors}
                {onChange}
              />
            </div>
            {#if !locked && items.length > minItems}
              <Button
                label="删除"
                size="sm"
                variant="ghost"
                disabled={locked}
                actions={{ action: () => removeItem(index) }}
              />
            {/if}
          </div>
        {/if}
      {/each}
    </div>
    {#if !locked && items.length < maxItems}
      <Button
        label="添加一项"
        size="sm"
        variant="ghost"
        actions={{ action: addItem }}
      />
    {/if}
    {#if error !== ""}
      <p class="wx-flow-error" data-field-error={path} role="alert">{error}</p>
    {/if}
  </fieldset>
{:else if cls.kind === "null"}
  <div data-field-path={path} data-field-kind="null">
    <Field {label} {help} {required}>
      <p class="wx-flow-null">（无可填内容）</p>
    </Field>
  </div>
{:else if cls.kind === "boolean"}
  <div class="wx-flow-bool" data-field-path={path} data-field-kind="boolean">
    <CheckBox
      label={label}
      value={boolValue}
      disabled={locked}
      actions={{ change: (context) => update(context?.value === true) }}
    />
    {#if error !== ""}
      <p class="wx-flow-error" data-field-error={path} role="alert">{error}</p>
    {:else if help !== ""}
      <p class="wx-flow-help">{help}</p>
    {/if}
  </div>
{:else}
  <div class="wx-flow-field" data-field-path={path} data-field-kind={cls.kind}>
    <Field {label} {help} {error} {required}>
      {#if cls.kind === "const"}
        {#if typeof cls.constValue === "string"}
          <TextField
            value={String(cls.constValue)}
            readOnly
            disabled={locked}
            required={required}
          />
        {:else if typeof cls.constValue === "number"}
          <NumberField
            value={cls.constValue}
            integer={Number.isInteger(cls.constValue)}
            readOnly
            disabled={locked}
            required={required}
          />
        {:else if typeof cls.constValue === "boolean"}
          <CheckBox value={cls.constValue} label={label} disabled />
        {:else}
          <Textarea value={JSON.stringify(cls.constValue)} readOnly disabled={locked} rows={3} />
        {/if}
      {:else if cls.kind === "enum"}
        <ChoicePicker
          options={[...(cls.enumValues ?? [])]}
          value={stringValue}
          disabled={locked}
          actions={{ change: (context) => update(typeof context?.value === "string" ? context.value : "") }}
        />
      {:else if cls.kind === "number" || cls.kind === "integer"}
        <NumberField
          value={numberValue}
          integer={cls.kind === "integer"}
          min={minimum}
          max={maximum}
          required={required}
          readOnly={readOnly}
          disabled={disabled}
          actions={{ change: (context) => update(typeof context?.value === "number" ? context.value : 0) }}
        />
      {:else if cls.kind === "fallback"}
        <Textarea
          value={stringValue}
          rows={3}
          required={required}
          readOnly={readOnly}
          disabled={disabled}
          actions={{ change: (context) => update(typeof context?.value === "string" ? context.value : "") }}
        />
      {:else}
        <TextField
          value={stringValue}
          required={required}
          readOnly={readOnly}
          disabled={disabled}
          minLength={minLength}
          maxLength={maxLength}
          actions={{ change: (context) => update(typeof context?.value === "string" ? context.value : "") }}
        />
      {/if}
    </Field>
  </div>
{/if}

<style>
  .wx-flow-fields { display: flex; flex-direction: column; gap: var(--wx-space-3); min-width: 0; }
  .wx-flow-group { margin: 0; padding: 0; border: 0; min-width: 0; }
  .wx-flow-group > legend {
    margin-bottom: var(--wx-space-1); padding: 0; color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm); font-weight: var(--wx-font-weight-medium);
  }
  .wx-flow-help, .wx-flow-null { margin: 0; color: var(--wx-color-muted); font-size: var(--wx-font-size-xs); }
  .wx-flow-error {
    margin: var(--wx-space-1) 0 0; color: var(--wx-color-danger-text);
    font-size: var(--wx-font-size-xs);
  }
  .wx-flow-array { display: flex; flex-direction: column; gap: var(--wx-space-2); }
  .wx-flow-array-item { display: flex; align-items: flex-start; gap: var(--wx-space-2); }
  .wx-flow-array-content { flex: 1 1 auto; min-width: 0; }
  .wx-flow-bool { display: flex; flex-direction: column; gap: var(--wx-space-1); }
</style>
