<script lang="ts">
  const ICONS: Record<string, string> = {
    settings:
      "M12 15.5A3.5 3.5 0 1 0 12 8.5a3.5 3.5 0 0 0 0 7ZM19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1 1.55V21a2 2 0 1 1-4 0v-.09a1.7 1.7 0 0 0-1.11-1.55 1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.7 1.7 0 0 0 .34-1.87 1.7 1.7 0 0 0-1.55-1H3a2 2 0 1 1 0-4h.09a1.7 1.7 0 0 0 1.55-1.11 1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.7 1.7 0 0 0 1.87.34h.08A1.7 1.7 0 0 0 10 3.09V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1 1.55 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.7 1.7 0 0 0-.34 1.87v.08A1.7 1.7 0 0 0 20.91 10H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1Z",
    layers: "M12 2l9 5-9 5-9-5 9-5ZM3 12l9 5 9-5M3 17l9 5 9-5",
    folder: "M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6Z",
    folderOpen: "M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v2H3V6ZM3 10h18l-2 9H5l-2-9Z",
    folderPlus: "M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6ZM12 11v5M9.5 13.5h5",
    plus: "M12 5v14M5 12h14",
    close: "M6 6l12 12M18 6L6 18",
    check: "M20 6L9 17l-5-5",
    edit: "M4 20h4l10-10-4-4L4 16v4ZM13.5 6.5l4 4",
    trash: "M4 7h16M9 7V4h6v3M7 7l1 13h8l1-13M10 11v6M14 11v6",
    handoff: "M5 12h14M13 6l6 6-6 6",
    map: "M3 6l6-3 6 3 6-3v15l-6 3-6-3-6 3V6ZM9 3v15M15 6v15",
    mapPin: "M20 10c0 6-8 12-8 12S4 16 4 10a8 8 0 1 1 16 0ZM12 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    target: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z",
    alert: "M12 3 2 21h20L12 3ZM12 9v5M12 17h.01",
    note: "M4 4h16v16H4zM8 8h8M8 12h8M8 16h5",
    taskList: "M3 6l2 2 3-4M11 6h9M3 12l2 2 3-4M11 12h9M3 18l2 2 3-4M11 18h7",
    compact: "M4 9h16M4 15h16M9 4l3 5 3-5M9 20l3-5 3 5",
    search: "M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16ZM21 21l-4.35-4.35",
    pin: "M9 3h6l-1 7 4 4H6l4-4-1-7ZM12 14v7",
    branch: "M6 3v12M6 21v-6M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6M18 6a3 3 0 1 0-6 0v6a3 3 0 0 1-3 3H6",
    archive: "M3 4h18v4H3zM5 8v11h14V8M9 12h6",
    users: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75",
    more: "M5 12a1 1 0 1 0 2 0 1 1 0 0 0-2 0M11 12a1 1 0 1 0 2 0 1 1 0 0 0-2 0M17 12a1 1 0 1 0 2 0 1 1 0 0 0-2 0",
    refresh: "M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6",
    download: "M12 3v12M7 10l5 5 5-5M5 21h14",
    chat: "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2ZM8 9h8M8 13h5",
    chevronDown: "M6 9l6 6 6-6",
    arrowUp: "M12 19V5M5 12l7-7 7 7",
  };
  let { name, size = 14 }: { name: string; size?: number } = $props();
  const path = $derived(ICONS[name] ?? ICONS.layers);
</script>

<svg
  viewBox="0 0 24 24"
  width={size}
  height={size}
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  aria-hidden="true"
><path d={path} /></svg>
