// 工具输出渲染与运行中回填：从 agent.js 抽出的共享逻辑。

import { renderMarkdown } from './agent-markdown.js';

export function appendToolOutputSection(body, message, toolName) {
  const divider = document.createElement('div');
  divider.className = 'agent-tool-divider';
  const label = document.createElement('div');
  label.className = 'agent-tool-io-label';
  label.textContent = toolName === 'Skill' ? '技能正文' : '输出';
  const content = document.createElement('div');
  content.className = 'agent-tool-content';
  content.innerHTML = renderMarkdown(message.content);
  body.append(divider, label, content);
}

export function findLatestToolResult(messages, toolCallId) {
  if (!Array.isArray(messages) || !toolCallId) return null;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (message?.role === 'tool' && message.tool_call_id === toolCallId) return message;
  }
  return null;
}

export async function hydrateLiveToolOutput({
  view,
  toolCallId,
  toolName,
  invoke,
  appendOutput,
}) {
  const card = view.liveToolCards?.get(toolCallId);
  if (!card || card._liveOutputApplied) return;
  card._liveOutputApplied = true;
  const sessionId = view.sessionId;
  for (const delay of [0, 150]) {
    if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
    if (view.sessionId !== sessionId || !card.isConnected) return;
    try {
      const raw = await invoke('session_state', { session_id: sessionId }, { timeoutMs: 30000 });
      const data = JSON.parse(raw);
      const message = findLatestToolResult(data.messages, toolCallId);
      if (!message) continue;
      if (view.sessionId === sessionId && card.isConnected) appendOutput(card, message, toolName);
      return;
    } catch {
      // 保留 turn_done 历史重绘兜底。
    }
  }
}
