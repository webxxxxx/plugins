<script lang="ts">
  let { download = null }: { download?: Record<string, unknown> | null } = $props();
  let lastSeq = -1;

  $effect(() => {
    const seq = Number(download?.seq ?? -1);
    if (!Number.isFinite(seq) || seq === lastSeq) return;
    if (typeof document === "undefined" || typeof download?.text !== "string") return;
    lastSeq = seq;
    const blob = new Blob([download.text], {
      type: String(download.mime ?? "text/plain;charset=utf-8"),
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = String(download.name ?? "session.md");
    document.body.append(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
  });
</script>
