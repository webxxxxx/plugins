<script lang="ts">
  import Column from "../components/Column.svelte";
  import Text from "../components/Text.svelte";
  import TextField from "../components/TextField.svelte";

  let data = $state({ "name": "WebXUI" });
</script>

<Column data-wx-id="root" gap={16} padding={24}>
  <Text data-wx-id="home-title" text="WebXUI" variant="body" />
  <TextField data-wx-id="home-name" label="名称" bind:value={data.name} />
</Column>
