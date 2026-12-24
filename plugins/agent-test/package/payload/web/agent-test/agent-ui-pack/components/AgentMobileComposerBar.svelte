<script lang="ts">
  import { getMobileState, setMobileState, subscribeMobile } from "./mobile-state.ts";

  let composerOpen = $state(false);
  let ignoreScrollUntil = 0;

  $effect(() => {
    composerOpen = getMobileState().composerOpen;
    return subscribeMobile(() => {
      composerOpen = getMobileState().composerOpen;
    });
  });

  $effect(() => {
    if (!composerOpen) return;
    if (typeof window.matchMedia !== "function") return;
    if (!window.matchMedia("(max-width: 760px)").matches) return;
    const collapse = (event: Event): void => {
      if (performance.now() < ignoreScrollUntil) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target === null || target.closest(".wx-transcript") === null) return;
      setMobileState({ composerOpen: false });
    };
    document.addEventListener("wheel", collapse, true);
    document.addEventListener("touchmove", collapse, true);
    return () => {
      document.removeEventListener("wheel", collapse, true);
      document.removeEventListener("touchmove", collapse, true);
    };
  });

  function openComposer(): void {
    ignoreScrollUntil = performance.now() + 500;
    setMobileState({ composerOpen: true });
    requestAnimationFrame(() => {
      document.querySelector<HTMLTextAreaElement>(".wx-composer textarea")?.focus();
    });
  }
</script>

<div class="agent-mobile-composer-bar" data-open={composerOpen ? "true" : "false"}>
  <button type="button" class="agent-mobile-composer-trigger" onclick={openComposer}>
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M4 20h4l10-10-4-4L4 16v4ZM13.5 6.5l4 4" />
    </svg>
    <span>开始输入</span>
  </button>
</div>
