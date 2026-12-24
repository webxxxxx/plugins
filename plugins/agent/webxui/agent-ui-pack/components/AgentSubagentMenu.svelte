<script lang="ts">
import AgentIcon from "./AgentIcon.svelte";
type Item = Record<string, unknown>;
let { subagentChildren = [], subagentPending = [], actions = {} }: { subagentChildren?: readonly Item[]; subagentPending?: readonly Item[]; actions?: { subagentOpen?: (payload: Record<string, unknown>) => void } } = $props();
let menuOpen = $state(false);
const subagentCount = $derived(subagentChildren.length + subagentPending.length);
function titleOf(item: Item): string { return String(item.title ?? item.name ?? item.prompt ?? item.id ?? "子会话"); }
function openChild(item: Item) { const id = String(item.id ?? item.session_id ?? ""); if (id === "") return; menuOpen = false; actions.subagentOpen?.({ id, title: titleOf(item) }); }
</script>
<div class="agent-subagent-host">
<button type="button" class="agent-header-icon agent-header-subagents" aria-label="查看子会话" title="查看子会话" aria-expanded={menuOpen} onclick={() => (menuOpen = !menuOpen)}><AgentIcon name="users" size={18} /><span class="agent-header-count">{subagentCount}</span></button>
{#if menuOpen}
<div class="agent-header-menu" role="menu" aria-label="子会话列表">
{#each subagentPending as item (String(item.prompt ?? item.title ?? ""))}<button type="button" role="menuitem" disabled>{titleOf(item)}（运行中）</button>{/each}
{#each subagentChildren as item (String(item.id ?? ""))}<button type="button" role="menuitem" onclick={() => openChild(item)}>{titleOf(item)}</button>{/each}
{#if subagentCount === 0}<p>暂无子会话</p>{/if}
</div>
{/if}
</div>
