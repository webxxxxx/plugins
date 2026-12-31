<script lang="ts">
  import { pages } from "./pages";
  import { router } from "./router.svelte";

  const Page = $derived(pages[router.page]);
</script>

{#if Page}
  <Page />
{:else if router.page}
  <main style="min-height: 100vh; display: grid; place-items: center; padding: 24px; color: #475467; font: 14px/1.7 system-ui, sans-serif">
    未找到页面：{router.page}
  </main>
{/if}
