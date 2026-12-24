// Agent 会话页 controller（WebXUI App Runtime）。
// 规则：页面只通过 controller intent 发送操作；会话/运行状态在 viewModel；
// 真实 RPC/SSE 只经 #154 capability transport，不在页面模块监听 DOM/RPC。
import { getExtensionBridge } from "./extensions/bridge.mjs";
import {
  errorMessage,
  normalizeAttachments,
  parseJson,
  parseLocalCommand,
  processView,
  textOf,
  toTranscriptMessages,
} from "./controller/message-view.mjs";
import { createFileController } from "./controller/files.mjs";
import { createPanelController } from "./controller/panel.mjs";
import { createQueueController } from "./controller/queue.mjs";
import { createSettingsController } from "./controller/settings.mjs";
import { latestSuggestionCall } from "./suggestions.mjs";
import { createTasksController } from "./controller/tasks.mjs";

/**
 * 创建会话 controller。
 * effects 由 App Runtime 注入（真实实现走 #154 CapabilityRuntime + pluginUI transport）。
 */
export async function createChatController(context) {
  const { viewModel, effects, signal, reportError, resolvePanel } = context;
  let messages = [];
  let sessions = [];
  let projects = [];
  let running = false;
  let streamingId = null;
  let streamingReasoning = "";
  let streamingText = "";
  let streamingTools = [];
  let streamingStartedAt = 0;
  let streamSeq = 0;
  let refreshVersion = 0;
  let sessionId = "";
  let workspace = "";
  let selectedProject = "";
  let model = "";
  let modelSelection = { provider: null, model: "", reasoning_effort: null };
  let activePreset = "";
  let agentMode = "workspace_write";
  let modelCatalog = null;
  let presetOptions = null;
  let subagentChildren = [];
  let subagentPending = [];
  let historyTurns = [];
  let childTabs = [];
  let activeTab = "main";
  let childMessages = {};
  let stopRequested = false;
  let runSeq = 0;
  let runDoneSeq = 0;
  let messagesOffset = 0;
  let messagesTotal = 0;
  let loadingOlder = false;
  let rawMessages = [];
  let mainQuestionOrdinals = [];
  let mainUserPrompts = [];
  let draft = "";
  let hasPendingSelections = false;
  let historyHasMore = false;
  let historyLoading = false;
  let download = null;
  let downloadSeq = 0;
  let toolbarMenu = { name: "", seq: 0 };
  let usage = null;
  let turnStats = [];
  let contextTokens = 0;
  let contextWindow = 0;
  let compactionThreshold = 0;
  let contextPolicy = null;
  let compactions = [];
  let contextMaintenance = [];
  let contextSavings = null;
  let error = "";
  let pendingApprovals = [];
  let disposed = false;
  let subscription = null;

  const write = (path, value) => viewModel.set(path, value);
  const fileController = createFileController({
    invoke: (name, input) => invoke(name, input),
    publish: () => publish(),
    fail: (cause) => fail(cause),
    getSessionId: () => sessionId,
  });
  const tasksController = createTasksController({
    invoke: (name, input) => invoke(name, input),
    publish: () => publish(),
    fail: (cause) => fail(cause),
    getSessionId: () => sessionId,
    refresh: () => refresh(),
  });
  const queueController = createQueueController({
    invoke: (name, input) => invoke(name, input),
    publish: () => publish(),
    isDisposed: () => disposed,
    fail: (cause) => fail(cause),
    sendPrompt: (payload, options) => send(payload, options),
    appendLocalMessage: (role, content) => appendLocalMessage(role, content),
    getRunning: () => running,
  });
  const panelController = createPanelController({
    invoke: (name, input) => invoke(name, input),
    publish: () => publish(),
    isDisposed: () => disposed,
    reportError: (cause) => fail(cause),
    sendPrompt: (payload, options) => send(payload, options),
    getSelectedProject: () => selectedProject,
    getSessionId: () => sessionId,
    resolvePanel: (pluginId) => resolvePanel(pluginId),
    setDraft: (value) => {
      draft = value;
    },
    setFilePreview: (value) => fileController.setFilePreview(value),
    resetSessionView: () => resetSessionView(),
    refresh: () => refresh(),
  });
  const settingsController = createSettingsController({
    invoke: (name, input) => invoke(name, input),
    publish: () => publish(),
    isDisposed: () => disposed,
    refresh: () => refresh(),
    refreshProjectState: () => refreshProjectState(),
    onExtensionsChanged: () => panelController.dropInactivePanel(),
    setExtensionState: (extensions) => getExtensionBridge()?.setExtensionState(extensions),
  });
  function producedFilesActive() {
    const bridge = getExtensionBridge();
    if (bridge === null || typeof bridge.isExtensionActive !== "function") return true;
    return ["agent/produced-files", "agent-test/produced-files"].some((id) =>
      bridge.isExtensionActive(id),
    );
  }

  const publish = () => {
    if (disposed) return;
    const bridge = getExtensionBridge();
    const displayMessages = activeTab === "main" ? messages : childMessages[activeTab] ?? [];
    const displayTurns = activeTab === "main" ? historyTurns : [];
    const visibleMessages = producedFilesActive()
      ? displayMessages
      : displayMessages.map((message) => {
          if (
            message === null ||
            typeof message !== "object" ||
            !("producedFiles" in message)
          ) {
            return message;
          }
          const next = { ...message };
          delete next.producedFiles;
          return next;
        });
    write("/messages", messages);
    write("/displayMessages", visibleMessages);
    write("/displayTurns", displayTurns);
    write("/hasMoreMessages", activeTab === "main" && messagesOffset > 0);
    write("/loadingOlder", loadingOlder);
    write("/draft", draft);
    write("/hasPendingSelections", hasPendingSelections);
    write("/panelExtensions", panelController.extensionsList());
    write("/panel", panelController.snapshot());
    write("/notice", panelController.noticeText());
    write("/download", download);
    write("/toolbarMenu", toolbarMenu);
    write("/activeTab", activeTab);
    write("/tabReadOnly", activeTab !== "main");
    write("/childTabs", childTabs);
    write("/subagentChildren", subagentChildren);
    write("/subagentPending", subagentPending);
    write("/historyTurns", historyTurns);
    write("/suggestions", latestSuggestionCall(rawMessages));
    const queued = queueController.displayList();
    write("/queuedPrompts", queued);
    write("/queuedCount", queued.length);
    write(
      "/composerPlaceholder",
      running && queued.length > 0
        ? "Cmd/Ctrl+Enter 插话发送全部排队消息"
        : "输入指令，Enter 发送，Shift+Enter 换行",
    );
    write("/filePreview", fileController.snapshot());
    write("/fileTabs", fileController.tabs());
    write("/fileActiveKey", fileController.activeFileKey());
    write("/usage", usage);
    write("/turnStats", turnStats);
    write("/contextTokens", contextTokens);
    write("/contextWindow", contextWindow);
    write("/compactionThreshold", compactionThreshold);
    write("/contextPolicy", contextPolicy);
    write("/compactions", compactions);
    write("/contextMaintenance", contextMaintenance);
    write("/contextSavings", contextSavings);
    const tasksSnapshot = tasksController.snapshot();
    write("/backgroundTasks", tasksSnapshot.backgroundTasks);
    write("/backgroundJobs", tasksSnapshot.backgroundJobs);
    write("/backgroundRunningCount", tasksSnapshot.backgroundRunningCount);
    write("/jobOutputs", tasksSnapshot.jobOutputs);
    write("/sessions", sessions);
    write("/projects", projects);
    write("/running", running);
    write("/sessionId", sessionId);
    write("/workspace", workspace);
    write("/selectedProject", selectedProject);
    write("/model", model);
    write("/modelSelection", modelSelection);
    write("/activePreset", activePreset);
    write("/agentMode", agentMode);
    write("/modelCatalog", modelCatalog);
    write("/presetOptions", presetOptions);
    write("/error", error);
    write("/pendingApprovals", pendingApprovals);
    write("/settingsOpen", settingsController.isOpen());
    write("/settings", settingsController.snapshot());
    bridge?.updateContext({
      sessionId: activeTab === "main" ? sessionId : activeTab,
      workspace,
      readOnly: activeTab !== "main",
    });
  };

  function applyInteractionMessages(targetSession, list, offset, ordinals = null) {
    const bridge = getExtensionBridge();
    if (bridge === null) return;
    bridge.interactions.applyMessages(
      targetSession,
      Array.isArray(list) ? list : [],
      Number(offset) || 0,
      ordinals ?? null,
    );
  }

  function fail(cause) {
    const message = errorMessage(cause);
    error = message;
    publish();
    return message;
  }

  async function invoke(name, input) {
    return parseJson(await effects.invoke(name, input, { signal }));
  }

  function resetSessionView() {
    streamingId = null;
    streamingReasoning = "";
    streamingText = "";
    streamingTools = [];
    streamingStartedAt = 0;
    childTabs = [];
    activeTab = "main";
    childMessages = {};
    pendingApprovals = [];
    loadingOlder = false;
    stopRequested = false;
    queueController.reset();
    fileController.reset();
    historyHasMore = false;
    historyLoading = false;
    rawMessages = [];
    mainQuestionOrdinals = [];
    mainUserPrompts = [];
    hasPendingSelections = false;
  }

  async function ensureHistoryTurns() {
    if (historyLoading || !historyHasMore || sessionId === "") return;
    const oldestMessageTurn = messages.reduce((oldest, message) => {
      if (typeof message.turn !== "number") return oldest;
      return oldest === null || message.turn < oldest ? message.turn : oldest;
    }, null);
    if (oldestMessageTurn === null) return;
    const targetSession = sessionId;
    let guard = 0;
    historyLoading = true;
    try {
      while (historyHasMore && sessionId === targetSession && guard < 50) {
        const oldestTurn = Number(historyTurns[0]?.turn);
        const beforeTurn = Number.isFinite(oldestTurn)
          ? oldestTurn
          : oldestMessageTurn + 1;
        if (Number.isFinite(oldestTurn) && oldestTurn <= oldestMessageTurn) break;
        const data = await invoke("history_turns", {
          session_id: targetSession,
          before_turn: beforeTurn,
          limit: 20,
        });
        if (disposed || sessionId !== targetSession) return;
        if (data === null || typeof data !== "object") break;
        const incoming = Array.isArray(data.turns) ? data.turns : [];
        const byTurn = new Map();
        for (const turn of historyTurns) {
          const value = Number(turn?.turn);
          if (Number.isFinite(value)) byTurn.set(value, turn);
        }
        for (const turn of incoming) {
          const value = Number(turn?.turn);
          if (Number.isFinite(value)) byTurn.set(value, turn);
        }
        historyTurns = [...byTurn.values()].sort(
          (left, right) => Number(left?.turn ?? 0) - Number(right?.turn ?? 0),
        );
        historyHasMore = data.has_more === true;
        if (incoming.length === 0) {
          historyHasMore = false;
          break;
        }
        guard += 1;
      }
    } catch (cause) {
      if (!disposed && sessionId === targetSession) {
        error = cause instanceof Error ? cause.message : String(cause);
      }
    } finally {
      historyLoading = false;
    }
  }

  async function refresh() {
    const version = ++refreshVersion;
    const data = await invoke("state", {});
    if (disposed || version !== refreshVersion) return;
    if (data === null || typeof data !== "object") {
      throw new Error("state capability 返回格式错误");
    }
    if (Array.isArray(data.messages)) {
      rawMessages = data.messages;
      if (Array.isArray(data.user_prompts)) mainUserPrompts = data.user_prompts;
      if (Array.isArray(data.turn_stats)) turnStats = data.turn_stats;
      messages = toTranscriptMessages(
        data.messages,
        data.messages_offset,
        data.user_turns_before,
        data.user_attachments,
        mainUserPrompts,
        turnStats,
      );
    }
    if (data.messages_offset !== undefined) messagesOffset = Number(data.messages_offset) || 0;
    if (data.messages_total !== undefined) messagesTotal = Number(data.messages_total) || 0;
    if (Array.isArray(data.sessions)) sessions = data.sessions;
    if (Array.isArray(data.projects)) projects = data.projects;
    if (typeof data.session_id === "string") sessionId = data.session_id;
    if (typeof data.workspace === "string") workspace = data.workspace;
    if ("selected_project" in data) {
      selectedProject = typeof data.selected_project === "string" ? data.selected_project : "";
    } else if (typeof data.project === "string") {
      selectedProject = data.project;
    }
    if (typeof data.model === "string") model = data.model;
    if (data.model_selection !== null && typeof data.model_selection === "object") {
      modelSelection = data.model_selection;
    } else {
      modelSelection = { ...modelSelection, model };
    }
    if (typeof data.active_preset === "string") activePreset = data.active_preset;
    if (typeof data.agent_mode === "string") agentMode = data.agent_mode;
    if (typeof data.running === "boolean") running = data.running;
    if (Array.isArray(data.pending_approvals)) pendingApprovals = data.pending_approvals;
    if (data.subagent_children !== null && typeof data.subagent_children === "object") {
      subagentChildren = Array.isArray(data.subagent_children.children)
        ? data.subagent_children.children
        : [];
      subagentPending = Array.isArray(data.subagent_children.pending)
        ? data.subagent_children.pending
        : [];
    }
    if (data.history_turns !== null && typeof data.history_turns === "object") {
      historyTurns = Array.isArray(data.history_turns.turns) ? data.history_turns.turns : [];
      historyHasMore = data.history_turns.has_more === true;
    }
    if (Array.isArray(data.question_ordinals)) mainQuestionOrdinals = data.question_ordinals;
    applyInteractionMessages(sessionId, rawMessages, messagesOffset, mainQuestionOrdinals);
    if (data.usage !== null && typeof data.usage === "object") usage = data.usage;
    if (data.context_tokens !== undefined) contextTokens = Number(data.context_tokens) || 0;
    if (data.context_window !== undefined) contextWindow = Number(data.context_window) || 0;
    if (data.compaction_threshold !== undefined) {
      compactionThreshold = Number(data.compaction_threshold) || 0;
    }
    if (data.context_policy !== null && typeof data.context_policy === "object") {
      contextPolicy = data.context_policy;
    }
    if (Array.isArray(data.compactions)) compactions = data.compactions;
    if (Array.isArray(data.context_maintenance)) contextMaintenance = data.context_maintenance;
    if (data.context_savings !== null && typeof data.context_savings === "object") {
      contextSavings = data.context_savings;
    }
    tasksController.applyState(data.background_tasks);
    if (running) {
      streamingId = messages.at(-1)?.role === "assistant" ? messages.at(-1).id : streamingId;
    }
    await ensureHistoryTurns();
    if (disposed || version !== refreshVersion) return;
    error = "";
    publish();
  }

  async function refreshProjectState() {
    await refresh();
    return settingsController.refreshIfOpen();
  }

  function appendLocalMessage(role, content, status) {
    const id = `local-${role}-${++streamSeq}`;
    const startsStreaming = role === "assistant" && status === "streaming";
    if (startsStreaming) streamingStartedAt = Date.now();
    messages = [
      ...messages,
      {
        id,
        role,
        content,
        ...(status === undefined ? {} : { status }),
        ...(startsStreaming ? { startedAt: streamingStartedAt } : {}),
      },
    ];
    if (startsStreaming) {
      streamingId = id;
      streamingReasoning = "";
      streamingText = "";
      streamingTools = [];
    }
    publish();
    return id;
  }

  function updateStreaming() {
    if (streamingId === null) {
      appendLocalMessage("assistant", streamingText, "streaming");
      return;
    }
    const process = processView(streamingReasoning, streamingTools);
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      return {
        ...message,
        content: streamingText,
        ...(streamingReasoning === "" ? {} : { reasoning: streamingReasoning }),
        ...(streamingTools.length === 0 ? {} : { toolCalls: streamingTools }),
        ...(streamingStartedAt > 0 ? { startedAt: streamingStartedAt } : {}),
        ...(process === undefined ? {} : { process }),
      };
    });
    publish();
  }

  function settleStreaming() {
    if (streamingId === null) return;
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      const { status: _status, ...rest } = message;
      return rest;
    });
    streamingId = null;
    streamingReasoning = "";
    streamingText = "";
    streamingTools = [];
    streamingStartedAt = 0;
    publish();
  }

  function settleStreamingWithoutPublish() {
    if (streamingId === null) return;
    messages = messages.map((message) => {
      if (message.id !== streamingId) return message;
      const { status: _status, ...rest } = message;
      return rest;
    });
    streamingId = null;
    streamingReasoning = "";
    streamingText = "";
    streamingTools = [];
    streamingStartedAt = 0;
  }

  async function executeLocalCommand(command, rawText) {
    if (command.name === "help") {
      appendLocalMessage(
        "assistant",
        "可用命令：/clear /compact /export [json] /rewind /retry /new /model /help /skill:<name>",
      );
      return;
    }
    if (command.name === "new") {
      const project = selectedProject;
      await invoke("session_new", project === "" ? {} : { project });
      resetSessionView();
      await refresh();
      return;
    }
    if (command.name === "model") {
      toolbarMenu = { name: "model", seq: toolbarMenu.seq + 1 };
      publish();
      return;
    }
    if (command.name === "export") {
      const format = command.arg === "json" ? "json" : "markdown";
      const data = await invoke("session_export", {
        ...(sessionId === "" ? {} : { session_id: sessionId }),
        format,
      });
      if (data === null || typeof data !== "object") {
        throw new Error("会话导出返回格式错误");
      }
      const filename =
        textOf(data.filename) || `${sessionId || "session"}.${format === "json" ? "json" : "md"}`;
      download = {
        seq: ++downloadSeq,
        name: filename,
        mime: format === "json" ? "application/json" : "text/markdown",
        text: textOf(data.content),
      };
      publish();
      appendLocalMessage("assistant", `已导出会话：${filename}`);
      return;
    }
    if (command.name === "compact") {
      if (running) throw new Error("当前会话正在运行，请先停止或等待完成");
      running = true;
      runSeq += 1;
      error = "";
      publish();
      appendLocalMessage("assistant", "", "streaming");
      try {
        if (sessionId === "") await refresh();
        await invoke("chat", { prompt: "/compact" });
        publish();
      } catch (cause) {
        running = false;
        settleStreaming();
        throw cause;
      }
      return;
    }
    if (command.name === "rewind") {
      if (running) throw new Error("当前会话正在运行，请先停止或等待完成");
      const turns = messages.reduce(
        (max, message) =>
          typeof message.turn === "number" && message.turn > max ? message.turn : max,
        0,
      );
      if (turns <= 0) throw new Error("没有可回退的用户回合");
      await invoke("session_rewind", { session_id: sessionId, turn: turns });
      streamingId = null;
      streamingReasoning = "";
      streamingText = "";
      streamingTools = [];
      streamingStartedAt = 0;
      await refresh();
      return;
    }
    if (command.name === "retry") {
      if (running) throw new Error("当前会话正在运行，请先停止或等待完成");
      await invoke("retry_turn", { session_id: sessionId });
      running = true;
      runSeq += 1;
      error = "";
      publish();
      await refresh();
      running = true;
      publish();
      return;
    }
    throw new Error(`未知命令：${rawText}`);
  }

  function handleEvent(event) {
    if (disposed || event === null || typeof event !== "object") return;
    if (event.type === "transport_reset") {
      void refresh().catch(reportError);
      return;
    }
    if (event.type === "transcript") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      if (typeof event.session_id === "string" && event.session_id !== "") sessionId = event.session_id;
      if (typeof event.running === "boolean") running = event.running;
      if (Array.isArray(event.messages)) {
        if (Array.isArray(event.turn_stats)) turnStats = event.turn_stats;
        messages = toTranscriptMessages(
          event.messages,
          event.messages_offset,
          event.user_turns_before,
          event.user_attachments,
          mainUserPrompts,
          turnStats,
        );
        if (event.messages_offset !== undefined) {
          messagesOffset = Number(event.messages_offset) || 0;
        }
        if (event.messages_total !== undefined) messagesTotal = Number(event.messages_total) || 0;
        streamingId = null;
        streamingReasoning = "";
        streamingText = "";
        streamingTools = [];
        streamingStartedAt = 0;
      }
      publish();
      return;
    }
    if (event.type === "state") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      if (Array.isArray(event.turn_stats)) turnStats = event.turn_stats;
      if (event.running === false) {
        // 终止后后端先发 turn_done，再发 state(running:false)；若本地已开始
        // 下一轮（runSeq > runDoneSeq），忽略上一轮迟到的 state 避免清掉运行态。
        if (running && runSeq > runDoneSeq) return;
        if (running) {
          running = false;
          publish();
        }
        queueController.drainIfPending();
        return;
      }
      if (typeof event.running === "boolean") {
        running = event.running;
        publish();
      }
      return;
    }
    if (event.type === "session_title") {
      const id = textOf(event.session_id);
      const title = textOf(event.title).trim();
      if (id === "" || title === "") return;
      sessions = sessions.map((session) =>
        textOf(session?.id) === id ? { ...session, title } : session,
      );
      publish();
      return;
    }
    if (event.type === "job_settled") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const job = event.job;
      if (job !== null && typeof job === "object") {
        tasksController.applySettledJob(job);
        publish();
      }
      return;
    }
    if (event.type === "turn_done") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const stoppedByUser = stopRequested;
      stopRequested = false;
      running = false;
      runDoneSeq = runSeq;
      if (Array.isArray(event.messages)) {
        rawMessages = event.messages;
        if (Array.isArray(event.turn_stats)) turnStats = event.turn_stats;
        messages = toTranscriptMessages(
          event.messages,
          event.messages_offset,
          event.user_turns_before,
          event.user_attachments,
          mainUserPrompts,
          turnStats,
        );
        if (event.messages_offset !== undefined) {
          messagesOffset = Number(event.messages_offset) || 0;
        }
        if (event.messages_total !== undefined) messagesTotal = Number(event.messages_total) || 0;
        if (Array.isArray(event.question_ordinals)) mainQuestionOrdinals = event.question_ordinals;
        applyInteractionMessages(
          sessionId,
          rawMessages,
          messagesOffset,
          mainQuestionOrdinals,
        );
      } else {
        settleStreamingWithoutPublish();
      }
      streamingId = null;
      streamingReasoning = "";
      streamingText = "";
      streamingTools = [];
      streamingStartedAt = 0;
      publish();
      void refresh().catch(reportError);
      if (!stoppedByUser) queueController.scheduleDrain();
      return;
    }
    if (event.type === "agent_event") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const inner = event.event ?? {};
      if (inner.type === "text_delta") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        streamingText += textOf(inner.delta);
        updateStreaming();
        return;
      }
      if (inner.type === "reasoning_delta") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        streamingReasoning += textOf(inner.delta);
        updateStreaming();
        return;
      }
      if (inner.type === "tool_call_finished") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        const name = textOf(inner.name ?? inner.tool_name) || "tool";
        const args =
          typeof inner.arguments === "string"
            ? inner.arguments
            : JSON.stringify(inner.arguments ?? {});
        streamingTools = [...streamingTools, { name, arguments: args }];
        updateStreaming();
        return;
      }
      if (inner.type === "tool_call_started" || inner.type === "tool_call_completed") {
        if (streamingId === null) appendLocalMessage("assistant", "", "streaming");
        updateStreaming();
        return;
      }
      if (inner.type === "cancelled") {
        // 真实后端随后还会发外层 turn_done 与 state(running:false)；这里只做
        // 展示收尾，不提前结束运行，也不得触发队列自动发送。
        stopRequested = true;
        const last = messages.at(-1);
        if (last?.role === "assistant" && last.status === "streaming") {
          messages = messages.map((message) => {
            if (message.id !== last.id) return message;
            return {
              ...message,
              content: message.content === "" ? "已停止" : message.content,
            };
          });
          publish();
        }
        return;
      }
      if (inner.type === "turn_finished") return;
      if (inner.type === "subagent_started") {
        const sessionRef = textOf(inner.session_id);
        const prompt = textOf(inner.prompt);
        const name = textOf(inner.name);
        if (prompt === "") return;
        const exists = subagentPending.some(
          (item) =>
            (sessionRef !== "" && textOf(item?.session_id) === sessionRef) ||
            textOf(item?.prompt) === prompt,
        );
        if (!exists) {
          subagentPending = [
            ...subagentPending,
            {
              id: sessionRef,
              session_id: sessionRef,
              name,
              prompt,
              title: name || prompt,
              label: name || prompt,
              status: "running",
            },
          ];
          publish();
        }
        return;
      }
      if (inner.type === "refusal") {
        const text = textOf(inner.text);
        if (text !== "") appendLocalMessage("assistant", `模型拒绝：${text}`);
        return;
      }
      if (inner.type === "error" || inner.type === "model_error") {
        running = false;
        settleStreaming();
        fail(textOf(inner.message || inner.error) || "运行失败");
        return;
      }
      if (inner.type === "model_done") return;
      if (inner.type === "usage") {
        if (inner.session_usage !== null && typeof inner.session_usage === "object") {
          usage = inner.session_usage;
          publish();
        }
        return;
      }
      if (inner.type === "compaction") {
        compactions = [...compactions, inner];
        if (typeof inner.tokens_after === "number") contextTokens = inner.tokens_after;
        publish();
        return;
      }
      if (inner.type === "context_maintenance") {
        contextMaintenance = [...contextMaintenance, inner].slice(-50);
        if (typeof inner.tokens_after === "number") contextTokens = inner.tokens_after;
        publish();
        return;
      }
      return;
    }
    if (event.type === "approval_request") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const request = event.request ?? event;
      const toolCallId = textOf(request.tool_call_id);
      if (toolCallId === "" || pendingApprovals.some((item) => textOf(item.tool_call_id) === toolCallId)) return;
      pendingApprovals = [...pendingApprovals, request];
      publish();
      return;
    }
    if (event.type === "approval_timeout") {
      if (event.session_id && sessionId && textOf(event.session_id) !== sessionId) return;
      const toolCallId = textOf(event.tool_call_id);
      pendingApprovals = pendingApprovals.filter((item) => textOf(item.tool_call_id) !== toolCallId);
      publish();
    }
  }

  function clearDraftIf(text) {
    if (draft.trim() !== "" && draft.trim() === text.trim()) draft = "";
  }

  async function send(payload, options = {}) {
    if (activeTab !== "main" && options.fromQueue !== true) {
      return { accepted: false, reason: "tab-readonly" };
    }
    const text = textOf(payload?.text);
    const rawAttachments = Array.isArray(payload?.attachments) ? payload.attachments : [];
    if (!options.fromQueue) {
      const command = parseLocalCommand(text);
      if (command !== null) {
        try {
          await executeLocalCommand(command, text);
          clearDraftIf(text);
          publish();
          return { accepted: true };
        } catch (cause) {
          return { accepted: false, error: fail(cause) };
        }
      }
    }
    const interactionSystem = getExtensionBridge()?.interactions ?? null;
    const interactionResponses =
      options.fromQueue === true
        ? []
        : interactionSystem?.collectResponses(sessionId) ?? [];
    if (running) {
      if (interactionResponses.length > 0) {
        return {
          accepted: false,
          error: fail("当前回合运行中，请等待结束后再提交选择"),
        };
      }
      if (text.trim() === "" && rawAttachments.length === 0) {
        return { accepted: false, reason: "empty" };
      }
      queueController.enqueue(text, rawAttachments);
      if (options.fromQueue !== true) clearDraftIf(text);
      publish();
      return { accepted: true, queued: true };
    }
    refreshVersion += 1;
    const attachments = normalizeAttachments(payload?.attachments);
    if (
      text.trim() === "" &&
      attachments.length === 0 &&
      interactionResponses.length === 0
    ) {
      return { accepted: false, reason: "empty" };
    }
    running = true;
    runSeq += 1;
    error = "";
    publish();
    appendLocalMessage("user", text.trim() === "" && interactionResponses.length > 0 ? "[交互选择]" : text);
    appendLocalMessage("assistant", "", "streaming");
    try {
      if (sessionId === "") await refresh();
      const uploaded = [];
      for (const attachment of attachments) {
        const file = Array.isArray(payload.attachments)
          ? payload.attachments.find((item) => item && item.id === attachment.id)
          : undefined;
        const result = await invoke("attachment_upload", {
          session_id: sessionId,
          name: attachment.name,
          mime: attachment.type,
          data_base64: typeof file?.dataBase64 === "string" ? file.dataBase64 : "",
        });
        if (result?.attachment !== undefined) uploaded.push(result.attachment);
      }
      await invoke("chat", {
        prompt: text,
        ...(uploaded.length === 0 ? {} : { attachments: uploaded }),
        ...(interactionResponses.length === 0
          ? {}
          : { interaction_responses: interactionResponses }),
      });
      if (options.fromQueue !== true) clearDraftIf(text);
      if (interactionResponses.length > 0 && interactionSystem !== null) {
        interactionSystem.markAnswered(sessionId, interactionResponses);
        hasPendingSelections = interactionSystem.hasPendingSelections(sessionId);
        publish();
      } else {
        publish();
      }
      return { accepted: true };
    } catch (cause) {
      running = false;
      settleStreaming();
      const message = fail(cause);
      return { accepted: false, error: message };
    }
  }

  async function handle(intent, payload) {
    if (intent === "send") return send(payload);
    try {
      const settingsResult = await settingsController.handle(intent, payload);
      if (settingsResult !== null) return settingsResult;
      const panelResult = await panelController.handle(intent, payload);
      if (panelResult !== null) return panelResult;
      const fileResult = await fileController.handle(intent, payload);
      if (fileResult !== null) return fileResult;
      const tasksResult = await tasksController.handle(intent, payload);
      if (tasksResult !== null) return tasksResult;
      const queueResult = await queueController.handle(intent, payload);
      if (queueResult !== null) return queueResult;
      if (intent === "stop") {
        stopRequested = true;
        try {
          await invoke("cancel", {});
          return { accepted: true };
        } catch (cause) {
          stopRequested = false;
          throw cause;
        }
      }
      if (intent === "approve" || intent === "deny") {
        const toolCallId = textOf(payload.tool_call_id);
        const decision =
          intent === "deny" || textOf(payload.decision) === "deny" ? "deny" : "approve";
        const response = {
          tool_call_id: toolCallId,
          session_id: textOf(payload.session_id) || sessionId,
          decision,
          ...(payload.remember === true ? { remember: true } : {}),
        };
        await invoke("approve", response);
        pendingApprovals = pendingApprovals.filter((item) => textOf(item.tool_call_id) !== toolCallId);
        publish();
        return { accepted: true };
      }
      if (intent === "sessionSelect") {
        await invoke("session_switch", { session_id: textOf(payload.session_id) });
        resetSessionView();
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionNew") {
        const project = textOf(payload?.project) || selectedProject;
        const title = textOf(payload?.title).trim();
        await invoke("session_new", {
          ...(project === "" ? {} : { project }),
          ...(title === "" ? {} : { title }),
        });
        resetSessionView();
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionPin") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_pin", { session_id: target, pinned: payload?.pinned === true });
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionRename") {
        const target = textOf(payload?.session_id);
        const title = textOf(payload?.title).trim();
        if (target === "" || title === "") {
          return { accepted: false, error: fail("缺少 session_id 或标题") };
        }
        await invoke("session_rename", { session_id: target, title });
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionArchive") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_archive", { session_id: target });
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionUnarchive") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_unarchive", { session_id: target });
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionFork") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_fork", { session_id: target });
        resetSessionView();
        await refresh();
        return { accepted: true };
      }
      if (intent === "sessionDelete") {
        const target = textOf(payload?.session_id);
        if (target === "") return { accepted: false, error: fail("缺少 session_id") };
        await invoke("session_delete", { session_id: target });
        if (target === sessionId) resetSessionView();
        await refresh();
        return { accepted: true };
      }
      if (intent === "stateRefresh") {
        await refresh();
        return { accepted: true };
      }
      if (
        intent === "loadMore"
      ) {
        if (loadingOlder || messagesOffset <= 0 || sessionId === "") {
          return { accepted: false, reason: "no-more" };
        }
        const requestedSession = sessionId;
        const requestedOffset = messagesOffset;
        const requestedVersion = refreshVersion;
        loadingOlder = true;
        publish();
        try {
          const start = Math.max(0, requestedOffset - 80);
          const data = await invoke("session_view", {
            session_id: requestedSession,
            offset: start,
            limit: requestedOffset - start,
          });
          if (
            disposed ||
            requestedVersion !== refreshVersion ||
            requestedSession !== sessionId ||
            requestedOffset !== messagesOffset
          ) {
            loadingOlder = false;
            publish();
            return { accepted: false, reason: "stale" };
          }
          const olderRaw = Array.isArray(data?.messages) ? data.messages : [];
          if (Array.isArray(data?.user_prompts)) mainUserPrompts = data.user_prompts;
          const older = toTranscriptMessages(
            olderRaw,
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
            mainUserPrompts,
            turnStats,
          );
          const nextOffset = Number(data?.messages_offset ?? start);
          messages = [...older, ...messages];
          rawMessages = [...olderRaw, ...rawMessages];
          messagesOffset = Number.isFinite(nextOffset) ? nextOffset : start;
          if (typeof data?.messages_total === "number") messagesTotal = data.messages_total;
          if (Array.isArray(data?.question_ordinals)) {
            mainQuestionOrdinals = data.question_ordinals;
          }
          applyInteractionMessages(
            sessionId,
            rawMessages,
            messagesOffset,
            mainQuestionOrdinals,
          );
          await ensureHistoryTurns();
          loadingOlder = false;
          publish();
          return { accepted: true };
        } catch (cause) {
          loadingOlder = false;
          publish();
          return { accepted: false, error: fail(cause) };
        }
      }
      if (intent === "subagentOpen") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少子会话 id") };
        const data = await invoke("session_view", { session_id: id });
        childMessages = {
          ...childMessages,
          [id]: toTranscriptMessages(
            Array.isArray(data?.messages) ? data.messages : [],
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
            data?.user_prompts,
          ),
        };
        applyInteractionMessages(
          id,
          Array.isArray(data?.messages) ? data.messages : [],
          Number(data?.messages_offset) || 0,
          data?.question_ordinals ?? null,
        );
        const title = textOf(payload?.title) || textOf(data?.title) || id;
        childTabs = childTabs.some((tab) => tab.id === id)
          ? childTabs.map((tab) => (tab.id === id ? { ...tab, title } : tab))
          : [...childTabs, { id, title }];
        activeTab = id;
        fileController.deactivate();
        publish();
        return { accepted: true };
      }
      if (intent === "subagentClose") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少子会话 id") };
        childTabs = childTabs.filter((tab) => tab.id !== id);
        const next = { ...childMessages };
        delete next[id];
        childMessages = next;
        if (activeTab === id) activeTab = "main";
        publish();
        return { accepted: true };
      }
      if (intent === "tabSelect") {
        const tab = textOf(payload?.tab);
        if (tab === "main") {
          fileController.deactivate();
          activeTab = "main";
          applyInteractionMessages(
            sessionId,
            rawMessages,
            messagesOffset,
            mainQuestionOrdinals,
          );
          publish();
          return { accepted: true };
        }
        if (!childTabs.some((entry) => entry.id === tab)) {
          return { accepted: false, error: fail("子会话标签不存在") };
        }
        const data = await invoke("session_view", { session_id: tab });
        childMessages = {
          ...childMessages,
          [tab]: toTranscriptMessages(
            Array.isArray(data?.messages) ? data.messages : [],
            data?.messages_offset,
            data?.user_turns_before,
            data?.user_attachments,
            data?.user_prompts,
          ),
        };
        applyInteractionMessages(
          tab,
          Array.isArray(data?.messages) ? data.messages : [],
          Number(data?.messages_offset) || 0,
          data?.question_ordinals ?? null,
        );
        activeTab = tab;
        fileController.deactivate();
        publish();
        return { accepted: true };
      }
      if (intent === "optionsLoad") {
        const [catalog, presetsData] = await Promise.all([
          invoke("provider_catalog", {}),
          invoke("presets_list", {}),
        ]);
        modelCatalog = catalog;
        presetOptions =
          presetsData !== null &&
          typeof presetsData === "object" &&
          Array.isArray(presetsData.presets)
            ? presetsData.presets
            : [];
        publish();
        return { accepted: true };
      }
      if (intent === "sessionSetOptions") {
        const patch = {};
        for (const key of [
          "auto_approve",
          "mode",
          "provider",
          "model",
          "reasoning_effort",
        ]) {
          if (payload !== null && typeof payload === "object" && key in payload) {
            patch[key] = payload[key];
          }
        }
        const response = await invoke("session_set_options", {
          ...(sessionId === "" ? {} : { session_id: sessionId }),
          ...patch,
        });
        if (response !== null && typeof response === "object") {
          if (response.model_selection !== null && typeof response.model_selection === "object") {
            modelSelection = response.model_selection;
          }
          if (typeof response.model === "string") model = response.model;
          if (typeof response.mode === "string") agentMode = response.mode;
        }
        publish();
        return { accepted: true };
      }
      if (intent === "presetActivate") {
        const id = textOf(payload?.id);
        if (id === "") return { accepted: false, error: fail("缺少预设 id") };
        await invoke("preset_activate", { id });
        activePreset = id;
        await refresh();
        return { accepted: true };
      }
      if (intent === "projectSelect") {
        selectedProject = textOf(payload?.name);
        publish();
        return { accepted: true };
      }
      if (intent === "projectReveal") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: fail("缺少项目名称") };
        await invoke("project_reveal", { name });
        return { accepted: true };
      }
      if (intent === "projectRename") {
        const name = textOf(payload?.name);
        const newName = textOf(payload?.new_name).trim();
        if (name === "" || newName === "") {
          return { accepted: false, error: fail("缺少项目名称") };
        }
        await invoke("project_rename", { name, new_name: newName });
        await refreshProjectState();
        return { accepted: true };
      }
      if (intent === "projectDelete") {
        const name = textOf(payload?.name);
        if (name === "") return { accepted: false, error: fail("缺少项目名称") };
        await invoke("project_delete", { name });
        await refreshProjectState();
        return { accepted: true };
      }
      if (intent === "change") {
        draft = textOf(payload?.text);
        publish();
        return { accepted: true };
      }
      if (["quote", "complete", "attach", "attachError", "removeAttachment", "cancelUpload", "retryUpload"].includes(intent)) {
        return { accepted: true };
      }
      return { accepted: false, reason: "unknown-intent" };
    } catch (cause) {
      const message = intent.startsWith("settings") ? settingsController.fail(cause) : fail(cause);
      return { accepted: false, error: message };
    }
  }

  const extensionBridge = getExtensionBridge();
  let producedFilesEnabled = producedFilesActive();
  const extensionUnsubscribe =
    typeof extensionBridge?.subscribe === "function"
      ? extensionBridge.subscribe(() => {
          const next = producedFilesActive();
          if (next === producedFilesEnabled) return;
          producedFilesEnabled = next;
          publish();
        })
      : null;
  const interactionUnsubscribe =
    extensionBridge?.interactions.store.subscribe(() => {
      const next = extensionBridge.interactions.hasPendingSelections(
        activeTab === "main" ? sessionId : activeTab,
      );
      if (next !== hasPendingSelections) {
        hasPendingSelections = next;
        publish();
      }
    }) ?? null;
  publish();
  await refresh();
  subscription = effects.subscribe("agent.events", undefined, handleEvent, { signal });
  write("/ready", true);
  return {
    async handle(intent, payload) {
      return handle(intent, payload);
    },
    async dispose() {
      disposed = true;
      queueController.clearDrain();
      extensionUnsubscribe?.();
      interactionUnsubscribe?.();
      await subscription?.dispose?.();
      subscription = null;
    },
  };
}
