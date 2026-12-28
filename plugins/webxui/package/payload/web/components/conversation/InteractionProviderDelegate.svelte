<script lang="ts">
  import { setContext } from "svelte";
  import type { InteractionProviderProps } from "../../service/interactions/types";
  import type { InteractionProvider } from "../../service/interactions/types";
  import { INTERACTION_PROVIDER_GUARD } from "./interaction-context";

  let {
    provider,
    interaction,
    selected,
    disabled = false,
    submitting = false,
    actions,
    context,
  }: {
    provider: InteractionProvider;
    interaction: unknown;
    selected: readonly string[];
    disabled?: boolean;
    submitting?: boolean;
    actions?: InteractionProviderProps["actions"];
    context?: InteractionProviderProps["context"];
  } = $props();

  setContext(INTERACTION_PROVIDER_GUARD, true);
  const Provider = $derived(provider.component);
</script>

<Provider {interaction} {selected} {disabled} {submitting} {actions} {context} />
