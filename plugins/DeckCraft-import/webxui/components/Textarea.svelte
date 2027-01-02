<script lang="ts">
  import TextField from "./TextField.svelte";
  import type { BoxProps, FlexItemProps } from "./layout";

  let {
    value = $bindable(""),
    rows = 3,
    ...rest
  }: {
    value?: string;
    label?: string;
    placeholder?: string;
    rows?: number;
    maxLength?: number;
    minLength?: number;
    disabled?: boolean;
    readOnly?: boolean;
    required?: boolean;
    name?: string;
    autocomplete?: string;
    helperText?: string;
    error?: string;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();
</script>

<TextField {...rest} bind:value multiline {rows} />
