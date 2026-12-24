<script lang="ts">
  import { getMobileState, setMobileState, subscribeMobile } from "./mobile-state.ts";

  let sidebarOpen = $state(false);
  $effect(() => {
    sidebarOpen = getMobileState().sidebarOpen;
    return subscribeMobile(() => {
      sidebarOpen = getMobileState().sidebarOpen;
    });
  });

  function toggle(): void {
    if (sidebarOpen) {
      setMobileState({ sidebarOpen: false });
      return;
    }
    setMobileState({ sidebarOpen: true, composerOpen: false });
  }
</script>

<button
  type="button"
  class="agent-mobile-sidebar-toggle"
  aria-label={sidebarOpen ? "隐藏工作区" : "显示工作区"}
  title={sidebarOpen ? "隐藏工作区" : "显示工作区"}
  aria-expanded={sidebarOpen}
  onclick={toggle}
>
  {#if sidebarOpen}
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  {:else}
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M4 4h16v16H4zM9 4v16" />
    </svg>
  {/if}
</button>
