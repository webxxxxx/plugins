// 子会话历史加载：session_view 默认只返回尾部帧，子会话首次加载按 offset 向前补齐，
// 后续刷新只合并新尾帧；独立模块避免继续增大已超预算的 agent.js。

const CHILD_PAGE_SIZE = 80;
const CHILD_MAX_PAGES = 200;

function messagesFrom(data) {
  return Array.isArray(data?.messages) ? data.messages : [];
}

function messageOffset(data, fallback) {
  const value = Number(data?.messages_offset);
  return Number.isFinite(value) && value >= 0 ? value : fallback;
}

async function viewPage(ui, sessionId, args = {}) {
  const raw = await ui.invoke(
    'session_view',
    { session_id: sessionId, ...args },
    { timeoutMs: 30000 },
  );
  return JSON.parse(raw);
}

/** 用最新尾帧替换旧完整历史的尾部；发现缺口或历史回退时返回 null，交给调用方全量重载。 */
export function mergeChildMessages(previous, latest) {
  if (!Array.isArray(previous) || previous.length === 0) return null;
  const messages = messagesFrom(latest);
  const offset = messageOffset(latest, 0);
  const total = Number(latest?.messages_total ?? messages.length);
  if (!Number.isFinite(total) || total < previous.length) return null;
  if (offset > previous.length) return null;
  return [...previous.slice(0, offset), ...messages];
}

/** 从最新尾帧出发按 offset 向前补齐历史，返回带完整 messages 的视图数据。 */
export async function completeChildHistory(ui, sessionId, latest, options = {}) {
  const pageSize = Math.max(1, Number(options.pageSize) || CHILD_PAGE_SIZE);
  const maxPages = Math.max(1, Number(options.maxPages) || CHILD_MAX_PAGES);
  let messages = messagesFrom(latest);
  let offset = messageOffset(latest, 0);
  let pages = 1;
  while (offset > 0 && pages < maxPages) {
    const start = Math.max(0, offset - pageSize);
    const older = await viewPage(ui, sessionId, {
      offset: start,
      limit: offset - start,
    });
    const olderMessages = messagesFrom(older);
    const nextOffset = messageOffset(older, start);
    if (olderMessages.length === 0 || nextOffset >= offset) break;
    messages = [...olderMessages, ...messages];
    offset = nextOffset;
    pages += 1;
  }
  return {
    ...latest,
    messages,
    messages_offset: offset,
    pages,
  };
}

export function createChildSessionLoader({
  ui,
  view,
  paintMessages,
  updateChrome,
  renderChatTabs,
  captureMessageViewState,
  restoreMessageViewState,
  showError,
}) {
  const completeSessions = new Set();
  return async function loadChildSession(id) {
    try {
      const latest = await viewPage(ui, id);
      const previous = view.childMessages.get(id);
      let data = latest;
      let messages = messagesFrom(latest);
      if (completeSessions.has(id) && Array.isArray(previous) && previous.length > 0) {
        const merged = mergeChildMessages(previous, latest);
        if (merged) messages = merged;
        else {
          data = await completeChildHistory(ui, id, latest);
          messages = messagesFrom(data);
          if (messageOffset(data, 0) === 0) completeSessions.add(id);
        }
      } else {
        data = await completeChildHistory(ui, id, latest);
        messages = messagesFrom(data);
        if (messageOffset(data, 0) === 0) completeSessions.add(id);
      }
      const fingerprint = JSON.stringify(messages);
      const previousVersion = view.childMessageVersions.get(id);
      view.childMessages.set(id, messages);
      const currentTab = view.childTabs.find((item) => item.id === id);
      const title =
        (currentTab?.title && currentTab.title !== id ? currentTab.title : data.title) || id;
      view.childTitles.set(id, title);
      view.childUserTimes.set(
        id,
        Array.isArray(data.user_message_times) ? data.user_message_times : [],
      );
      view.childLastUserAt.set(id, data.last_user_at ?? null);
      if (currentTab) {
        currentTab.title = title;
        currentTab.running = Boolean(data.running);
      }
      if (view.activeTab === id) {
        const alreadyPainted = view.childPaintedId === id;
        const changed = !alreadyPainted || previousVersion !== fingerprint;
        if (changed) {
          const savedState = alreadyPainted ? captureMessageViewState() : null;
          paintMessages(messages, id, { autoScroll: false });
          view.childPaintedId = id;
          view.childMessageVersions.set(id, fingerprint);
          restoreMessageViewState(savedState);
        }
        updateChrome();
      }
      renderChatTabs();
    } catch (error) {
      showError(`读取子会话失败：${error.message ?? error}`);
    }
  };
}
