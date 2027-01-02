// UI DOM 回归测试：用 headless Edge/Chrome 打开真实 agent.js + 桩 plugin-ui。
// 运行：node plugins/agent/tests/ui-dom.test.mjs
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { ICON_PATHS } from "../package/payload/web/agent-icons.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const webDir = path.join(root, 'package/payload/web');
const TEST_TMP = path.join(root, 'target', 'test-tmp');

const homeHtml = fs.readFileSync(path.join(webDir, 'index.html'), 'utf8');
const homeSources = {
  'index.html': homeHtml,
  'agent.css': fs.readFileSync(path.join(webDir, 'agent.css'), 'utf8'),
  'agent.js': fs.readFileSync(path.join(webDir, 'agent.js'), 'utf8'),
  'agent-icons.js': fs.readFileSync(path.join(webDir, 'agent-icons.js'), 'utf8'),
  'agent-task-summary.js': fs.readFileSync(path.join(webDir, 'agent-task-summary.js'), 'utf8'),
  'agent-preset-tools.js': fs.readFileSync(path.join(webDir, 'agent-preset-tools.js'), 'utf8'),
  'agent-managed-session.js': fs.readFileSync(path.join(webDir, 'agent-managed-session.js'), 'utf8'),
  'agent-flow-requests.js': fs.readFileSync(path.join(webDir, 'agent-flow-requests.js'), 'utf8'),
  'agent-toast.js': fs.readFileSync(path.join(webDir, 'agent-toast.js'), 'utf8'),
};
for (const id of [
  'root', 'shell', 'sidebar', 'brand_row', 'brand_icon', 'brand_text', 'new_session',
  'session_list', 'sidebar_footer', 'sidebar_divider', 'main', 'header', 'title_col',
  'session_title', 'status_text', 'header_actions', 'compact_button', 'refresh_button',
  'header_divider', 'messages_scroll', 'messages', 'composer', 'input_row', 'prompt_input',
  'send_button', 'managed_open_todo', 'flow_requests',
]) {
  assert.ok(homeHtml.includes(`data-agent-id="${id}"`), `index.html 缺少首页钩子 ${id}`);
}
assert.ok(homeHtml.includes('href="agent.css"'), 'index.html 未加载 agent.css');
assert.ok(homeHtml.includes('src="agent.js"'), 'index.html 未加载 agent.js');
for (const [name, source] of Object.entries(homeSources)) {
  assert.doesNotMatch(
    source,
    /data-a2ui-id|data-wx-theme|wx-text-content|svelte-/,
    `${name} 仍含 WebXUI 生成物或适配代码`,
  );
}
assert.doesNotMatch(homeSources['agent.js'], /window\.setInterval\(/);
assert.doesNotMatch(homeHtml, /WebXUI|class="[^"]*\bwx-/, 'index.html 仍依赖 WebXUI');
assert.match(
  homeSources['agent.js'],
  /configure\('managed_open_todo', 'inbox'/,
  'Flow 待办按钮必须使用独立 inbox 图标',
);
assert.doesNotMatch(
  homeSources['agent.js'],
  /configure\('managed_open_todo', 'taskList'/,
  'Flow 待办按钮不能再复用 Deck 的 taskList 图标',
);
assert.notEqual(ICON_PATHS.inbox, ICON_PATHS.taskList);
assert.notEqual(ICON_PATHS.inbox, ICON_PATHS['icons/deck.svg']);

function findBrowser() {
  const candidates = [
    process.env.BROWSER,
    'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
    'C:/Program Files/Google/Chrome/Application/chrome.exe',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome',
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ].filter(Boolean);
  return candidates.find((candidate) => fs.existsSync(candidate));
}

function makeStub({ state, filePreview, filePreviewError, subagentChildren, backgroundTasks, jobsOutput, status, presets, historyOlder, historyOlderDelay, historyTurns, fileSuggest, slashSuggestions, sessionSearch, mcpList, extensions, preferences, chatError, panelToken, panelTokenError, sessionView, projectsList, directoryListings, sessionNew, uploadError, presetToolOptions, flowRequests }) {
  const sessionSearchValue = sessionSearch ?? null;
  const presetToolOptionsValue = presetToolOptions ?? {
    ok: true,
    host_catalog_available: true,
    host_tool_limit: 16,
    warnings: [],
    host_tools: [],
    tool_groups: [],
    builtin_tools: [],
  };
  const preferencesValue = preferences ?? { suggestionsEnabled: true };
  const mcpListValue = mcpList ?? { ok: true, servers: [], core_servers: [], projects: ['proj-a'] };
  const panelTokenValue = panelToken ?? { token: 'tok', url: '/plugin-ui/deck/tok/', expiresIn: 3600 };
  const projectsListValue = projectsList ?? {
    ok: true,
    root: 'D:/work',
    projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
  };
  const directoryListingsValue = directoryListings ?? {};
  const extensionsValue = extensions ?? {
    ok: true,
    protocol: 1,
    revision: 1,
    types: [
      { id: 'content', label: '内容渲染', description: '', permissions: [] },
      { id: 'panel', label: '面板', description: '', permissions: ['context.read'] },
    ],
    extensions: [
      {
        id: 'agent/produced-files',
        pluginId: 'agent',
        extensionId: 'produced-files',
        title: '产出文件列表',
        description: '',
        type: 'content',
        typeLabel: '内容渲染',
        entry: 'extensions/produced-files/index.js',
        permissions: [],
        source: { kind: 'builtin', pluginId: 'agent' },
        enabled: true,
        status: 'active',
        reason: null,
        configurable: false,
      },
      {
        id: 'agent/mermaid',
        pluginId: 'agent',
        extensionId: 'mermaid',
        title: 'Mermaid 图表',
        description: '',
        type: 'content',
        typeLabel: '内容渲染',
        entry: 'extensions/mermaid/index.js',
        permissions: [],
        source: { kind: 'builtin', pluginId: 'agent' },
        enabled: true,
        status: 'active',
        reason: null,
        configurable: false,
      },
      {
        id: 'agent/formula',
        pluginId: 'agent',
        extensionId: 'formula',
        title: '公式',
        description: '',
        type: 'content',
        typeLabel: '内容渲染',
        entry: 'extensions/formula/index.js',
        permissions: [],
        source: { kind: 'builtin', pluginId: 'agent' },
        enabled: true,
        status: 'active',
        reason: null,
        configurable: false,
      },
      {
        id: 'agent/question',
        pluginId: 'agent',
        extensionId: 'question',
        title: '提问选项',
        description: '',
        type: 'interactive',
        typeLabel: '交互',
        entry: 'extensions/question/index.js',
        permissions: [],
        source: { kind: 'builtin', pluginId: 'agent' },
        enabled: true,
        status: 'active',
        reason: null,
        configurable: false,
      },
    ],
    warnings: [],
  };
  return `const now = Date.now();
const state = ${JSON.stringify({ ...state, user_message_times: [Date.now()], last_user_at: Date.now() })};
const filePreview = ${JSON.stringify(filePreview ?? null)};
const sessionViewDefault = ${JSON.stringify(sessionView ?? null)};
const subagentChildren = ${JSON.stringify(subagentChildren ?? { ok: true, children: [], pending: [] })};
const backgroundTasks = ${JSON.stringify(backgroundTasks ?? { ok: true, tasks: [], jobs: [] })};
const jobsOutput = ${JSON.stringify(jobsOutput ?? '')};
const status = ${JSON.stringify(status ?? null)};
const presets = ${JSON.stringify(presets ?? null)};
const presetToolOptionsValue = ${JSON.stringify(presetToolOptionsValue)};
const historyOlder = ${JSON.stringify(historyOlder ?? null)};
  const historyOlderDelay = ${JSON.stringify(historyOlderDelay ?? 0)};
const flowRequestsValue = ${JSON.stringify(flowRequests ?? [])};
const fileSuggest = ${JSON.stringify(fileSuggest ?? null)};
const slashSuggestions = ${JSON.stringify(slashSuggestions ?? null)};
const filePreviewError = ${JSON.stringify(filePreviewError ?? null)};
const sessionSearch = ${JSON.stringify(sessionSearchValue)};
const mcpList = ${JSON.stringify(mcpListValue)};
const extensionsState = ${JSON.stringify(extensionsValue)};
const preferences = ${JSON.stringify(preferencesValue)};
const chatError = ${JSON.stringify(chatError ?? null)};
const panelToken = ${JSON.stringify(panelTokenValue)};
const panelTokenError = ${JSON.stringify(panelTokenError ?? null)};
const projectsListValue = ${JSON.stringify(projectsListValue)};
const directoryListingsValue = ${JSON.stringify(directoryListingsValue)};
const sessionNewEnabled = ${JSON.stringify(Boolean(sessionNew))};
const uploadError = ${JSON.stringify(uploadError ?? null)};
let backgroundCleared = false;
let sessionNewSeq = 0;
export function pluginUI() {
  return {
    async uploadBlob(file) {
      globalThis.__uploadedBlobs = [
        ...(globalThis.__uploadedBlobs ?? []),
        { name: file.name, size: file.size, type: file.type },
      ];
      if (uploadError) throw new Error(uploadError);
      return { id: 'sha256:' + 'a'.repeat(64), size: file.size };
    },
    blobArg(id) {
      return { $blob: id };
    },
    async invoke(name, args = {}) {
      globalThis.__pluginCalls = [...(globalThis.__pluginCalls ?? []), name];
      globalThis.__pluginArgs = [...(globalThis.__pluginArgs ?? []), { name, args }];
      if (name === 'state' || name === 'sessions_list') return JSON.stringify(globalThis.__stateOverride ?? state);
      if (name === 'attachment_upload') {
        globalThis.__attachmentUploadArgs = args;
        return JSON.stringify({
          ok: true,
          attachment: {
            name: args.name,
            path: 'attachments/' + state.session_id + '/1-' + args.name,
            mime: args.mime,
            kind: String(args.mime || '').startsWith('image/') ? 'image' : 'other',
            size: 4,
          },
        });
      }
      if (name === 'preferences_get') return JSON.stringify(preferences);
      if (name === 'preferences_set') {
        if (typeof args.suggestionsEnabled === 'boolean') {
          preferences.suggestionsEnabled = args.suggestionsEnabled;
        }
        return JSON.stringify(preferences);
      }
      if (name === 'session_switch') {
        state.session_id = args.session_id;
        const target = (state.sessions ?? []).find((session) => session.id === args.session_id);
        if (target) {
          state.selected_project = target.project ?? null;
          state.project = target.project ?? null;
          if (target.workspace) state.session_workspace = target.workspace;
        }
        state.sessions = (state.sessions ?? []).map((session) => ({
          ...session,
          active: session.id === args.session_id,
        }));
        state.running = false;
        return JSON.stringify({ ok: true, session_id: args.session_id });
      }
      if (name === 'session_new') {
        if (!sessionNewEnabled) return JSON.stringify({ ok: true });
        sessionNewSeq += 1;
        const id = 'session-new-' + sessionNewSeq;
        const project = args.project ?? state.selected_project ?? state.project ?? null;
        const workspace =
          (state.projects ?? []).find((item) => item.name === project)?.path ??
          state.workspace ??
          '';
        state.sessions = [
          ...(state.sessions ?? []).map((session) => ({ ...session, active: false })),
          {
            id,
            title: args.title || '',
            archived: false,
            pinned: false,
            active: true,
            running: false,
            running_subagents: 0,
            subagent_count: 0,
            last_user_at: Date.now(),
            workspace,
            project,
          },
        ];
        state.session_id = id;
        state.project = project;
        state.selected_project = project;
        state.session_workspace = workspace;
        state.messages = [];
        state.running = false;
        return JSON.stringify({
          ok: true,
          session_id: id,
          project,
          workspace,
          reused: false,
        });
      }
      if (name === 'session_state') {
        const { sessions, projects, ...lightweightState } = globalThis.__stateOverride ?? state;
        return JSON.stringify(lightweightState);
      }
      if (name === 'status') {
        if (status && typeof status.running === 'boolean') {
          state.running = status.running;
        }
        return JSON.stringify({ ok: true, session_id: state.session_id, ...(status ?? {}) });
      }
      if (name === 'history_turns') {
        if (${JSON.stringify(historyTurns ?? null)}) {
          return JSON.stringify(${JSON.stringify(historyTurns ?? null)});
        }
        return JSON.stringify({ ok: true, turns: [], has_more: false });
      }
      if (name === 'subagent_children') return JSON.stringify(subagentChildren);
      if (name === 'background_tasks') {
        if (!backgroundCleared) return JSON.stringify(backgroundTasks);
        return JSON.stringify({
          ...backgroundTasks,
          tasks: (backgroundTasks.tasks ?? []).filter((task) => task.status === 'running'),
          jobs: (backgroundTasks.jobs ?? []).filter((job) => job.status === 'running' || job.status === 'stopping'),
        });
      }
      if (name === 'background_tasks_clear') {
        backgroundCleared = true;
        return JSON.stringify({ ok: true, removed_jobs: 1 });
      }
      if (name === 'jobs_output') return JSON.stringify({ ok: true, job: { output: jobsOutput } });
      if (name === 'session_set_options') {
        state.model_selection = {
          ...(state.model_selection ?? {}),
          provider: args.provider ?? state.model_selection?.provider,
          model: args.model ?? state.model_selection?.model,
          reasoning_effort: args.reasoning_effort ?? null,
        };
        state.model = state.model_selection.model;
        const modelWindows = { mock: 128000, 'mock-fast': 65536, 'mock-plain': 1000000 };
        const contextWindow = (modelWindows[state.model] ?? Number(state.context_window)) || 0;
        state.context_window = contextWindow;
        state.compaction_threshold = Math.round(contextWindow * 0.75);
        return JSON.stringify({
          ok: true,
          model_selection: state.model_selection,
          context_tokens: Number(state.context_tokens) || 0,
          context_window: state.context_window,
          compaction_threshold: state.compaction_threshold,
        });
      }
      if (name === 'presets_list') return JSON.stringify(presets ?? { ok: true, active: 'standard', model: 'mock', base_url: 'http://127.0.0.1:1/v1', presets: [{ id: 'standard', name: 'Standard', description: '沿用', builtin: true, active: true }], defaults: { model: 'mock', base_url: 'http://127.0.0.1:1/v1', skills_root: '', auto_approve: false, approval_timeout_secs: 300 } });
      if (name === 'preset_tool_options') return JSON.stringify(presetToolOptionsValue);
      if (name === 'provider_catalog') {
        return JSON.stringify({
          ok: true,
          default_provider: 'default',
          default_model: 'mock',
          providers: [{
            id: 'default',
            api_format: 'chat_completions',
            base_url: 'http://127.0.0.1:1/v1',
            default_model: 'mock',
            has_api_key: true,
            models: [
              { id: 'mock', name: 'Mock', effort_levels: ['low', 'high'], default_effort: 'high', source: 'manual' },
              { id: 'mock-fast', name: 'Mock Fast', effort_levels: ['high'], default_effort: 'high', source: 'manual' },
              { id: 'mock-plain', name: 'Mock Plain', effort_levels: [], default_effort: null, source: 'manual' },
            ],
          }],
        });
      }
      if (name === 'chat' && chatError) throw new Error(chatError);
      if (name === 'mcp_list') return JSON.stringify(mcpList);
      if (name === 'extensions_list' || name === 'extensions_refresh') {
        return JSON.stringify(extensionsState);
      }
      if (name === 'extensions_set_enabled') {
        const item = (extensionsState.extensions ?? []).find((entry) => entry.id === args.id);
        if (item) {
          item.enabled = Boolean(args.enabled);
          if (item.status === 'active' || item.status === 'disabled') {
            item.status = args.enabled ? 'active' : 'disabled';
          }
        }
        extensionsState.revision = Number(extensionsState.revision ?? 0) + 1;
        return JSON.stringify(extensionsState);
      }
      if (name === 'projects_list') return JSON.stringify(projectsListValue);
      if (name === 'project_select') {
        state.selected_project = args.name ?? null;
        return JSON.stringify({ ok: true, project: state.selected_project });
      }
      if (name === 'list_directories') {
        const key = typeof args.path === 'string' ? args.path : '';
        const listing = directoryListingsValue[key] ?? directoryListingsValue[''] ?? {
          path: key,
          parent: null,
          entries: [],
          truncated: false,
        };
        return JSON.stringify(listing);
      }
      if (name === 'project_create') {
        const location = typeof args.location === 'string' && args.location ? args.location : 'D:/work';
        return JSON.stringify({
          ok: true,
          project: { name: args.name, path: location.replace(/[\\\\/]+$/, '') + '/' + args.name },
        });
      }
      if (name === 'project_open') {
        const projectPath = String(args.path ?? '');
        const parts = projectPath.split(/[\\/]/).filter(Boolean);
        const name = parts.at(-1) ?? 'opened';
        const existing = (state.projects ?? []).some((project) => project.name === name);
        if (!existing) {
          state.projects = [
            ...(state.projects ?? []),
            { name, path: projectPath, session_count: 0 },
          ];
        }
        state.selected_project = name;
        projectsListValue.projects = state.projects;
        projectsListValue.selected_project = name;
        return JSON.stringify({
          ok: true,
          project: { name, path: projectPath },
        });
      }
      if (name === 'project_migrate') {
        const location = String(args.location ?? '').replace(/[\\\\/]+$/, '');
        return JSON.stringify({
          ok: true,
          project: { name: args.name, path: location + '/' + args.name },
        });
      }
      if (name === 'ungrouped_migrate') {
        const sep = String.fromCharCode(92);
        let location = String(args.location ?? '');
        while (location.endsWith('/') || location.endsWith(sep)) location = location.slice(0, -1);
        const workspaces = [];
        const seen = new Set();
        for (const session of state.sessions ?? []) {
          if (session.project) continue;
          let workspace = String(session.workspace ?? '');
          while (workspace.endsWith('/') || workspace.endsWith(sep)) workspace = workspace.slice(0, -1);
          if (!workspace || seen.has(workspace)) continue;
          seen.add(workspace);
          const namePart = workspace.split(sep).join('/').split('/').filter(Boolean).pop() || workspace;
          workspaces.push({ from: workspace, to: location + '/' + namePart });
        }
        return JSON.stringify({ ok: true, workspaces, projects: [] });
      }
      if (name === 'slash_suggestions') return JSON.stringify(slashSuggestions ?? { ok: true, commands: [], skills: [] });
      if (name === 'session_search') {
        return JSON.stringify(sessionSearch ?? { ok: true, sessions: [] });
      }
      if (name === 'file_preview') {
        if (filePreviewError) throw new Error(filePreviewError);
        return JSON.stringify(filePreview ?? { ok: false });
      }
      if (name === 'file_suggest') {
        const all = fileSuggest ?? [];
        const query = String(args.query ?? '').trim().toLowerCase();
        return JSON.stringify({
          ok: true,
          files: all.filter((file) => !query || String(file).toLowerCase().includes(query)),
        });
      }
      if (name === 'session_view') {
        if (globalThis.__sessionViewOverride) {
          return JSON.stringify(globalThis.__sessionViewOverride);
        }
        if (sessionViewDefault) return JSON.stringify(sessionViewDefault);
        if (historyOlder && args.session_id === state.session_id) {
          if (historyOlderDelay) await new Promise((r) => setTimeout(r, historyOlderDelay));
          return JSON.stringify({
            ok: true,
            session_id: state.session_id,
            messages: historyOlder.messages,
            messages_offset: historyOlder.messages_offset ?? 0,
            messages_total: historyOlder.messages_total ?? 60,
            user_turns_before: historyOlder.user_turns_before ?? 0,
            user_message_times: [Date.now()],
            last_user_at: Date.now(),
            running: false,
          });
        }
        return JSON.stringify({ ok: true, session_id: '42', title: '子代理任务', messages: [{ role: 'user', content: '子代理任务', tool_calls: [], tool_call_id: null, image_count: 0 }], user_message_times: [Date.now()], last_user_at: Date.now(), running: true });
      }
      return JSON.stringify({ ok: true });
    },
    async hostRequest(path, init = {}) {
      globalThis.__hostRequests = [...(globalThis.__hostRequests ?? []), { path, init }];
      if (path === '/api/v1/plugins/deck/ui-token' && init.method === 'POST') {
        if (panelTokenError) throw new Error(panelTokenError);
        return panelToken;
      }
      if (path === '/api/v1/plugins/webxui/ui-token' && init.method === 'POST') {
        return { token: 'flow-token', url: '/plugin-ui/webxui/flow-token/', expiresIn: 3600 };
      }
      if (path.startsWith('/api/v1/flow/requests?')) {
        return { requests: flowRequestsValue };
      }
      if (path === '/api/v1/flow/requests/answer' && init.method === 'POST') {
        globalThis.__flowAnswerBodies = [
          ...(globalThis.__flowAnswerBodies ?? []),
          JSON.parse(init.body),
        ];
        return { ok: true };
      }
      throw new Error('unexpected hostRequest: ' + path);
    },
    subscribe(handlers) { globalThis.__agentHandlers = [...(globalThis.__agentHandlers ?? []), handlers]; return { close() {} }; },
  };
}`;
}

const stateBase = {
  ok: true,
  session_id: 'session-1',
  workspace: 'D:\\work\\workspace',
  project: 'proj-a',
  selected_project: 'proj-a',
  model: 'mock',
  base_url: 'http://127.0.0.1:1/v1',
  api_key: 'config',
  auto_approve: false,
  session_auto_approve: null,
  agent_mode: 'workspace_write',
  active_preset: 'standard',
  reveal_supported: true,
  running: true,
  usage: null,
  projects: [{ name: 'proj-a', path: 'D:\\work\\proj-a', session_count: 1 }],
  sessions: [{ id: 'session-1', title: '运行中会话', archived: false, pinned: true, active: true, running: true, running_subagents: 1, subagent_count: 0, last_user_at: Date.now(), project: 'proj-a' }],
  user_prompts: [],
  user_attachments: [],
  compactions: [],
  pending_approvals: [],
  messages: [],
};

const stateMarkdown = {
  ...stateBase,
  running: false,
  sessions: [{ ...stateBase.sessions[0], running: false, running_subagents: 0 }],
  user_prompts: ['写 md'],
  messages: [
    { role: 'user', content: '写 md', tool_calls: [], tool_call_id: null, image_count: 0 },
    { role: 'assistant', content: '', tool_calls: [{ id: 'c1', name: 'write_file', arguments: '{"path":"test.md","content":"x"}' }], tool_call_id: null, image_count: 0 },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'c1', image_count: 0 },
    { role: 'assistant', content: '已写入 test.md。', tool_calls: [], tool_call_id: null, image_count: 0 },
  ],
};

const stateTrimmedTurn = {
  ...stateMarkdown,
  messages_offset: 3,
  messages_total: 9,
  user_turns_before: 1,
  user_prompts: ['上一轮', '生成图片'],
  messages: [
    { role: 'user', content: '生成图片', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: [{ id: 'c2', name: 'write_file', arguments: '{"path":"cat-fishing.svg","content":"x"}' }],
      tool_call_id: null,
      image_count: 0,
    },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'c2', image_count: 0 },
    { role: 'assistant', content: '画好了。`cat-fishing.svg` 已生成。', tool_calls: [], tool_call_id: null, image_count: 0 },
  ],
};

const stateProducedOnly = {
  ...stateMarkdown,
  user_prompts: ['产出文件'],
  messages: [
    { role: 'user', content: '产出文件', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        { id: 'c3', name: 'write_file', arguments: '{"path":"notes/out.md","content":"x"}' },
        { id: 'c4', name: 'write_file', arguments: '{"path":"a/dup.txt","content":"x"}' },
        { id: 'c5', name: 'write_file', arguments: '{"path":"b/dup.txt","content":"x"}' },
      ],
      tool_call_id: null,
      image_count: 0,
    },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'c3', image_count: 0 },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'c4', image_count: 0 },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'c5', image_count: 0 },
    {
      role: 'assistant',
      content: '产出：`out.md`、`debug.log`、`dup.txt`、`a/dup.txt`。',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

const stateToken = {
  ...stateMarkdown,
  usage: {
    input_tokens: 12000,
    output_tokens: 3000,
    total_tokens: 15000,
    cache_hit_tokens: 9000,
    cache_miss_tokens: 3000,
  },
  context_tokens: 40000,
  context_window: 128000,
  compaction_threshold: 96000,
  context_maintenance: [
    {
      kind: 'tool_result_pruned',
      detail: '工具结果 tool-1 已修剪为头尾预览',
      chars_before: 20000,
      chars_after: 5000,
    },
  ],
  context_savings: {
    events: 2,
    saved_tokens: 500,
    saved_chars: 3500,
  },
};

const markdown = '# 标题\n\n**加粗** 和 `code`\n\n- 列表项\n';

const stateProcess = {
  ...stateMarkdown,
  user_prompts: ['检查'],
  messages: [
    { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '先检查仓库状态。',
      tool_calls: [
        { id: 'p1', name: 'exec', arguments: '{"argv":["git","status"]}' },
        { id: 'p2', name: 'read_file', arguments: '{"path":"notes.txt"}' },
        {
          id: 'p3',
          name: 'exec',
          arguments:
            '{"argv":["powershell.exe","-NoProfile","-Command","Get-ChildItem -Path \'D:\\\\learn\\\\harness_workspace\\\\plugins\'"],"description":"查看插件目录"}',
        },
      ],
      tool_call_id: null,
      image_count: 0,
    },
    { role: 'tool', content: 'M notes.txt', tool_calls: [], tool_call_id: 'p1', image_count: 0 },
    { role: 'tool', content: 'hello', tool_calls: [], tool_call_id: 'p2', image_count: 0 },
    { role: 'tool', content: 'plugins', tool_calls: [], tool_call_id: 'p3', image_count: 0 },
    { role: 'assistant', content: '完成。', tool_calls: [], tool_call_id: null, image_count: 0 },
  ],
};

const suggestionItems = [
  {
    intro: '先看结论',
    prompt: '/review 先看结论',
    reason: '刚完成调研',
    gain: '拿到复核意见',
    cost: '需要几分钟',
    priority: 9,
  },
  {
    intro: '补一条测试',
    prompt: '/tdd 补一条测试',
    reason: '还缺边界用例',
    gain: '覆盖空输入',
    cost: '需要多写一个用例',
    priority: 4,
  },
];

const stateSuggestions = {
  ...stateMarkdown,
  user_prompts: ['继续'],
  messages: [
    { role: 'user', content: '继续', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        {
          id: 's1',
          name: 'suggest_next_steps',
          arguments: JSON.stringify({ items: suggestionItems }),
        },
      ],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'tool',
      content: '{"accepted":true}',
      tool_calls: [],
      tool_call_id: 's1',
      image_count: 0,
    },
  ],
};

const stateTall = {
  ...stateMarkdown,
  user_prompts: Array.from({ length: 24 }, (_, index) => `问题 ${index + 1}`),
  messages: Array.from({ length: 24 }, (_, index) => [
    { role: 'user', content: `问题 ${index + 1}`, tool_calls: [], tool_call_id: null, image_count: 0 },
    { role: 'assistant', content: `回答 ${index + 1}：这里是较长的回复内容。`, tool_calls: [], tool_call_id: null, image_count: 0 },
  ]).flat(),
};

function startServer(stub, checkScript) {
  const server = http.createServer((req, res) => {
    res.setHeader('Connection', 'close');
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/plugin-ui.mjs') {
      res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' });
      res.end(stub);
      return;
    }
    if (url.pathname === '/' || url.pathname === '/check.html') {
      const html = fs.readFileSync(path.join(webDir, 'index.html'), 'utf8');
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(html.replace('</body>', `<script>${checkScript}</script></body>`));
      return;
    }
    if (url.pathname === '/plugin-ui/deck/tok/panel.html') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(
        `<!doctype html><html><body data-panel="deck"><div>deck panel</div><script>
const messages = [];
window.addEventListener('message', (event) => {
  const data = event.data;
  if (!data || data.source !== 'agent-host') return;
  messages.push(data);
  document.body.dataset.received = JSON.stringify(messages);
  if (data.type === 'init') parent.postMessage({ source: 'agent-panel', version: 1, type: 'ready' }, '*');
});
window.__sendPanelMessage = (message) => parent.postMessage(message, '*');
</script></body></html>`,
      );
      return;
    }
    const file = path.join(webDir, url.pathname.replace(/^\/+/, ''));
    if (!file.startsWith(webDir) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    const ext = path.extname(file);
    const types = { '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.html': 'text/html; charset=utf-8', '.svg': 'image/svg+xml' };
    res.writeHead(200, { 'content-type': types[ext] ?? 'application/octet-stream' });
    res.end(fs.readFileSync(file));
  });
  server.keepAliveTimeout = 100;
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

function runCheck(browser, stub, checkScript, expected, budget = 3500, windowSize = null) {
  return new Promise(async (resolve, reject) => {
    const server = await startServer(stub, checkScript);
    const port = server.address().port;
    fs.mkdirSync(TEST_TMP, { recursive: true });
    const runRoot = fs.mkdtempSync(path.join(TEST_TMP, 'run-'));
    const profile = path.join(runRoot, 'profile');
    fs.mkdirSync(profile, { recursive: true });
    let stdout = '';
    let stderr = '';
    let settled = false;
    const cleanup = () => {
      server.close();
      fs.rmSync(runRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    };
    const fail = (error) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(error);
    };
    try {
      const child = spawn(
        browser,
        [
          '--headless=new',
          '--disable-gpu',
          '--no-first-run',
          `--user-data-dir=${profile}`,
          `--virtual-time-budget=${budget}`,
          ...(windowSize ? [`--window-size=${windowSize}`] : []),
          '--dump-dom',
          `http://127.0.0.1:${port}/check.html`,
        ],
        {
          stdio: ['ignore', 'pipe', 'pipe'],
          env: { ...process.env, TEMP: runRoot, TMP: runRoot, TMPDIR: runRoot },
        },
      );
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        fail(new Error(`browser timed out; stderr=${stderr.slice(0, 600)}`));
      }, 30000);
      child.stdout.on('data', (chunk) => {
        stdout += chunk;
      });
      child.stderr.on('data', (chunk) => {
        stderr += chunk;
      });
      child.on('error', (error) => {
        clearTimeout(timer);
        fail(error);
      });
      child.on('close', (code) => {
        clearTimeout(timer);
        if (settled) return;
        try {
          if (!stdout) {
            throw new Error(
              `browser produced no DOM (code=${code}, stderr=${stderr.slice(0, 600)})`,
            );
          }
          const body = stdout.match(/<body[^>]*>/)?.[0] ?? '';
          for (const [name, value] of Object.entries(expected)) {
            const pattern = new RegExp(`data-${name}="${value}"`);
            assert.ok(pattern.test(body), `${name} expected ${value}, got: ${body}`);
          }
          settled = true;
          cleanup();
          resolve();
        } catch (error) {
          fail(error);
        }
      });
    } catch (error) {
      fail(error);
    }
  });
}

const browser = findBrowser();
if (!browser) {
  console.log('ui-dom tests skipped: no Chromium/Edge browser found');
  process.exit(0);
}

const managedQuestionContent =
  '请选择：\n\n```question\n{"id":"managed-mode","title":"选择部署方式","description":"由 flow 托管","multiple":false,"options":[{"id":"docker","label":"Docker 部署"},{"id":"native","label":"原生二进制"}]}\n```';
const stateManaged = {
  ...stateBase,
  running: false,
  user_prompts: ['选部署'],
  sessions: [
    {
      ...stateBase.sessions[0],
      running: false,
      running_subagents: 0,
      managed: true,
      managed_work_unit_id: 'wu-flow-1',
      workspace: 'D:\\work\\DeckCraft',
    },
  ],
  messages: [
    { role: 'user', content: '选部署', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: managedQuestionContent,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};
await runCheck(
  browser,
  makeStub({ state: stateManaged }),
  `setTimeout(async () => {
    const body = document.body;
    const banner = document.querySelector('[data-agent-id="managed_banner"]');
    const todo = document.querySelector('[data-agent-id="managed_open_todo"]');
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    const send = document.querySelector('[data-agent-id="send_button"]');
    if (input) {
      input.value = '绕过 flow';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }
    const question = document.querySelector('.agent-question');
    const option = question?.querySelector('input[type="radio"]');
    let opened = null;
    window.open = () => {
      opened = { opener: window, location: { href: '' }, close() {} };
      return opened;
    };
    document.querySelector('[data-agent-id="managed_open_todo"]')?.click();
    await new Promise((r) => setTimeout(r, 300));
    const statusText =
      document.querySelector('[data-agent-id="status_text"]')?.textContent ?? '';
    const flowPanel = document.querySelector('[data-agent-id="flow_requests"]');
    const todoIconPath = todo?.querySelector('svg path')?.getAttribute('d') ?? '';
    const otherHeaderIconPaths = [
      ...document.querySelectorAll('[data-agent-id="header_actions"] button'),
    ]
      .filter((button) => button !== todo)
      .map((button) => button.querySelector('svg path')?.getAttribute('d') ?? '')
      .filter(Boolean);
    const iconUnique =
      Boolean(todoIconPath) && !otherHeaderIconPaths.includes(todoIconPath);
    const managed = !banner &&
        Boolean(todo) &&
        !todo.hidden &&
        Boolean(todo.closest('[data-agent-id="header_actions"]')) &&
        Boolean(todo.querySelector('svg')) &&
        todo.textContent.trim() === '' &&
        iconUnique &&
        input?.disabled === false &&
        send?.disabled === false &&
        question &&
        !question.classList.contains('is-readonly') &&
        option?.disabled === false &&
        statusText.includes('Flow 托管') &&
        !statusText.includes('只读') &&
        flowPanel?.hidden === true;
    body.dataset.managed = String(managed);
    send?.click();
    await new Promise((r) => setTimeout(r, 250));
    const chatCall = (globalThis.__pluginArgs ?? [])
      .filter((call) => call.name === 'chat')
      .at(-1);
    body.dataset.direct = String(
      chatCall?.args?.session_id === 'session-1' &&
        chatCall?.args?.prompt === '绕过 flow',
    );
    body.dataset.flowlink = String(
      opened?.location?.href ===
        location.origin + '/plugin-ui/webxui/flow-token/workbench.html?todo=1&workspace=D%3A%5Cwork%5CDeckCraft',
    );
  }, 1600);`,
  { managed: 'true', flowlink: 'true', direct: 'true' },
  5000,
);
console.log('ui-dom managed session direct interaction test passed');

await runCheck(
  browser,
  makeStub({ state: stateBase }),
  `setTimeout(() => {
    const todo = document.querySelector('[data-agent-id="managed_open_todo"]');
    document.body.dataset.todohidden = String(Boolean(todo) && todo.hidden);
  }, 800);`,
  { todohidden: 'true' },
);
console.log('ui-dom managed todo button hidden for direct session test passed');

const stateManagedApproval = { ...stateManaged, running: false };
const flowApprovalRows = [
  {
    id: 'req-q1',
    group_id: 'group-1',
    kind: 'question',
    title: '选择部署方式',
    description: '要部署到哪里？\n\n选项：\n- docker: Docker 部署\n- native: 原生二进制',
    schema: {
      type: 'object',
      additionalProperties: false,
      properties: {
        selected: {
          type: 'array',
          maxItems: 1,
          default: ['docker'],
          items: { type: 'string', enum: ['docker', 'native'] },
        },
        freeText: { type: 'string' },
      },
    },
  },
  {
    id: 'req-a1',
    group_id: 'group-1',
    kind: 'approval',
    title: '批准工具调用：exec',
    description: '工具：exec',
    schema: {
      type: 'object',
      additionalProperties: false,
      required: ['decision'],
      properties: {
        decision: { type: 'string', enum: ['approve', 'deny'] },
        remember: { type: 'boolean' },
        note: { type: 'string' },
      },
    },
  },
  {
    id: 'req-g1',
    group_id: 'group-gate',
    kind: 'gate',
    title: 'G1 人工门',
    schema: {
      type: 'object',
      properties: { decision: { type: 'string', enum: ['approve', 'deny'] } },
    },
  },
];
await runCheck(
  browser,
  makeStub({ state: stateManagedApproval, flowRequests: flowApprovalRows }),
  `setTimeout(async () => {
    const body = document.body;
    const node = document.querySelector('[data-agent-id="flow_requests"]');
    const cards = node ? [...node.querySelectorAll('.agent-flow-request')] : [];
    const card = cards[0];
    const approve = card?.querySelector('input[type="radio"][value="approve"]');
    const questionOption = card?.querySelector('input[type="radio"][value="docker"]');
    const hasGate = node?.textContent?.includes('G1 人工门') ?? false;
    body.dataset.panel = String(
      Boolean(node) &&
        !node.hidden &&
        cards.length === 1 &&
        Boolean(approve) &&
        Boolean(questionOption) &&
        questionOption.checked &&
        !hasGate,
    );
    approve?.click();
    await new Promise((r) => setTimeout(r, 50));
    card?.querySelector('.agent-flow-submit')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const answerBody = globalThis.__flowAnswerBodies?.[0];
    body.dataset.answer = String(
      answerBody?.group_id === 'group-1' &&
        answerBody?.answers?.['req-q1']?.selected?.[0] === 'docker' &&
        answerBody?.answers?.['req-a1']?.decision === 'approve' &&
        String(answerBody?.submission_id ?? '').startsWith('agent-ui-group-1-'),
    );
  }, 1800);`,
  { panel: 'true', answer: 'true' },
  6000,
);
console.log('ui-dom managed flow approval panel test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: { ok: true, children: [], pending: [{ label: '子代理任务', prompt: '子代理任务', session_id: '42' }] },
  }),
  `setTimeout(async () => {
    const body = document.body;
    body.dataset.waiting = String(Boolean(document.querySelector('.agent-session-waiting .agent-session-spinner')));
    const sendButton = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.send = String(!sendButton?.disabled);
    body.dataset.sendstop = String(sendButton?.dataset.agentAction === 'stop' && !sendButton?.disabled && sendButton?.title === '停止');
    body.dataset.cancelremoved = String(!document.querySelector('[data-agent-id="cancel_button"]'));
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const rows = [...document.querySelectorAll('.agent-popover-row.agent-popover-clickable')];
    body.dataset.pending = String(rows.length >= 1);
    body.dataset.pendingstatus = String(
      (rows[0]?.querySelector('.agent-popover-detail')?.textContent ?? '').startsWith('运行中 · '),
    );
    rows[0]?.click();
    await new Promise((r) => setTimeout(r, 300));
    body.dataset.child = String(Boolean(document.querySelector('.agent-chat-tab.active')?.textContent?.includes('子代理任务')));
    document.querySelector('[title="更多操作"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    body.dataset.menu = String(Boolean(document.querySelector('.agent-session-menu')));
    body.dataset.pin = String(Boolean(document.querySelector('.agent-session-menu-item.active svg')));
    body.dataset.brand = String(
      Boolean(
        document.querySelector('[data-agent-id="brand_text"]')?.textContent?.includes('Webx Agent') &&
          document.querySelector('.agent-brand-mark svg'),
      ),
    );
    document.querySelector('.agent-chat-tab')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const textarea = document.querySelector('[data-agent-id="prompt_input"] textarea');
    if (textarea) {
      textarea.value = '插话消息';
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
      const typedSend = document.querySelector('[data-agent-id="send_button"]');
      body.dataset.sendsend = String(typedSend?.dataset.agentAction === 'send' && !typedSend?.disabled);
      typedSend?.click();
    }
    await new Promise((r) => setTimeout(r, 250));
    const resetSend = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.sendreset = String(resetSend?.dataset.agentAction === 'stop' && !resetSend?.disabled);
    const queueRow = document.querySelector('.agent-queue-row');
    const steerButton = queueRow?.querySelector('.agent-queue-steer');
    body.dataset.queue = String(Boolean(queueRow) && Boolean(steerButton));
    steerButton?.click();
    await new Promise((r) => setTimeout(r, 250));
    const chatCall = [...(globalThis.__pluginArgs ?? [])]
      .reverse()
      .find((call) => call.name === 'chat');
    body.dataset.steer = String(
      chatCall?.args?.steer === true &&
        document.querySelectorAll('.agent-queue-row').length === 0 &&
        [...document.querySelectorAll('.agent-user')].some((node) =>
          node.textContent.includes('插话消息'),
        ),
    );
  }, 1200);`,
  { waiting: 'true', pending: 'true', pendingstatus: 'true', child: 'true', send: 'true', sendstop: 'true', cancelremoved: 'true', sendsend: 'true', sendreset: 'true', menu: 'true', pin: 'true', queue: 'true', steer: 'true' },
);
console.log('ui-dom waiting/subagent test passed');


const stateBackgroundSession = {
  ...stateBase,
  running: false,
  sessions: [
    {
      id: 'session-1',
      title: '当前会话',
      archived: false,
      pinned: false,
      active: true,
      running: false,
      running_subagents: 0,
      subagent_count: 0,
      last_user_at: Date.now(),
      project: 'proj-a',
    },
    {
      id: 'session-2',
      title: '后台会话',
      archived: false,
      pinned: false,
      active: false,
      running: false,
      running_subagents: 0,
      subagent_count: 0,
      last_user_at: Date.now(),
      project: 'proj-a',
    },
  ],
};
await runCheck(
  browser,
  makeStub({ state: stateBackgroundSession }),
  `setTimeout(async () => {
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'state',
      session_id: 'session-2',
      running: true,
      turn_started_at_ms: 1700000000000,
    });
    await new Promise((r) => setTimeout(r, 250));
    const rows = [...document.querySelectorAll('.agent-session-row')];
    const background = rows.find(
      (row) => row.querySelector('.agent-session-title')?.textContent === '后台会话',
    );
    const current = rows.find(
      (row) => row.querySelector('.agent-session-title')?.textContent === '当前会话',
    );
    const body = document.body;
    body.dataset.backgroundrunning = String(
      Boolean(background?.querySelector('.agent-session-waiting .agent-session-spinner')),
    );
    body.dataset.backgroundmeta = String(
      (background?.querySelector('.agent-session-meta')?.textContent ?? '').includes('运行中…'),
    );
    body.dataset.currentidle = String(
      !current?.querySelector('.agent-session-waiting') &&
        !(current?.querySelector('.agent-session-meta')?.textContent ?? '').includes('运行中…'),
    );
  }, 350);`,
  {
    backgroundrunning: 'true',
    backgroundmeta: 'true',
    currentidle: 'true',
  },
);
console.log('ui-dom background session running indicator test passed');
await runCheck(
  browser,
  makeStub({ state: stateBase, subagentChildren: { ok: true, children: [], pending: [] } }),
  `setTimeout(async () => {
    const body = document.body;
    const send = document.querySelector('[data-agent-id="send_button"]');
    const before = send?.dataset.agentAction === 'stop' && !send?.disabled;
    send?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.sendstopclick = String(before && send?.disabled === true && send?.title === '正在停止…');
  }, 1200);`,
  { sendstopclick: 'true' },
);
console.log('ui-dom stop click test passed');

await runCheck(
  browser,
  makeStub({ state: stateBase }),
  `setTimeout(async () => {
    const body = document.body;
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'approval_request',
      session_id: 'session-1',
      request: {
        tool_call_id: 'approval-icons',
        tool_name: 'exec',
        permission: 'execute',
        arguments: { argv: ['echo', 'hi'] },
      },
    });
    await new Promise((r) => setTimeout(r, 200));
    const card = document.querySelector('[data-approval-id="approval-icons"]');
    const buttons = [...(card?.querySelectorAll('.agent-approval-actions button') ?? [])];
    const iconPath = (button) => button?.querySelector('svg path')?.getAttribute('d') ?? '';
    body.dataset.approvalicons = String(
      buttons.length === 3 &&
        buttons[0].title === '批准' &&
        buttons[1].title === '本会话始终允许此工具' &&
        buttons[2].title === '拒绝' &&
        iconPath(buttons[0]).startsWith('M20 6') &&
        iconPath(buttons[1]).startsWith('M5 11') &&
        iconPath(buttons[2]).startsWith('M6 6') &&
        buttons[0].getAttribute('aria-label') === '批准' &&
        buttons[1].getAttribute('aria-label') === '本会话始终允许此工具',
    );
  }, 900);`,
  { approvalicons: 'true' },
);
console.log('ui-dom approval button icons test passed');

await runCheck(
  browser,
  makeStub({ state: stateToken }),
  `setTimeout(async () => {
    const body = document.body;
    const footer = document.querySelector('.agent-sidebar-footer');
    const children = [...(footer?.children ?? [])];
    const composer = document.querySelector('[data-agent-id="composer"]');
    const usage = composer?.querySelector('.agent-composer-usage');
    const tokenStats = composer?.querySelector('.agent-session-token-stats');
    const composerOrder = [...(composer?.children ?? [])];
    const statsRow = composer?.querySelector('.agent-composer-stats');
    const statsOrder = [...(statsRow?.children ?? [])];
    const footerRect = footer?.getBoundingClientRect();
    const versionEl = footer?.querySelector('.agent-sidebar-version');
    const versionRect = versionEl?.getBoundingClientRect();
    const gearRect = footer?.querySelector('.agent-settings-entry')?.getBoundingClientRect();
    const boxRect = composer?.querySelector('.agent-composer-box')?.getBoundingClientRect();
    const statsRect = statsRow?.getBoundingClientRect();
    const composerRect = composer?.getBoundingClientRect();
    const tokenGapTop = boxRect && statsRect ? statsRect.top - boxRect.bottom : Infinity;
    const tokenGapBottom = statsRect && composerRect ? composerRect.bottom - statsRect.bottom : Infinity;
    const tokenCenter = statsRect ? (statsRect.top + statsRect.bottom) / 2 : NaN;
    const gearCenter = gearRect ? (gearRect.top + gearRect.bottom) / 2 : NaN;
    const versionCenter = versionRect ? (versionRect.top + versionRect.bottom) / 2 : NaN;
    const gearIconRect = footer?.querySelector('.agent-settings-entry svg')?.getBoundingClientRect();
    const gearIconInsetLeft = gearIconRect && footerRect ? gearIconRect.left - footerRect.left : NaN;
    const gearIconInsetBottom = gearIconRect && footerRect ? footerRect.bottom - gearIconRect.bottom : NaN;
    const layoutOk =
      Math.abs(tokenGapTop - tokenGapBottom) <= 1 &&
      Math.abs(tokenCenter - gearCenter) <= 1 &&
      Math.abs(tokenCenter - versionCenter) <= 1 &&
      Math.abs(gearIconInsetLeft - gearIconInsetBottom) <= 1 &&
      gearIconInsetLeft <= 12 &&
      tokenGapBottom <= 12;
    body.dataset.tokenlayout = layoutOk
      ? 'true'
      : JSON.stringify({ tokenGapTop, tokenGapBottom, tokenCenter, gearCenter, versionCenter, gearIconInsetLeft, gearIconInsetBottom });
    body.dataset.versionright = String(
      Boolean(footerRect && versionRect && gearRect) &&
        versionRect.right >= footerRect.right - 20 &&
        versionRect.right <= footerRect.right &&
        gearRect.left <= footerRect.left + 20 &&
        versionRect.left > footerRect.left + footerRect.width / 2,
    );
    body.dataset.tokenpos = String(
      children[0]?.classList.contains('agent-settings-entry') &&
        children[1]?.classList.contains('agent-sidebar-version') &&
        !footer?.querySelector('.agent-sidebar-usage') &&
        Boolean(usage) &&
        composerOrder.includes(statsRow) &&
        statsOrder.indexOf(usage) === statsOrder.indexOf(tokenStats) + 1,
    );
    body.dataset.tokentext = String(
      usage?.textContent?.includes('上下文 31%') && usage?.textContent?.includes('40K/128K'),
    );
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'context_maintenance',
        kind: 'summary_degraded',
        detail: '摘要重试耗尽',
        tokens_before: 100,
        tokens_after: 50,
      },
    });
    await new Promise((r) => setTimeout(r, 150));
    const maintenanceInline = [...document.querySelectorAll('.agent-compaction')].some(
      (node) => node.textContent.includes('上下文维护：摘要降级'),
    );
    body.dataset.maintlive = String(
      !maintenanceInline && !document.querySelector('.agent-usage-dialog'),
    );
    usage?.click();
    await new Promise((r) => setTimeout(r, 150));
    const modal = document.querySelector('.agent-usage-dialog');
    const modalText = modal?.textContent ?? '';
    body.dataset.tokenmodal = String(
      Boolean(modal) &&
        modalText.includes('31%') &&
        modalText.includes('40K / 128K tokens') &&
        modalText.includes('自动压缩阈值') &&
        modalText.includes('75%') &&
        modalText.includes('96K') &&
        modalText.includes('15K') &&
        modalText.includes('未命中入 3K / 出 3K / 已命中 9K') &&
        modalText.includes('缓存命中') &&
        modalText.includes('75.00%') &&
        modalText.includes('9K / 12K') &&
        modalText.includes('最近维护：摘要降级') &&
        modalText.includes('累计节省 500 tokens'),
    );
    body.dataset.tokenclick = String(
      document.querySelector('.agent-usage-overlay')?.hidden === false &&
        !(globalThis.__pluginCalls ?? []).includes('chat'),
    );
  }, 1200);`,
  { tokenpos: 'true', tokenlayout: 'true', versionright: 'true', tokentext: 'true', tokenmodal: 'true', tokenclick: 'true', maintlive: 'true' },
  3500,
  '1400,900',
);
await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(() => {
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'session_title',
      session_id: 'session-1',
      title: 'AI 生成的会话标题',
    });
    setTimeout(() => {
      const title = document.querySelector('[data-agent-id="session_title"]');
      document.body.dataset.titleevent = String(
        title?.textContent === 'AI 生成的会话标题',
      );
    }, 120);
  }, 900);`,
  { titleevent: 'true' },
);
console.log('ui-dom session title event test passed');

await runCheck(
  browser,
  makeStub({ state: { ...stateToken, context_tokens: 85000 } }),
  `setTimeout(() => {
    const usage = document.querySelector('.agent-sidebar-usage');
    document.body.dataset.tokenwarn = String(
      Boolean(usage) && usage.classList.contains('warn') && !usage.classList.contains('danger'),
    );
  }, 1200);`,
  { tokenwarn: 'true' },
);
console.log('ui-dom token meter warn test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateToken,
      usage: {
        input_tokens: 46500000,
        output_tokens: 168000,
        total_tokens: 46668000,
        cache_hit_tokens: 46300000,
        cache_miss_tokens: 200000,
      },
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-sidebar-usage')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const modalText = document.querySelector('.agent-usage-dialog')?.textContent ?? '';
    const cacheLine = [...document.querySelectorAll('.agent-usage-row')]
      .find(
        (row) =>
          row.querySelector('.agent-usage-row-label')?.textContent === '缓存命中',
      )?.textContent ?? '';
    body.dataset.tokenpartial = String(
      cacheLine.includes('99.57%') && !modalText.includes('100.00%'),
    );
  }, 1000);`,
  { tokenpartial: 'true' },
  4000,
);
console.log('ui-dom token meter partial cache hit test passed');

await runCheck(
  browser,
  makeStub({ state: { ...stateToken, context_tokens: 96000 } }),
  `setTimeout(() => {
    const usage = document.querySelector('.agent-sidebar-usage');
    document.body.dataset.tokendanger = String(
      Boolean(usage) &&
        usage.classList.contains('danger') &&
        usage.textContent.includes('75%') &&
        !usage.disabled,
    );
  }, 1200);`,
  { tokendanger: 'true' },
);
console.log('ui-dom token meter danger test passed');

await runCheck(
  browser,
  makeStub({ state: stateBase, status: { running: false, session_id: null } }),
  `setTimeout(async () => {
    const body = document.body;
    const initial = document.querySelector('[data-agent-id="send_button"]')?.dataset.agentAction;
    await new Promise((r) => setTimeout(r, 2300));
    const send = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.runstate = String(
      initial === 'stop' && send?.dataset.agentAction === 'send' && send?.disabled === true,
    );
  }, 1000);`,
  { runstate: 'true' },
  5000,
);
console.log('ui-dom running state sync test passed');

await runCheck(
  browser,
  makeStub({
    state: { ...stateBase, turn_started_at_ms: Date.now() - 64000 },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const node = document.querySelector('.agent-running-status');
    const text = node?.textContent ?? '';
    body.dataset.runningelapsed = String(
      Boolean(node) &&
        node.getAttribute('role') === 'status' &&
        Boolean(node.querySelector('.agent-running-status-icon svg')) &&
        getComputedStyle(node).fontSize === '12px' &&
        /^用时 1 分 \\d+ 秒 …$/.test(text),
    );
  }, 700);`,
  { runningelapsed: 'true' },
  3000,
);
console.log('ui-dom running elapsed status test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      pending: [],
      children: [
        {
          id: 'child-1',
          parent_id: 'session-1',
          depth: 1,
          name: 'Standards 审查 #965-#966',
          title: 'Standards 审查 #965-#966',
          prompt: 'You are a code-review sub-agent doing the STANDARDS axis only. Work in repo D:/repo',
          workspace: 'D:/repo',
          access: 'read',
          status: 'done',
        },
        {
          id: 'child-2',
          parent_id: 'session-1',
          depth: 1,
          name: 'Spec 审查 #965-#966',
          title: 'Spec 审查 #965-#966',
          prompt: 'You are a code-review sub-agent doing the SPEC axis only.',
          workspace: 'D:/repo',
          access: 'read',
          status: 'interrupted',
        },
        {
          id: 'child-3',
          parent_id: 'session-1',
          depth: 1,
          name: 'Standards 审查 4315321',
          title: 'Standards 审查 4315321',
          prompt:
            '你在做一次 **Standards 轴**代码评审。\\n\\n## 规格与票面来源\\n- 票 14（本次实现对象）：docs/adr/0002.md',
          workspace: 'D:/repo',
          access: 'read',
          status: 'done',
        },
        {
          id: 'child-4',
          parent_id: 'session-1',
          depth: 1,
          name: '运行中的审查',
          title: '运行中的审查',
          prompt: 'running review',
          workspace: 'D:/repo',
          access: 'read',
          status: 'running',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const row = document.querySelector('.agent-popover-row.agent-popover-clickable');
    const label = row?.querySelector('.agent-popover-label')?.textContent ?? '';
    const detail = row?.querySelector('.agent-popover-detail')?.textContent ?? '';
    body.dataset.childtitle = String(label === 'Standards 审查 #965-#966');
    body.dataset.childdetail = String(detail.startsWith('已完成 · read · ') && !label.includes('You are'));
    const reviewRow = [...document.querySelectorAll('.agent-popover-row')].find(
      (item) =>
        item.querySelector('.agent-popover-label')?.textContent === 'Standards 审查 #14 4315321',
    );
    body.dataset.childreview = String(Boolean(reviewRow));
    const interrupted = [...document.querySelectorAll('.agent-popover-row')].find(
      (item) => item.querySelector('.agent-popover-label')?.textContent === 'Spec 审查 #965-#966',
    );
    body.dataset.childinterrupted = String(
      Boolean(interrupted) &&
        interrupted.querySelector('.agent-popover-detail')?.textContent?.startsWith('已中断 · read · ') &&
        Boolean(interrupted.querySelector('.agent-session-dot.interrupted')) &&
        Boolean(interrupted.querySelector('.agent-subagent-delete')),
    );
    const runningChild = [...document.querySelectorAll('.agent-popover-row')].find(
      (item) => item.querySelector('.agent-popover-label')?.textContent === '运行中的审查',
    );
    body.dataset.childrunning = String(
      Boolean(runningChild) &&
        runningChild.querySelector('.agent-popover-detail')?.textContent?.startsWith('运行中 · read · ') &&
        Boolean(runningChild.querySelector('.agent-session-dot.running')) &&
        !runningChild.querySelector('.agent-subagent-delete'),
    );
    body.dataset.childdone = String(Boolean(row?.querySelector('.agent-session-dot.done')));
    body.dataset.subheaderrunning = String(
      Boolean(
        document
          .querySelector('[title="查看子会话"]')
          ?.querySelector('.agent-session-dot.running'),
      ),
    );
    row?.click();
    await new Promise((r) => setTimeout(r, 350));
    body.dataset.childtab = String(
      Boolean(document.querySelector('.agent-chat-tab.active .agent-chat-tab-label')?.textContent?.includes('Standards 审查')),
    );
  }, 1200);`,
  {
    childtitle: 'true',
    childdetail: 'true',
    childreview: 'true',
    childinterrupted: 'true',
    childrunning: 'true',
    childdone: 'true',
    subheaderrunning: 'true',
    childtab: 'true',
  },
);
console.log('ui-dom subagent naming test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      pending: [
        {
          session_id: 'review-standards',
          label: 'Standards 审查 caf9de1',
          title: 'Standards 审查 caf9de1',
          prompt: '你在做一次 **Standards 轴**代码评审。',
          status: 'running',
          order: 0,
        },
        {
          session_id: 'review-spec',
          label: 'Spec 审查 caf9de1',
          title: 'Spec 审查 caf9de1',
          prompt: '你在做一次 **Spec 轴**评审。\\n\\n## 规格与票面来源\\n- 票 2（本次实现对象）：票 02',
          status: 'running',
          order: 1,
        },
      ],
      children: [],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const labels = [...document.querySelectorAll('.agent-popover-label')].map(
      (node) => node.textContent,
    );
    body.dataset.revieworder = String(
      labels.length === 2 &&
        labels[0] === 'Standards 审查 #2 caf9de1' &&
        labels[1] === 'Spec 审查 #2 caf9de1',
    );
  }, 1000);`,
  { revieworder: 'true' },
  4000,
);
console.log('ui-dom review subagent ticket and order test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      pending: [
        {
          title: 'Spec 审查 4042afb..HEAD',
          label: 'Spec 审查 4042afb..HEAD',
          prompt: 'running spec prompt',
          session_id: 'running-spec',
        },
      ],
      children: [
        {
          id: 'old-spec',
          parent_id: 'session-1',
          depth: 1,
          title: 'Spec 审查 4042afb..HEAD',
          prompt: 'old spec prompt',
          workspace: 'D:/repo',
          access: 'read',
          status: 'done',
        },
        {
          id: 'failed-standards',
          parent_id: 'session-1',
          depth: 1,
          title: 'Standards 审查 4042afb..HEAD',
          prompt: 'failed standards prompt',
          workspace: 'D:/repo',
          access: 'read',
          status: 'failed',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const rows = [...document.querySelectorAll('.agent-popover-row')];
    const labels = rows.map((row) => row.querySelector('.agent-popover-label')?.textContent ?? '');
    const specRows = labels.filter((text) => text === 'Spec 审查 4042afb..HEAD');
    const failed = rows.find(
      (row) => row.querySelector('.agent-popover-label')?.textContent === 'Standards 审查 4042afb..HEAD',
    );
    body.dataset.duplicatehidden = String(specRows.length === 1);
    body.dataset.failedstatus = String(
      Boolean(failed) &&
        failed.querySelector('.agent-popover-detail')?.textContent?.startsWith('失败 · read · ') &&
        Boolean(failed.querySelector('.agent-session-dot.failed')) &&
        Boolean(failed.querySelector('.agent-subagent-delete')),
    );
  }, 1200);`,
  { duplicatehidden: 'true', failedstatus: 'true' },
);
console.log('ui-dom subagent status test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    subagentChildren: {
      ok: true,
      pending: [{ label: '运行中子代理', prompt: 'running-prompt', session_id: 'running-1' }],
      children: [
        {
          id: 'child-1',
          parent_id: 'session-1',
          depth: 1,
          title: '已完成一',
          prompt: 'done-one',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'grand-1',
          parent_id: 'child-1',
          depth: 2,
          title: '孙会话',
          prompt: 'nested',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'child-2',
          parent_id: 'session-1',
          depth: 1,
          title: '已完成二',
          prompt: 'done-two',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'running-1',
          parent_id: 'session-1',
          depth: 1,
          title: '运行中重复',
          prompt: 'running-prompt',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const rowByLabel = (text) =>
      [...document.querySelectorAll('.agent-popover-row')].find(
        (row) => row.querySelector('.agent-popover-label')?.textContent === text,
      );
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const clear = document.querySelector('.agent-popover-clear');
    const runningRow = rowByLabel('运行中重复');
    body.dataset.subbuttons = String(
      document.querySelectorAll('.agent-subagent-delete').length === 3 &&
        Boolean(clear) &&
        !clear.disabled &&
        Boolean(runningRow) &&
        !runningRow.querySelector('.agent-subagent-delete'),
    );
    rowByLabel('已完成一')?.click();
    await new Promise((r) => setTimeout(r, 300));
    const openedChild = document
      .querySelector('.agent-chat-tab.active .agent-chat-tab-label')
      ?.textContent?.includes('已完成一');
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 120));
    rowByLabel('已完成一')?.querySelector('.agent-subagent-delete')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const dialog = document.querySelector('.agent-dialog');
    const message = dialog?.querySelector('.agent-dialog-message')?.textContent ?? '';
    body.dataset.subdialog = String(
      Boolean(openedChild) &&
        Boolean(dialog) &&
        message.includes('下级子会话') &&
        message.includes('工作区文件'),
    );
    dialog?.querySelector('.agent-dialog-confirm')?.click();
    await new Promise((r) => setTimeout(r, 700));
    const deletes = (globalThis.__pluginArgs ?? [])
      .filter((item) => item.name === 'session_delete')
      .map((item) => item.args.session_id);
    body.dataset.subdeletecalls = String(
      deletes.length === 2 && deletes[0] === 'grand-1' && deletes[1] === 'child-1',
    );
    body.dataset.subdeletecleanup = String(
      document.querySelector('.agent-chat-tabs')?.hidden === true &&
        !document.querySelector('.agent-chat-tab.active') &&
        document.querySelector('[data-agent-id="prompt_input"] textarea')?.disabled === false,
    );
  }, 1200);`,
  { subbuttons: 'true', subdialog: 'true', subdeletecalls: 'true', subdeletecleanup: 'true' },
  4500,
);
console.log('ui-dom subagent delete test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    subagentChildren: {
      ok: true,
      pending: [{ label: '运行中', prompt: 'run', session_id: 'running-a' }],
      children: [
        {
          id: 'child-a',
          parent_id: 'session-1',
          depth: 1,
          title: '已完成甲',
          prompt: 'a',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'grand-a',
          parent_id: 'child-a',
          depth: 2,
          title: '孙会话甲',
          prompt: 'aa',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'child-b',
          parent_id: 'session-1',
          depth: 1,
          title: '已完成乙',
          prompt: 'b',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
        {
          id: 'running-a',
          parent_id: 'session-1',
          depth: 1,
          title: '运行中甲',
          prompt: 'run',
          workspace: 'D:/work',
          access: 'read',
          status: 'done',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    document.querySelector('.agent-popover-clear')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const dialog = document.querySelector('.agent-dialog');
    const message = dialog?.querySelector('.agent-dialog-message')?.textContent ?? '';
    body.dataset.cleardialog = String(
      Boolean(dialog) &&
        message.includes('清空 3 个') &&
        message.includes('运行中的子会话会保留'),
    );
    dialog?.querySelector('.agent-dialog-confirm')?.click();
    await new Promise((r) => setTimeout(r, 700));
    const deletes = (globalThis.__pluginArgs ?? [])
      .filter((item) => item.name === 'session_delete')
      .map((item) => item.args.session_id);
    body.dataset.clearcalls = String(
      deletes.length === 3 &&
        deletes[0] === 'grand-a' &&
        deletes.includes('child-a') &&
        deletes.includes('child-b'),
    );
    body.dataset.clearrunning = String(!deletes.includes('running-a'));
  }, 1200);`,
  { cleardialog: 'true', clearcalls: 'true', clearrunning: 'true' },
  4000,
);
console.log('ui-dom subagent clear test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateBase,
      agent_mode: 'full_access',
      running: false,
      sessions: [{ ...stateBase.sessions[0], running: false, running_subagents: 0 }],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const button = document.querySelector('.agent-mode-button');
    const buttonIcon = button?.querySelector('svg path')?.getAttribute('d') ?? '';
    button?.click();
    await new Promise((r) => setTimeout(r, 100));
    const rows = [...document.querySelectorAll('.agent-mode-option')];
    const icons = rows.map((row) => row.querySelector('svg path')?.getAttribute('d') ?? '');
    const labels = rows.map((row) => row.querySelector('span')?.textContent ?? '');
    const fullRow = rows.find((row) => row.textContent.includes('完全权限'));
    const fullIcon = fullRow?.querySelector('svg path')?.getAttribute('d') ?? '';
    body.dataset.modemenu = String(labels.includes('仅可查看') && labels.includes('工作区内修改') && labels.includes('完全权限'));
    body.dataset.modeicons = String(icons.length === 3 && new Set(icons).size === 3);
    body.dataset.modebutton = String(Boolean(buttonIcon) && buttonIcon === fullIcon);
  }, 1200);`,
  { modemenu: 'true', modeicons: 'true', modebutton: 'true' },
);
console.log('ui-dom mode icons test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    backgroundTasks: {
      ok: true,
      session_id: 'session-1',
      running_count: 1,
      tasks: [
        {
          id: 'main-turn',
          kind: 'session',
          label: '运行中会话',
          status: 'running',
          detail: '主会话回合运行中',
          session_id: 'session-1',
        },
      ],
      jobs: [
        {
          id: 'job-1',
          command: ['powershell', '-Command', 'cargo build'],
          status: 'running',
          exit_code: null,
          stdout_truncated: false,
        },
        {
          id: 'job-2',
          command: ['powershell', '-Command', 'finished-job'],
          status: 'settled',
          exit_code: 0,
          stdout_truncated: false,
        },
      ],
    },
    jobsOutput: 'job output text',
  }),
  `setTimeout(async () => {
    const body = document.body;
    const taskButton = document.querySelector('[title="查看后台任务"]');
    const initialBadge = taskButton?.querySelector('span')?.textContent ?? '';
    const initialDot = Boolean(taskButton?.querySelector('.agent-session-dot.running'));
    body.dataset.taskbadge = String(initialBadge === '2' && initialDot);
    taskButton?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.taskstop = String(Boolean(document.querySelector('.agent-popover-row .agent-task-stop')));
    document.querySelector('.agent-job-summary')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const details = () => document.querySelector('.agent-job-details');
    const output = () => document.querySelector('.agent-job-output')?.textContent ?? '';
    body.dataset.jobopen = String(details()?.open === true && output().includes('job output text'));
    document.querySelector('.agent-popover-job .agent-job-action')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const calls = globalThis.__pluginCalls ?? [];
    body.dataset.jobkeep = String(
      details()?.open === true &&
        output().includes('job output text') &&
        calls.includes('jobs_output') &&
        calls.includes('jobs_kill') &&
        Boolean(document.querySelector('.agent-popover-row .agent-task-stop')),
    );
    document.querySelector('.agent-task-stop')?.click();
    await new Promise((r) => setTimeout(r, 180));
    body.dataset.taskstopclick = String(
      (globalThis.__pluginCalls ?? []).includes('cancel') && details()?.open === true,
    );
    document.querySelector('.agent-popover-clear')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const labels = [...document.querySelectorAll('.agent-popover-label')].map((node) => node.textContent);
    const badgeAfterClear = taskButton?.querySelector('span')?.textContent ?? '';
    body.dataset.popoverclear = String(
      (globalThis.__pluginCalls ?? []).includes('background_tasks_clear') &&
        labels.includes('运行中会话') &&
        !labels.some((label) => label.includes('finished-job')) &&
        document.querySelector('.agent-popover-clear')?.disabled === true &&
        badgeAfterClear === '1',
    );
  }, 1200);`,
  { taskbadge: 'true', taskstop: 'true', jobopen: 'true', jobkeep: 'true', taskstopclick: 'true', popoverclear: 'true' },
);
console.log('ui-dom job popover test passed');

await runCheck(
  browser,
  makeStub({
    state: { ...stateBase, running: false },
    backgroundTasks: {
      ok: true,
      session_id: 'session-1',
      running_count: 0,
      tasks: [],
      jobs: [
        {
          id: 'job-done',
          command: ['cargo', 'test'],
          status: 'settled',
          exit_code: 0,
          stdout_truncated: false,
          stderr_truncated: false,
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 200));
    const taskButton = document.querySelector('[title="查看后台任务"]');
    const badge = taskButton?.querySelector('span')?.textContent ?? '';
    taskButton?.click();
    await new Promise((r) => setTimeout(r, 200));
    const jobRows = [...document.querySelectorAll('.agent-popover-job')];
    body.dataset.settledjob = String(
      badge === '1' &&
        !taskButton?.querySelector('.agent-session-dot.running') &&
        jobRows.length === 1 &&
        jobRows[0]?.textContent?.includes('cargo test') &&
        jobRows[0]?.textContent?.includes('已结束'),
    );
  }, 900);`,
  { settledjob: 'true' },
);
console.log('ui-dom completed background job stays visible test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    backgroundTasks: {
      ok: true,
      session_id: 'session-1',
      running_count: 1,
      tasks: [
        {
          id: 'main-turn',
          kind: 'session',
          label: '运行中会话',
          status: 'running',
          detail: '主会话回合运行中',
          session_id: 'session-1',
        },
      ],
      jobs: [],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 200));
    const taskButton = document.querySelector('[title="查看后台任务"]');
    const badge = taskButton?.querySelector('span')?.textContent ?? '';
    body.dataset.mainonlytask = String(
      badge === '0' && !taskButton?.querySelector('.agent-session-dot.running'),
    );
    taskButton?.click();
    await new Promise((r) => setTimeout(r, 150));
    const labels = [...document.querySelectorAll('.agent-popover-label')].map((node) => node.textContent);
    body.dataset.mainonlyrow = String(labels.includes('运行中会话'));
  }, 800);`,
  { mainonlytask: 'true', mainonlyrow: 'true' },
);
console.log('ui-dom main-session-only background task count test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    backgroundTasks: {
      ok: true,
      session_id: 'session-1',
      tasks: [
        {
          id: 'main-turn',
          kind: 'session',
          label: '运行中会话',
          status: 'running',
          detail: '主会话回合运行中',
          session_id: 'session-1',
        },
      ],
      jobs: [
        { id: 'job-mobile-1', status: 'running', command: ['cargo', 'build'] },
        { id: 'job-mobile-2', status: 'settled', command: ['cargo', 'test'], exit_code: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 250));
    const taskButton = document.querySelector('[title="查看后台任务"]');
    body.dataset.mobiletaskbadge = String(
      taskButton?.querySelector('span')?.textContent === '2',
    );
    document.querySelector('.agent-header-more')?.click();
    await new Promise((r) => setTimeout(r, 100));
    const items = [...document.querySelectorAll('.agent-mobile-more-item')];
    body.dataset.mobiletaskcount = String(
      items[0]?.textContent?.includes('后台任务（2）'),
    );
  }, 1000);`,
  { mobiletaskbadge: 'true', mobiletaskcount: 'true' },
  3500,
  '390,844',
);
console.log('ui-dom mobile background task menu count test passed');

await runCheck(
  browser,
  makeStub({ state: stateBase }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'job_settled',
      session_id: 'session-1',
      job: { id: 'job-9', command: ['cargo', 'build'], exit_code: 1 },
    });
    await new Promise((r) => setTimeout(r, 200));
    body.dataset.jobtoast = String(!document.querySelector('.agent-toast'));
    body.dataset.jobnochat = String(
      ![...document.querySelectorAll('.agent-compaction')].some((node) =>
        node.textContent.includes('后台任务已结束'),
      ),
    );
  }, 800);`,
  { jobtoast: 'true', jobnochat: 'true' },
);
console.log('ui-dom job settled silent update test passed');

await runCheck(
  browser,
  makeStub({
    state: { ...stateBase, running: false },
    backgroundTasks: {
      ok: true,
      session_id: 'session-1',
      running_count: 1,
      tasks: [],
      jobs: [
        {
          id: 'job-call-1',
          kind: 'call',
          tool: 'subagent',
          command: [],
          status: 'running',
          exit_code: null,
          stdout_truncated: false,
        },
        {
          id: 'job-call-2',
          kind: 'call',
          tool: 'exec',
          command: [],
          status: 'interrupted',
          exit_code: null,
          stdout_truncated: false,
          error_class: 'interrupted',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看后台任务"]')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const text = document.querySelector('.agent-header-popover')?.textContent ?? '';
    const titles = [...document.querySelectorAll('.agent-header-popover .agent-popover-title')].map(
      (node) => node.textContent,
    );
    const rows = [...document.querySelectorAll('.agent-popover-job')].map((row) => row.textContent);
    body.dataset.calljobs = String(
      text.includes('后台任务') &&
        titles.filter((title) => title === '后台任务').length === 1 &&
        titles.includes('执行作业') &&
        rows.length === 2 &&
        rows.some((row) => row.includes('子代理') && row.includes('subagent') && row.includes('运行中')) &&
        rows.some((row) => row.includes('执行命令') && row.includes('exec') && row.includes('已中断')),
    );
  }, 900);`,
  { calljobs: 'true' },
);
console.log('ui-dom call jobs share background tasks popover test passed');

await runCheck(
  browser,
  makeStub({ state: stateProcess }),
  `setTimeout(async () => {
    const body = document.body;
    const latest = document.querySelector('.agent-process-latest')?.textContent ?? '';
    const labels = [...document.querySelectorAll('.agent-tool-label')];
    const execLabel = labels.find((node) => node.textContent.includes('执行命令'));
    const processBody = document.querySelector('.agent-process-body');
    body.dataset.processdetail = String(
      latest.includes('执行命令') &&
        latest.includes('读取文件') &&
        !latest.includes('步') &&
        labels.some((node) => node.textContent.includes('查看 git 状态')) &&
        labels.some((node) => node.textContent.includes('读取文件') && node.textContent.includes('notes.txt')) &&
        labels.some((node) => node.textContent.includes('执行命令') && node.textContent.includes('查看插件目录')) &&
        !labels.some((node) => node.textContent.includes('powershell.exe')),
    );
    const gitLabel = labels.find((node) => node.textContent.includes('查看 git 状态'));
    body.dataset.processtitle = String(gitLabel?.title === 'git status');
    body.dataset.processlimit = String(Boolean(processBody) && getComputedStyle(processBody).overflowY === 'auto');
    body.dataset.processcontent = String(
      [...document.querySelectorAll('.agent-msg.agent-assistant .agent-content')].some((node) =>
        node.textContent.includes('先检查仓库状态'),
      ) &&
        ![...document.querySelectorAll('.agent-process')].some((node) =>
          node.textContent.includes('先检查仓库状态'),
        ),
    );
  }, 1200);`,
  { processdetail: 'true', processtitle: 'true', processlimit: 'true', processcontent: 'true' },
);
console.log('ui-dom process step detail test passed');

await runCheck(
  browser,
  makeStub({ state: stateTall }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const findButton = () => document.querySelector('.agent-scroll-bottom');
    body.dataset.scrollinit = String(Boolean(scroller) && Boolean(findButton()) && findButton().hidden === true);
    if (scroller) {
      scroller.scrollTop = 0;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 150));
    body.dataset.scrollshown = String(Boolean(findButton()) && findButton().hidden === false && findButton().title.includes('回到底部') && !findButton().querySelector('.agent-scroll-bottom-label') && findButton().textContent.trim() === '');
    const scrollerRect = scroller?.getBoundingClientRect();
    const buttonRect = findButton()?.getBoundingClientRect();
    body.dataset.scrollright = String(
      Boolean(scrollerRect && buttonRect) &&
        buttonRect.left > scrollerRect.left + scrollerRect.width / 2 &&
        Math.abs(scrollerRect.right - buttonRect.right - 64) <= 2,
    );

    findButton()?.click();
    await new Promise((r) => setTimeout(r, 150));
    body.dataset.scrollback = String(
      Boolean(scroller) &&
        findButton()?.hidden === true &&
        scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 4,
    );
  }, 1200);`,
  { scrollinit: 'true', scrollshown: 'true', scrollright: 'true', scrollback: 'true' },
  3500,
  '1200,800',
);
console.log('ui-dom scroll bottom button test passed');


const stateHistoryPaged = {
  ...stateMarkdown,
  user_prompts: [
    '更早的问题',
    '更早的第二个问题',
    ...Array.from({ length: 22 }, (_, index) => `问题 ${index + 3}`),
  ],
  messages: Array.from({ length: 10 }, (_, index) => [
    { role: 'user', content: `最近问题 ${index + 1}`, tool_calls: [], tool_call_id: null, image_count: 0 },
    { role: 'assistant', content: `最近回答 ${index + 1}：这里是较长的回复内容。`, tool_calls: [], tool_call_id: null, image_count: 0 },
  ]).flat(),
  messages_offset: 20,
  messages_total: 60,
  user_turns_before: 10,
};

await runCheck(
  browser,
  makeStub({
    state: stateHistoryPaged,
    historyOlder: {
      messages: [
        { role: 'user', content: '更早的问题', tool_calls: [], tool_call_id: null, image_count: 0 },
        { role: 'assistant', content: '更早的回答', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
      messages_offset: 0,
      messages_total: 60,
      user_turns_before: 0,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    body.dataset.historybefore = String(
      scroller &&
        ![...document.querySelectorAll('.agent-user')].some((node) =>
          node.textContent.includes('更早的问题'),
        ),
    );
    if (scroller) {
      scroller.scrollTop = 0;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 400));
    const calls = globalThis.__pluginArgs ?? [];
    body.dataset.historyloaded = String(
      calls.some(
        (call) =>
          call.name === 'session_view' &&
          call.args?.session_id === 'session-1' &&
          Number(call.args?.offset) < 20,
      ) &&
        [...document.querySelectorAll('.agent-user')].some((node) =>
          node.textContent.includes('更早的问题'),
        ),
    );

  }, 1200);`,
  { historybefore: 'true', historyloaded: 'true' },
);
console.log('ui-dom auto load older history test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    fileSuggest: Array.from({ length: 60 }, (_, index) => `src/deep/nested/path/file-${index + 1}.ts`),
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-at-button')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const menu = document.querySelector('.agent-at-menu');
    const buttons = [...(menu?.querySelectorAll('button') ?? [])];
    const heights = buttons.map((button) => button.getBoundingClientRect().height);
    const tops = buttons.map((button) => button.getBoundingClientRect().top);
    const bottoms = buttons.map((button) => button.getBoundingClientRect().bottom);
    let noOverlap = true;
    for (let index = 1; index < buttons.length; index += 1) {
      if (tops[index] < bottoms[index - 1] - 1) noOverlap = false;
    }
    const minHeight = heights.length ? Math.min(...heights) : 0;
    const maxHeight = heights.length ? Math.max(...heights) : 0;
    body.dataset.atmenu = String(
      Boolean(menu) &&
        buttons.length === 60 &&
        minHeight >= 24 &&
        maxHeight - minHeight <= 1 &&
        noOverlap &&
        menu.scrollHeight > menu.clientHeight,
    );
  }, 1200);`,
  { atmenu: 'true' },
);
console.log('ui-dom @ menu layout test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    fileSuggest: ['file-1.ts', 'other-2.ts', 'nested/file-1-extra.ts'],
  }),
  `setTimeout(async () => {
    const body = document.body;
    const textarea = document.querySelector('[data-agent-id="prompt_input"] textarea');
    if (textarea) {
      textarea.value = '@file-1';
      textarea.setSelectionRange(7, 7);
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await new Promise((r) => setTimeout(r, 350));
    const calls = globalThis.__pluginArgs ?? [];
    const suggestCall = [...calls].reverse().find((call) => call.name === 'file_suggest');
    const menu = document.querySelector('.agent-at-menu');
    const rows = [...(menu?.querySelectorAll('button') ?? [])];
    body.dataset.atquery = String(
      suggestCall?.args?.query === 'file-1' &&
        rows.length === 2 &&
        rows.every((row) => row.textContent.includes('file-1')),
    );
    textarea?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }),
    );
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.atautocomplete = String(
      textarea?.value === '@file-1.ts ' &&
        !document.querySelector('.agent-at-menu'),
    );
  }, 1200);`,
  { atquery: 'true', atautocomplete: 'true' },
);
console.log('ui-dom @ typing autocomplete test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    slashSuggestions: {
      ok: true,
      commands: [
        { name: 'clear', token: '/clear', insert: '/clear', description: '清空当前会话上下文', icon: 'trash' },
        { name: 'compact', token: '/compact', insert: '/compact', description: '压缩较早的对话历史', icon: 'compact' },
      ],
      skills: [],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const textarea = document.querySelector('[data-agent-id="prompt_input"] textarea');
    if (textarea) {
      textarea.value = '/';
      textarea.setSelectionRange(1, 1);
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await new Promise((r) => setTimeout(r, 250));
    const rows = [...document.querySelectorAll('.agent-slash-row')];
    const target = rows.find((row) => row.textContent.includes('/compact'));
    target?.dispatchEvent(new MouseEvent('mouseenter', { bubbles: false }));
    await new Promise((r) => setTimeout(r, 50));
    const stable = target?.isConnected === true;
    target?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.slashclick = String(
      stable &&
        textarea?.value === '/compact ' &&
        document.querySelector('.agent-slash-menu')?.hidden === true,
    );
  }, 1200);`,
  { slashclick: 'true' },
);
console.log('ui-dom slash click autocomplete test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    filePreviewError: '文件不存在：handoff-2026-12-20-0110.md',
  }),
  `setTimeout(async () => {
    const body = document.body;
    const link = document.querySelector('.agent-turn-file-open');
    for (let index = 0; index < 3; index += 1) {
      link?.click();
      await new Promise((r) => setTimeout(r, 100));
    }
    body.dataset.fileerror = String(
      Boolean(document.querySelector('.agent-toast')?.textContent?.includes('打开文件失败')) &&
        document.querySelectorAll('.agent-toast').length === 1 &&
        document.querySelectorAll('.agent-error').length === 0,
    );
  }, 1200);`,
  { fileerror: 'true' },
);
console.log('ui-dom file error dedupe test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    sessionSearch: {
      ok: true,
      sessions: [
        {
          id: 'session-1',
          title: '写 md',
          snippet: '…已写入 test.md。…',
          matched_in: 'content',
          turn: 1,
          project: 'proj-a',
          archived: false,
          pinned: false,
          workspace: 'D:\\work\\proj-a',
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="搜索会话"]')?.click();
    await new Promise((r) => setTimeout(r, 100));
    const input = document.querySelector('.agent-session-search-input');
    if (input) {
      input.value = 'test.md';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await new Promise((r) => setTimeout(r, 500));
    const row = document.querySelector('.agent-search-row');
    const candidateMark = row?.querySelector('mark.agent-search-match');
    body.dataset.searchmatch = String(
      candidateMark?.textContent === 'test.md' &&
        row?.querySelector('.agent-search-snippet')?.textContent.includes('test.md'),
    );
    row?.click();
    await new Promise((r) => setTimeout(r, 300));
    const mark = document.querySelector('mark.agent-search-hit');
    body.dataset.searchlocate = String(
      Boolean(row) &&
        Boolean(mark) &&
        mark.textContent === 'test.md' &&
        mark.closest('.agent-virtual-block') !== null,
    );
  }, 1200);`,
  { searchlocate: 'true', searchmatch: 'true' },
);
console.log('ui-dom session search locate test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    sessionSearch: { ok: true, sessions: [] },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="搜索会话"]')?.click();
    await new Promise((r) => setTimeout(r, 100));
    const input = document.querySelector('.agent-session-search-input');
    if (input) {
      input.value = 'code';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await new Promise((r) => setTimeout(r, 500));
    const clears = [...document.querySelectorAll('.agent-session-search-clear')].filter(
      (button) => !button.hidden,
    );
    body.dataset.searchclear = String(
      input?.type === 'text' && clears.length === 1,
    );
  }, 1200);`,
  { searchclear: 'true' },
);
console.log('ui-dom search clear single test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    filePreview: { ok: true, kind: 'text', path: 'test.md', name: 'test.md', size: markdown.length, mime: 'text/markdown', text: markdown },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const idleSend = document.querySelector('[data-agent-id="send_button"]');
    const userMeta = document.querySelector('.agent-user-meta');
    const userMetaButtons = [...(userMeta?.querySelectorAll('button') ?? [])];
    body.dataset.useractions = String(
      Boolean(userMeta) &&
        userMetaButtons.length === 1 &&
        userMetaButtons[0]?.title === '复制用户输入',
    );
    body.dataset.sendidle = String(idleSend?.disabled === true && idleSend?.dataset.agentAction === 'send');
    body.dataset.sendgray = String(getComputedStyle(idleSend).backgroundColor === 'rgb(229, 231, 235)');
    body.dataset.norole = String(!document.querySelector('.agent-role'));
    const chip = document.querySelector('.agent-turn-file-open');
    body.dataset.chip = String(Boolean(chip));
    chip?.click();
    await new Promise((r) => setTimeout(r, 800));
    body.dataset.md = String(Boolean(document.querySelector('.agent-file-markdown h1')));
    body.dataset.raw = String(Boolean(document.querySelector('.agent-file-preview-text')));
    const composer = document.querySelector('[data-agent-id="composer"]');
    body.dataset.filehidescomposer = String(
      Boolean(composer) &&
        getComputedStyle(composer).display === 'none' &&
        body.classList.contains('agent-file-tab-active'),
    );
    document.querySelector('.agent-chat-tabs .agent-chat-tab')?.click();
    await new Promise((r) => setTimeout(r, 200));
    body.dataset.maincomposer = String(
      Boolean(composer) &&
        getComputedStyle(composer).display !== 'none' &&
        !body.classList.contains('agent-file-tab-active'),
    );
  }, 1200);`,
  { useractions: 'true', sendidle: 'true', sendgray: 'true', norole: 'true', chip: 'true', md: 'true', raw: 'false', filehidescomposer: 'true', maincomposer: 'true' },
  3500,
  '1024,800',
);
console.log('ui-dom markdown preview test passed');

await runCheck(
  browser,
  makeStub({
    state: stateTrimmedTurn,
    filePreview: {
      ok: true,
      kind: 'image',
      path: 'cat-fishing.svg',
      name: 'cat-fishing.svg',
      size: 6,
      mime: 'image/svg+xml',
      data_url: 'data:image/svg+xml;base64,PHN2Zy8+',
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const chip = document.querySelector('.agent-turn-files .agent-turn-file-open');
    body.dataset.trimchip = String(
      chip?.textContent === 'cat-fishing.svg' &&
        !document.querySelector('.agent-assistant .agent-content .agent-file-chip'),
    );
    chip?.click();
    await new Promise((r) => setTimeout(r, 500));
    const previewCall = (globalThis.__pluginArgs ?? []).find((item) => item.name === 'file_preview');
    body.dataset.trimpreview = String(
      previewCall?.args?.path === 'cat-fishing.svg' &&
        previewCall?.args?.session_id === 'session-1',
    );
  }, 1200);`,
  { trimchip: 'true', trimpreview: 'true' },
);
console.log('ui-dom trimmed turn file chip test passed');

await runCheck(
  browser,
  makeStub({ state: stateProducedOnly }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 200));
    const names = [...document.querySelectorAll('.agent-turn-files .agent-turn-file-name')]
      .map((el) => el.textContent)
      .sort();
    const dirs = [...document.querySelectorAll('.agent-turn-files .agent-turn-file-dir')]
      .map((el) => el.textContent)
      .sort();
    const plainCodes = [...document.querySelectorAll('.agent-assistant .agent-content code')]
      .map((code) => code.textContent);
    body.dataset.producedfiles = String(
      names.length === 3 &&
        names[0] === 'dup.txt' &&
        names[1] === 'dup.txt' &&
        names[2] === 'out.md' &&
        dirs[0] === 'a/' &&
        dirs[1] === 'b/' &&
        dirs[2] === 'notes/' &&
        !document.querySelector('.agent-assistant .agent-content .agent-file-chip'),
    );
    body.dataset.plainpaths = String(
      plainCodes.includes('debug.log') &&
        plainCodes.includes('dup.txt') &&
        plainCodes.includes('out.md') &&
        plainCodes.includes('a/dup.txt'),
    );
  }, 1200);`,
  { producedfiles: 'true', plainpaths: 'true' },
);
console.log('ui-dom produced-only file mention test passed');

await runCheck(
  browser,
  makeStub({ state: { ...stateProducedOnly, running: true } }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 400));
    const duringRun = document.querySelectorAll('.agent-turn-files').length;
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'turn_done',
      session_id: 'session-1',
      turn_id: '1',
      messages: ${JSON.stringify(stateProducedOnly.messages)},
      messages_total: ${stateProducedOnly.messages.length},
      messages_offset: 0,
      user_turns_before: 0,
      running: false,
    });
    await new Promise((r) => setTimeout(r, 400));
    body.dataset.turnfilesrunning = String(
      duringRun === 0 && document.querySelectorAll('.agent-turn-files').length === 1,
    );
  }, 800);`,
  { turnfilesrunning: 'true' },
);
console.log('ui-dom running turn hides produced files test passed');

const stateManyFiles = {
  ...stateMarkdown,
  user_prompts: ['批量写文件'],
  messages: [
    { role: 'user', content: '批量写文件', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: Array.from({ length: 12 }, (_, index) => ({
        id: `m${index}`,
        name: 'write_file',
        arguments: JSON.stringify({ path: `out/file-${index + 1}.md`, content: 'x' }),
      })),
      tool_call_id: null,
      image_count: 0,
    },
    ...Array.from({ length: 12 }, (_, index) => ({
      role: 'tool',
      content: 'done',
      tool_calls: [],
      tool_call_id: `m${index}`,
      image_count: 0,
    })),
    { role: 'assistant', content: '全部写完。', tool_calls: [], tool_call_id: null, image_count: 0 },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateManyFiles }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 200));
    const rows = () => [...document.querySelectorAll('.agent-turn-files .agent-turn-file')];
    const more = document.querySelector('.agent-turn-files-more');
    const title = document.querySelector('.agent-turn-files-title')?.textContent ?? '';
    body.dataset.filesdefault = String(
      title === '改动文件 12 个' &&
        rows().length === 5 &&
        more?.textContent.includes('还有 7 个') &&
        rows().every((row) => row.querySelector('.agent-turn-file-reveal')),
    );
    more?.click();
    body.dataset.filesexpanded = String(
      rows().length === 12 &&
        more?.textContent === '收起' &&
        rows()[11]?.querySelector('.agent-turn-file-name')?.textContent === 'file-12.md',
    );
    more?.click();
    body.dataset.filescollapsed = String(rows().length === 5 && more?.textContent.includes('还有 7 个'));
    rows()[0]?.querySelector('.agent-turn-file-open')?.click();
    rows()[0]?.querySelector('.agent-turn-file-reveal')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const calls = globalThis.__pluginArgs ?? [];
    body.dataset.filesactions = String(
      calls.some((item) => item.name === 'file_preview' && item.args?.path === 'out/file-1.md') &&
        calls.some((item) => item.name === 'reveal_path' && item.args?.path === 'out/file-1.md'),
    );
  }, 1200);`,
  { filesdefault: 'true', filesexpanded: 'true', filescollapsed: 'true', filesactions: 'true' },
  4000,
);
console.log('ui-dom turn files limit and expand test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(async () => {
    const body = document.body;
    const mod = await import('/agent-content.js');
    mod.registerContentEnhancer({
      id: 'test-fence',
      priority: 1,
      accepts: ['fence'],
      detect(unit) {
        return unit.lang === 'demo' ? { code: unit.code } : null;
      },
      async render(match, context) {
        await new Promise((r) => setTimeout(r, 20));
        if (context.signal?.aborted) return null;
        const el = document.createElement('div');
        el.className = 'test-fence-rendered';
        el.textContent = 'RENDERED:' + match.code;
        return el;
      },
    });
    const root = document.createElement('div');
    root.innerHTML =
      '<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">demo</span></div><pre><code>hello</code></pre></div>' +
      '<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">other</span></div><pre><code>fallback</code></pre></div>';
    document.body.append(root);
    await mod.enhanceContent(root, {});
    const rendered = root.querySelector('.test-fence-rendered');
    const blocks = [...root.querySelectorAll('.md-code-block')];
    body.dataset.fenceenhance = String(
      rendered?.textContent === 'RENDERED:hello' &&
        blocks.length === 1 &&
        blocks[0].querySelector('.md-code-lang')?.textContent === 'other' &&
        blocks[0].querySelector('pre code')?.textContent === 'fallback',
    );
    const abortRoot = document.createElement('div');
    abortRoot.innerHTML =
      '<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">demo</span></div><pre><code>abort</code></pre></div>';
    document.body.append(abortRoot);
    const controller = new AbortController();
    const pending = mod.enhanceContent(abortRoot, { signal: controller.signal });
    setTimeout(() => controller.abort(), 5);
    await pending;
    body.dataset.fenceabort = String(
      abortRoot.querySelector('.test-fence-rendered') === null &&
        abortRoot.querySelector('.md-code-lang')?.textContent === 'demo',
    );
    mod.registerContentEnhancer({
      id: 'test-fail',
      priority: 1,
      accepts: ['fence'],
      detect(unit) {
        return unit.lang === 'fail' ? { code: unit.code } : null;
      },
      render() {
        throw new Error('render failed');
      },
    });
    const failRoot = document.createElement('div');
    failRoot.innerHTML =
      '<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">fail</span></div><pre><code>keep</code></pre></div>';
    document.body.append(failRoot);
    await mod.enhanceContent(failRoot, {});
    body.dataset.fencefail = String(
      failRoot.querySelectorAll('.md-code-block').length === 1 &&
        failRoot.querySelector('pre code')?.textContent === 'keep',
    );
    mod.registerContentEnhancer({
      id: 'test-unload',
      priority: 1,
      accepts: ['fence'],
      detect(unit) {
        return unit.lang === 'unload' ? { code: unit.code } : null;
      },
      async render() {
        await new Promise((r) => setTimeout(r, 30));
        const el = document.createElement('div');
        el.className = 'test-unload-rendered';
        return el;
      },
    });
    const unloadRoot = document.createElement('div');
    unloadRoot.innerHTML =
      '<div class="md-code-block"><div class="md-code-head"><span class="md-code-lang">unload</span></div><pre><code>gone</code></pre></div>';
    document.body.append(unloadRoot);
    const pendingUnload = mod.enhanceContent(unloadRoot, {});
    unloadRoot.remove();
    await pendingUnload;
    body.dataset.fenceunload = String(document.querySelector('.test-unload-rendered') === null);
  }, 1200);`,
  { fenceenhance: 'true', fenceabort: 'true', fencefail: 'true', fenceunload: 'true' },
);
console.log('ui-dom content pipeline fence test passed');

const stateMermaid = {
  ...stateMarkdown,
  user_prompts: ['画图'],
  messages: [
    { role: 'user', content: '画图', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '正常图：\n\n```mermaid\nflowchart LR\n  A[开始] --> B[结束]\n```\n\n坏图：\n\n```mermaid\nnot a mermaid diagram\n```\n',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateMermaid }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 2800));
    const rendered = [...document.querySelectorAll('.agent-mermaid-rendered')];
    const codeBlocks = [...document.querySelectorAll('.agent-assistant .md-code-block')];
    const beforeTheme = document.querySelector('.agent-mermaid-rendered')?.dataset.mermaidTheme;
    body.dataset.mermaid = String(
      rendered.length === 1 &&
        Boolean(rendered[0].querySelector('svg')) &&
        codeBlocks.length === 1 &&
        codeBlocks[0].textContent.includes('not a mermaid diagram'),
    );
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'text_delta',
        delta: '\\n\`\`\`mermaid\\nflowchart LR\\n  X --> Y',
      },
    });
    await new Promise((r) => setTimeout(r, 250));
    const stillCode = document.querySelectorAll('.agent-mermaid-rendered').length === 1;
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'text_delta',
        delta: '\\n\`\`\`',
      },
    });
    await new Promise((r) => setTimeout(r, 500));
    const renderedAll = [...document.querySelectorAll('.agent-mermaid-rendered')];
    body.dataset.mermaidstream = String(
      stillCode &&
        renderedAll.length === 2 &&
        renderedAll.every((node) => Boolean(node.querySelector('svg'))) &&
        document.querySelectorAll('.agent-assistant .md-code-block').length === 1,
    );
    const fullscreenButtons = [...document.querySelectorAll('.agent-mermaid-fullscreen')];
    fullscreenButtons[0]?.click();
    await new Promise((r) => setTimeout(r, 80));
    const overlay = document.querySelector('.agent-mermaid-overlay');
    const overlayHasSvg = Boolean(overlay?.querySelector('.agent-mermaid-modal-body svg'));
    overlay?.querySelector('.agent-mermaid-modal-close')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const closedByButton = !document.querySelector('.agent-mermaid-overlay');
    fullscreenButtons[1]?.click();
    await new Promise((r) => setTimeout(r, 80));
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await new Promise((r) => setTimeout(r, 80));
    const closedByEscape = !document.querySelector('.agent-mermaid-overlay');
    body.dataset.mermaidfullscreen = String(
      fullscreenButtons.length === 2 &&
        renderedAll.every((node) => Boolean(node.querySelector('.agent-mermaid-fullscreen'))) &&
        overlayHasSvg &&
        closedByButton &&
        closedByEscape,
    );
    const current = document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
    document.querySelector('.agent-theme-toggle')?.click();
    await new Promise((r) => setTimeout(r, 1800));
    const afterAll = [...document.querySelectorAll('.agent-mermaid-rendered')];
    body.dataset.mermaidtheme = String(
      beforeTheme === current &&
        afterAll.length === 2 &&
        afterAll.every(
          (node) =>
            node.dataset.mermaidTheme === (current === 'dark' ? 'light' : 'dark') &&
            Boolean(node.querySelector('svg')),
        ),
    );
  }, 1200);`,
  { mermaid: 'true', mermaidstream: 'true', mermaidfullscreen: 'true', mermaidtheme: 'true' },
  8000,
);
console.log('ui-dom mermaid content extension test passed');

const questionContent =
  '请选择：\n\n```question\n{"id":"deploy-mode","title":"选择部署方式","description":"挑一个方案","multiple":false,"options":[{"id":"docker","label":"Docker 部署"},{"id":"native","label":"原生二进制"}]}\n```\n\n```question\n{"id":"features","title":"需要哪些功能","multiple":true,"options":[{"id":"logs","label":"日志"},{"id":"metrics","label":"指标"},{"id":"alerts","label":"告警"}]}\n```';

const stateQuestion = {
  ...stateMarkdown,
  user_prompts: ['选部署'],
  messages: [
    { role: 'user', content: '选部署', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: questionContent,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateQuestion }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const widgets = [...document.querySelectorAll('.agent-question')];
    const first = widgets[0];
    const second = widgets[1];
    const firstInputs = first ? [...first.querySelectorAll('input')] : [];
    const secondInputs = second ? [...second.querySelectorAll('input')] : [];
    const numbers = widgets.map(
      (item) => item.querySelector('.agent-question-number')?.textContent,
    );
    const firstKeys = first
      ? [...first.querySelectorAll('.agent-question-option-key')].map((node) => node.textContent)
      : [];
    const secondKeys = second
      ? [...second.querySelectorAll('.agent-question-option-key')].map((node) => node.textContent)
      : [];
    body.dataset.qrender = String(
      widgets.length === 2 &&
        firstInputs.length === 2 &&
        firstInputs.every((input) => input.type === 'radio') &&
        secondInputs.length === 3 &&
        secondInputs.every((input) => input.type === 'checkbox') &&
        numbers.join(',') === 'Q1,Q2' &&
        firstKeys.join(',') === 'A,B' &&
        secondKeys.join(',') === 'A,B,C',
    );
    firstInputs[0]?.click();
    secondInputs[0]?.click();
    secondInputs[2]?.click();
    await new Promise((r) => setTimeout(r, 60));
    const send = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.qsend = String(Boolean(send && !send.disabled));

    // 刷新会重画虚拟列表；选择应通过 store 恢复。
    document.querySelector('[data-agent-id="refresh_button"]')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const restored = [...document.querySelectorAll('.agent-question')];
    const restoredFirst = restored[0] ? [...restored[0].querySelectorAll('input')] : [];
    const restoredSecond = restored[1] ? [...restored[1].querySelectorAll('input')] : [];
    body.dataset.qrestore = String(
      restored.length === 2 &&
        restoredFirst[0]?.checked === true &&
        restoredFirst[1]?.checked === false &&
        restoredSecond[0]?.checked === true &&
        restoredSecond[2]?.checked === true,
    );

    document.querySelector('[data-agent-id="send_button"]')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const chat = (globalThis.__pluginArgs ?? []).find((call) => call.name === 'chat');
    const responses = chat?.args?.interaction_responses;
    body.dataset.qsubmit = String(
      Boolean(chat) &&
        chat.args.prompt === '' &&
        Array.isArray(responses) &&
        responses.length === 2 &&
        Object.keys(responses[0]).sort().join(',') ===
          'interactionId,kind,selected,sourceMessageIndex' &&
        responses[0].kind === 'question' &&
        responses[0].interactionId === 'deploy-mode' &&
        responses[0].sourceMessageIndex === 1 &&
        responses[0].selected.join(',') === 'docker' &&
        responses[1].interactionId === 'features' &&
        responses[1].selected.join(',') === 'logs,alerts',
    );
    await new Promise((r) => setTimeout(r, 120));
    const answered = [...document.querySelectorAll('.agent-question')];
    const a1 = answered[0] ? [...answered[0].querySelectorAll('input')] : [];
    const a2 = answered[1] ? [...answered[1].querySelectorAll('input')] : [];
    body.dataset.qanswered = String(
      answered.length === 2 &&
        answered.every((item) => item.classList.contains('is-answered')) &&
        answered.every((item) => !item.classList.contains('is-readonly')) &&
        a1[0]?.checked === true &&
        a1.every((input) => input.disabled) &&
        a2[0]?.checked === true &&
        a2[2]?.checked === true &&
        a2.every((input) => input.disabled),
    );
    const summaries = [...document.querySelectorAll('.agent-user-interaction-summary')]
      .map((node) => node.textContent)
      .join('|');
    body.dataset.qsummary = String(
      summaries.includes('Q1:A;Q2:AC') && !summaries.includes('已选择'),
    );
  }, 1200);`,
  { qrender: 'true', qsend: 'true', qrestore: 'true', qsubmit: 'true', qanswered: 'true', qsummary: 'true' },
  5000,
);
console.log('ui-dom question interaction test passed');

await runCheck(
  browser,
  makeStub({ state: stateQuestion }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    let widgets = [...document.querySelectorAll('.agent-question')];
    const inputs = widgets.map((item) => item.querySelector('.agent-question-free-text'));
    const first = inputs[0];
    if (first) {
      first.value = '先做小范围验证';
      first.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await new Promise((r) => setTimeout(r, 80));
    const send = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.qtextready = String(
      widgets.length === 2 &&
        inputs.every((input) => input && input.maxLength === 4000) &&
        !send?.disabled,
    );

    document.querySelector('[data-agent-id="refresh_button"]')?.click();
    await new Promise((r) => setTimeout(r, 500));
    widgets = [...document.querySelectorAll('.agent-question')];
    body.dataset.qtextrestore = String(
      widgets[0]?.querySelector('.agent-question-free-text')?.value === '先做小范围验证',
    );

    document.querySelector('[data-agent-id="send_button"]')?.click();
    await new Promise((r) => setTimeout(r, 220));
    const chat = (globalThis.__pluginArgs ?? []).find((call) => call.name === 'chat');
    const responses = chat?.args?.interaction_responses;
    body.dataset.qtextsubmit = String(
      Array.isArray(responses) &&
        responses.length === 1 &&
        responses[0].interactionId === 'deploy-mode' &&
        responses[0].selected.length === 0 &&
        responses[0].freeText === '先做小范围验证',
    );
    await new Promise((r) => setTimeout(r, 120));
    const answered = document.querySelector('.agent-question');
    const summary = [...document.querySelectorAll('.agent-user-interaction-summary')]
      .map((node) => node.textContent)
      .join('|');
    body.dataset.qtextanswered = String(
      answered?.classList.contains('is-answered') &&
        answered?.querySelector('.agent-question-free-text')?.disabled === true &&
        summary.includes('自由填写：先做小范围验证'),
    );
  }, 1200);`,
  { qtextready: 'true', qtextrestore: 'true', qtextsubmit: 'true', qtextanswered: 'true' },
  6000,
);
console.log('ui-dom question free-text test passed');

const stateQuestionBatches = {
  ...stateMarkdown,
  user_prompts: ['并行结果'],
  messages: [
    { role: 'user', content: '并行结果', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content:
        '```question\n{"id":"batch-a","title":"第一批","multiple":false,"options":[{"id":"a","label":"选项甲"},{"id":"b","label":"选项乙"}]}\n```',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'assistant',
      content:
        '```question\n{"id":"batch-b","title":"第二批","multiple":false,"options":[{"id":"x","label":"选项丙"},{"id":"y","label":"选项丁"}]}\n```',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
  question_ordinals: [
    { sourceMessageIndex: 1, interactionId: 'batch-a', ordinal: 2 },
    { sourceMessageIndex: 2, interactionId: 'batch-b', ordinal: 3 },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateQuestionBatches }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const widgets = [...document.querySelectorAll('.agent-question')];
    const numbers = widgets.map(
      (item) => item.querySelector('.agent-question-number')?.textContent,
    );
    body.dataset.qbatchnumbers = String(
      widgets.length === 2 && numbers.join(',') === 'Q2,Q3',
    );
    widgets[0]?.querySelector('input')?.click();
    widgets[1]?.querySelector('input')?.click();
    await new Promise((r) => setTimeout(r, 80));
    document.querySelector('[data-agent-id="send_button"]')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const summaries = [...document.querySelectorAll('.agent-user-interaction-summary')]
      .map((node) => node.textContent)
      .join('|');
    body.dataset.qbatchsummary = String(summaries.includes('Q2:A;Q3:A'));
  }, 1200);`,
  { qbatchnumbers: 'true', qbatchsummary: 'true' },
  4000,
);
console.log('ui-dom question multiple batches in one turn test passed');

const stateQuestionBatchesWithoutMap = {
  ...stateQuestionBatches,
  question_ordinals: undefined,
};
await runCheck(
  browser,
  makeStub({ state: stateQuestionBatchesWithoutMap }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const widgets = [...document.querySelectorAll('.agent-question')];
    const numbers = widgets.map(
      (item) => item.querySelector('.agent-question-number')?.textContent,
    );
    body.dataset.qbatchfallback = String(
      widgets.length === 2 && numbers.join(',') === 'Q1,Q2',
    );
  }, 1200);`,
  { qbatchfallback: 'true' },
  4000,
);
console.log('ui-dom question multiple batches fallback numbering test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateQuestion,
      running: true,
      messages: [stateQuestion.messages[0]],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: ${JSON.stringify(questionContent)} },
    });
    await new Promise((r) => setTimeout(r, 350));
    const widgets = [...document.querySelectorAll('.agent-question')];
    const inputs = widgets.flatMap((widget) => [...widget.querySelectorAll('input')]);
    const numbers = widgets.map(
      (item) => item.querySelector('.agent-question-number')?.textContent,
    );
    body.dataset.qstream = String(
      widgets.length === 2 &&
        inputs.length === 5 &&
        inputs.every((input) => input.disabled) &&
        widgets.every((item) => item.classList.contains('is-readonly')) &&
        numbers.join(',') === 'Q1,Q2' &&
        !document.querySelector('.agent-question-status') &&
        !document.querySelector('.agent-question-hint') &&
        document.querySelectorAll('.md-code-block').length === 0,
    );
  }, 1000);`,
  { qstream: 'true' },
  4000,
);
console.log('ui-dom question streaming preview test passed');

await runCheck(
  browser,
  makeStub({ state: stateQuestion, chatError: '模型连接失败' }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const input = document.querySelector('.agent-question input');
    input?.click();
    await new Promise((r) => setTimeout(r, 60));
    document.querySelector('[data-agent-id="send_button"]')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const after = document.querySelector('.agent-question input');
    const send = document.querySelector('[data-agent-id="send_button"]');
    body.dataset.qrollback = String(
      after?.checked === true &&
        after?.disabled === false &&
        !document.querySelector('.agent-question')?.classList.contains('is-answered') &&
        send?.disabled === false &&
        !document.querySelector('.agent-user-interaction-summary') &&
        body.textContent.includes('模型连接失败'),
    );
  }, 1200);`,
  { qrollback: 'true' },
  4000,
);
console.log('ui-dom question error rollback test passed');

const stateQuestionAnswered = {
  ...stateMarkdown,
  user_prompts: ['选部署', ''],
  user_attachments: [[], []],
  user_message_times: [1, 2],
  last_user_at: 2,
  messages: [
    { role: 'user', content: '选部署', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: questionContent,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'user',
      content: '[交互选择]',
      interaction_responses: [
        { kind: 'question', interactionId: 'deploy-mode', sourceMessageIndex: 1, selected: ['docker'] },
        { kind: 'question', interactionId: 'features', sourceMessageIndex: 1, selected: ['logs', 'metrics'] },
      ],
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateQuestionAnswered }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const widgets = [...document.querySelectorAll('.agent-question')];
    const controls = widgets.flatMap((item) => [...item.querySelectorAll('input')]);
    const summaries = [...document.querySelectorAll('.agent-user-interaction-summary')]
      .map((node) => node.textContent)
      .join('|');
    body.dataset.qreload = String(
      widgets.length === 2 &&
        widgets.every((item) => item.classList.contains('is-answered')) &&
        controls.length === 5 &&
        controls.every((input) => input.disabled) &&
        controls.filter((input) => input.checked).length === 3 &&
        summaries.includes('Q1:A;Q2:AB'),
    );
  }, 1200);`,
  { qreload: 'true' },
  4000,
);
console.log('ui-dom question reload answered test passed');

const panelExtensions = {
  ok: true,
  protocol: 1,
  revision: 1,
  types: [
    { id: 'content', label: '内容渲染', description: '', permissions: [] },
    { id: 'panel', label: '面板', description: '', permissions: ['context.read', 'composer.insert', 'file.open', 'file.reveal'] },
    { id: 'interactive', label: '交互', description: '', permissions: [] },
  ],
  extensions: [
    {
      id: 'deck/board',
      pluginId: 'deck',
      extensionId: 'board',
      title: '任务板',
      description: '本地任务板面板',
      type: 'panel',
      typeLabel: '面板',
      entry: 'panel.html',
      permissions: ['context.read', 'composer.insert', 'file.open', 'file.reveal'],
      placement: 'topbar',
      icon: 'layers',
      source: { kind: 'plugin', pluginId: 'deck', version: '0.1.0', enabled: true },
      enabled: true,
      status: 'active',
      reason: null,
      configurable: true,
    },
    {
      id: 'deck/sidebar',
      pluginId: 'deck',
      extensionId: 'sidebar',
      title: '侧边板',
      description: '侧栏入口',
      type: 'panel',
      typeLabel: '面板',
      entry: 'panel.html',
      permissions: ['context.read'],
      placement: 'sidebar',
      icon: 'layers',
      source: { kind: 'plugin', pluginId: 'deck', version: '0.1.0', enabled: true },
      enabled: true,
      status: 'active',
      reason: null,
      configurable: true,
    },
    {
      id: 'deck/drawer',
      pluginId: 'deck',
      extensionId: 'drawer',
      title: '抽屉板',
      description: '抽屉入口',
      type: 'panel',
      typeLabel: '面板',
      entry: 'panel.html',
      permissions: ['context.read'],
      placement: 'drawer',
      icon: 'layers',
      source: { kind: 'plugin', pluginId: 'deck', version: '0.1.0', enabled: true },
      enabled: true,
      status: 'active',
      reason: null,
      configurable: true,
    },
    {
      id: 'deck/composer',
      pluginId: 'deck',
      extensionId: 'composer',
      title: '输入框上方板',
      description: '输入框上方入口',
      type: 'panel',
      typeLabel: '面板',
      entry: 'panel.html',
      permissions: ['context.read', 'composer.insert', 'file.open', 'file.reveal'],
      placement: 'composer',
      icon: 'icons/deck.svg',
      source: { kind: 'plugin', pluginId: 'deck', version: '0.1.0', enabled: true },
      enabled: true,
      status: 'active',
      reason: null,
      configurable: true,
    },
  ],
  warnings: [],
};

const statePanel = {
  ...stateMarkdown,
  sessions: [
    {
      ...stateMarkdown.sessions[0],
      id: 'session-1',
      title: '会话一',
      active: true,
      workspace: 'D:\\work\\proj-a\\default',
    },
    {
      ...stateMarkdown.sessions[0],
      id: 'session-2',
      title: '会话二',
      active: false,
      workspace: 'D:\\work\\proj-a\\other',
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: statePanel }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 400));
    const row = (name) =>
      [...document.querySelectorAll('.agent-session-row')].find((item) =>
        item.textContent.includes(name),
      );
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'cancelled' },
    });
    await new Promise((r) => setTimeout(r, 120));
    row('会话二')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const interrupted = row('会话一')?.querySelector('.agent-session-dot.interrupted');
    const green = row('会话一')?.querySelector('.agent-session-dot.done');
    row('会话一')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const cleared = row('会话一')?.querySelector('.agent-session-dot.interrupted');
    body.dataset.interrupteddot = String(Boolean(interrupted) && !green && !cleared);
  }, 400);`,
  { interrupteddot: 'true' },
);
console.log('ui-dom interrupted session dot test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 400));
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    const row = (name) =>
      [...document.querySelectorAll('.agent-session-row')].find((item) =>
        item.textContent.includes(name),
      );
    input.value = '会话一草稿';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    row('会话二')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const secondInitial = input.value;
    input.value = '会话二草稿';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    row('会话一')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const firstRestored = input.value;
    row('会话二')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const secondRestored = input.value;
    body.dataset.drafts = String(
      secondInitial === '' &&
        firstRestored === '会话一草稿' &&
        secondRestored === '会话二草稿',
    );
  }, 400);`,
  { drafts: 'true' },
);
console.log('ui-dom per-session input draft test passed');

await runCheck(
  browser,
  makeStub({
    state: statePanel,
    extensions: panelExtensions,
    filePreview: { ok: true, kind: 'text', path: 'README.md', name: 'README.md', text: 'hello', reveal_supported: true },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const entry = document.querySelector('[data-panel-extension="deck/board"]');
    const sidebarEntry = document.querySelector('[data-panel-extension="deck/sidebar"]');
    const drawerEntry = document.querySelector('[data-panel-extension="deck/drawer"]');
    const composerEntry = document.querySelector(
      '.agent-panel-entry-composer[data-panel-extension="deck/composer"]',
    );
    const composerRegion = document.querySelector('.agent-panel-entries-composer');
    const emptyDrawerProbe = document.createElement('div');
    emptyDrawerProbe.className = 'agent-panel-drawer';
    document.body.append(emptyDrawerProbe);
    const emptyDrawerHidden = getComputedStyle(emptyDrawerProbe).display === 'none';
    emptyDrawerProbe.remove();
    const footer = document.querySelector('.agent-sidebar-footer');
    const footerRect = footer?.getBoundingClientRect();
    const versionRect = footer?.querySelector('.agent-sidebar-version')?.getBoundingClientRect();
    const sidebarRect = sidebarEntry?.getBoundingClientRect();
    body.dataset.panelversionright = String(
      Boolean(footerRect && versionRect && sidebarRect) &&
        versionRect.right >= footerRect.right - 20 &&
        versionRect.right <= footerRect.right &&
        sidebarRect.right <= versionRect.left + 1,
    );
    body.dataset.panelentry = String(
      emptyDrawerHidden &&
        Boolean(entry) &&
        Boolean(entry.closest('[data-agent-id="header_actions"]')) &&
        Boolean(sidebarEntry) &&
        Boolean(sidebarEntry.closest('[data-agent-id="sidebar_footer"]')) &&
        Boolean(drawerEntry) &&
        Boolean(drawerEntry.closest('.agent-panel-drawer')) &&
        Boolean(composerEntry) &&
        Boolean(composerEntry.closest('.agent-panel-entries-composer')) &&
        composerRegion?.nextElementSibling?.classList.contains('agent-composer-box') &&
        entry.scrollWidth <= entry.clientWidth + 1,
    );
    entry?.click();
    await new Promise((r) => setTimeout(r, 700));
    let iframe = document.querySelector('.agent-panel-frame');
    let overlay = document.querySelector('.agent-panel-overlay');
    const received = () => {
      try {
        return JSON.parse(iframe?.contentDocument?.body?.dataset.received ?? '[]');
      } catch {
        return [];
      }
    };
    const init = received().find((item) => item.type === 'init');
    body.dataset.panelopen = String(
      Boolean(overlay && iframe) &&
        !document.querySelector('.agent-panel-header') &&
        String(iframe?.src).includes('/plugin-ui/deck/tok/panel.html') &&
        Boolean(init) &&
        init.sessionId === 'session-1' &&
        init.workspace === 'D:\\\\work\\\\proj-a\\\\default' &&
        Boolean(init.theme) &&
        Boolean(init.locale) &&
        (globalThis.__hostRequests ?? []).some(
          (call) =>
            call.path === '/api/v1/plugins/deck/ui-token' &&
            call.init?.method === 'POST',
        ),
    );
    const resizeHandle = document.querySelector('.agent-panel-resize');
    const panelCard = document.querySelector('.agent-panel-card');
    resizeHandle?.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }));
    body.dataset.panelresize = String(
      Boolean(resizeHandle) &&
        resizeHandle.getAttribute('role') === 'separator' &&
        Boolean(panelCard?.style.width) &&
        resizeHandle.getAttribute('aria-valuenow') ===
          String(Math.round(parseFloat(panelCard.style.width))),
    );
    const summaryFrame = document.querySelector('.agent-panel-summary-frame');
    summaryFrame?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'summary',
      items: [
        {
          id: 'entry',
          label: '#42',
          tone: 'blue',
          icon: 'mapPin',
          title: '当前任务：#42（未完成）',
          action: { type: 'open', view: 'task' },
        },
        {
          id: 'maps',
          label: '需求列表',
          tone: 'purple',
          icon: 'map',
          action: { type: 'open', view: 'maps' },
        },
        {
          id: 'takeable',
          label: '可接',
          count: 3,
          tone: 'green',
          icon: 'target',
          title: '可接 = 未认领可执行的任务数',
          action: { type: 'filter', filter: 'takeable', label: '' },
        },
        {
          id: 'fixate',
          label: '沉淀',
          tone: 'purple',
          icon: 'note',
          action: { type: 'insertPrompt', text: '请沉淀结论' },
        },
        {
          id: 'environment',
          label: '环境配置',
          tone: 'gray',
          icon: 'settings',
          action: { type: 'open', view: 'environment' },
        },
      ],
    });
    await new Promise((r) => setTimeout(r, 220));
    const summarySeg = document.querySelector(
      '.agent-composer-seg[data-composer-segment="takeable"]',
    );
    const fixateSeg = document.querySelector('.agent-composer-seg[data-composer-segment="fixate"]');
    const envSeg = document.querySelector(
      '.agent-composer-seg[data-composer-segment="environment"]',
    );
    const mapsSeg = document.querySelector('.agent-composer-seg[data-composer-segment="maps"]');
    const entryButton = document.querySelector(
      '.agent-panel-entry-composer[data-panel-extension="deck/composer"]',
    );
    const entryDuplicated = Boolean(
      document.querySelector('.agent-composer-seg[data-composer-segment="entry"]'),
    );
    const summaryRendered = Boolean(
      summarySeg?.classList.contains('is-green') &&
        summarySeg?.textContent.includes('可接') &&
        summarySeg?.textContent.includes('3') &&
        Boolean(summaryFrame) &&
        entryButton?.dataset?.composerEntry === 'true' &&
        entryButton?.classList.contains('is-blue') &&
        entryButton?.textContent.includes('#42') &&
        entryButton?.querySelector('svg path')?.getAttribute('d') ===
          'M20 10c0 6-8 12-8 12S4 16 4 10a8 8 0 1 1 16 0ZM12 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z' &&
        getComputedStyle(entryButton).fontSize === '11px' &&
        getComputedStyle(entryButton).fontWeight === '400' &&
        getComputedStyle(mapsSeg).fontSize === '11px' &&
        getComputedStyle(mapsSeg).fontWeight === '400' &&
        !entryDuplicated &&
        mapsSeg?.textContent.includes('需求列表') &&
        envSeg?.textContent.includes('环境配置'),
    );
    summarySeg?.click();
    await new Promise((r) => setTimeout(r, 300));
    iframe = document.querySelector('.agent-panel-frame');
    overlay = document.querySelector('.agent-panel-overlay');
    const summaryFilterInit = received().find((item) => item.type === 'init');
    envSeg?.click();
    await new Promise((r) => setTimeout(r, 160));
    const envViewMessage = received().some(
      (item) => item.type === 'view' && item.view === 'environment',
    );
    fixateSeg?.click();
    await new Promise((r) => setTimeout(r, 220));
    body.dataset.panelsummary = String(
      summaryRendered &&
        Boolean(iframe) &&
        Boolean(overlay) &&
        summaryFilterInit?.filter?.group === 'takeable' &&
        envViewMessage &&
        document.querySelector('[data-agent-id="prompt_input"] textarea')?.value ===
          '请沉淀结论',
    );
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 120));
    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 500));
    iframe = document.querySelector('.agent-panel-frame');
    overlay = document.querySelector('.agent-panel-overlay');
    const initialTheme = init?.theme;
    document.querySelector('.agent-theme-toggle')?.click();
    await new Promise((r) => setTimeout(r, 120));
    const themeMessage = received().find((item) => item.type === 'theme');
    body.dataset.paneltheme = String(
      Boolean(themeMessage) &&
        themeMessage.theme !== initialTheme &&
        themeMessage.theme === document.documentElement.getAttribute('data-theme'),
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'insertPrompt',
      text: '继续任务',
      send: false,
    });
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.panelfill = String(
      document.querySelector('[data-agent-id="prompt_input"] textarea')?.value === '继续任务',
    );
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'newSession',
      text: '新会话任务',
      title: '修复 PDF 编辑权限',
    });
    await new Promise((r) => setTimeout(r, 450));
    body.dataset.panelsession = String(
      document.querySelector('[data-agent-id="prompt_input"] textarea')?.value === '新会话任务' &&
        (globalThis.__pluginArgs ?? []).some(
          (call) =>
            call.name === 'session_new' && call.args?.title === '修复 PDF 编辑权限',
        ),
    );

    const panelFiles = new DataTransfer();
    panelFiles.items.add(
      new File([new Uint8Array([1, 2, 3, 4])], 'req-shot.png', { type: 'image/png' }),
    );
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'newSession',
      text: '带图需求',
      title: '带图需求',
      attachments: [...panelFiles.files],
    });
    await new Promise((r) => setTimeout(r, 800));
    body.dataset.panelattachments = String(
      (globalThis.__uploadedBlobs ?? []).some((item) => item.name === 'req-shot.png') &&
        (globalThis.__pluginArgs ?? []).some(
          (call) => call.name === 'attachment_upload' && call.args?.name === 'req-shot.png',
        ) &&
        document.querySelectorAll('.agent-attachment-image').length === 1,
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'insertPrompt',
      text: '开始任务',
      send: true,
    });
    await new Promise((r) => setTimeout(r, 160));
    body.dataset.panelsend = String(
      (globalThis.__pluginArgs ?? []).some(
        (call) => call.name === 'chat' && call.args.prompt === '开始任务',
      ),
    );

    for (const handler of globalThis.__agentHandlers ?? []) {
      handler.onMessage?.('notifications/message', {
        type: 'agent_event',
        event: {
          type: 'tool_call_completed',
          tool_name: 'deck_issue_patch',
          success: true,
        },
      });
    }
    await new Promise((r) => setTimeout(r, 180));
    body.dataset.panelwrite = String(
      received().some((item) => item.type === 'refresh' && item.reason === 'tool-write'),
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'openFile',
      path: 'README.md',
      workspace: 'D:\\\\work\\\\other',
    });
    await new Promise((r) => setTimeout(r, 220));
    body.dataset.panelopenfile = String(
      (globalThis.__pluginArgs ?? []).some(
        (call) =>
          call.name === 'file_preview' &&
          call.args.path === 'README.md' &&
          call.args.workspace === 'D:\\\\work\\\\other',
      ),
    );
    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 500));
    iframe = document.querySelector('.agent-panel-frame');
    const fileRevealButton = [...document.querySelectorAll('.agent-file-page-actions button')].find(
      (node) => node.title === '在资源管理器中定位',
    );
    fileRevealButton?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.panelopenfilereveal = String(
      (globalThis.__pluginArgs ?? []).some(
        (call) =>
          call.name === 'reveal_path' &&
          call.args.path === 'README.md' &&
          call.args.workspace === 'D:\\\\work\\\\other',
      ) && Boolean(fileRevealButton),
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'revealPath',
      path: 'docs/readme.md',
    });
    await new Promise((r) => setTimeout(r, 100));
    body.dataset.panelreveal = String(
      (globalThis.__pluginArgs ?? []).some(
        (call) => call.name === 'reveal_path' && call.args.path === 'docs/readme.md',
      ),
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'notify',
      message: '面板通知',
      level: 'info',
    });
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 2,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 100));
    body.dataset.panelnotify = String(
      document.body.textContent.includes('面板通知') &&
        Boolean(document.querySelector('.agent-panel-overlay')),
    );

    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.panelclose = String(
      !document.querySelector('.agent-panel-overlay') &&
        !document.querySelector('.agent-panel-frame') &&
        !document.querySelector('.agent-panel-entry.is-active'),
    );

    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 600));
    const reopenedForFocus = Boolean(document.querySelector('.agent-panel-overlay'));
    const chatInput = document.querySelector('[data-agent-id="prompt_input"] textarea');
    chatInput?.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    chatInput?.focus();
    await new Promise((r) => setTimeout(r, 180));
    body.dataset.panelfocus = String(
      reopenedForFocus &&
        Boolean(chatInput) &&
        !document.querySelector('.agent-panel-overlay') &&
        !document.querySelector('.agent-panel-frame'),
    );
    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 600));
    const secondSession = [...document.querySelectorAll('.agent-session-row')].find((row) =>
      row.textContent.includes('会话二'),
    );
    secondSession?.click();
    await new Promise((r) => setTimeout(r, 500));
    body.dataset.panelswitch = String(
      Boolean(secondSession) &&
        !document.querySelector('.agent-panel-overlay') &&
        !document.querySelector('.agent-panel-frame') &&
        (globalThis.__hostRequests ?? []).filter(
          (call) => call.path === '/api/v1/plugins/deck/ui-token',
        ).length >= 2 &&
        document.body.textContent.includes('会话二'),
    );
  }, 1200);`,
  {
    panelentry: 'true',
    panelversionright: 'true',
    panelopen: 'true',
    paneltheme: 'true',
    panelfill: 'true',
    panelsession: 'true',
    panelattachments: 'true',
    panelsend: 'true',
    panelopenfile: 'true',
    panelopenfilereveal: 'true',
    panelreveal: 'true',
    panelnotify: 'true',
    panelclose: 'true',
    panelresize: 'true',
    panelfocus: 'true',
    panelsummary: 'true',
    panelwrite: 'true',
    panelswitch: 'true',
  },
  15000,
  '1400,900',
);
console.log('ui-dom panel host bridge test passed');

await runCheck(
  browser,
  makeStub({
    state: statePanel,
    extensions: panelExtensions,
    panelTokenError: '令牌接口不可用',
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 350));
    const overlay = document.querySelector('.agent-panel-overlay');
    const errorBox = document.querySelector('.agent-panel-error');
    body.dataset.panelerror = String(
      Boolean(overlay) &&
        Boolean(errorBox) &&
        !errorBox.hidden &&
        !document.querySelector('.agent-panel-frame') &&
        errorBox.textContent.includes('令牌接口不可用'),
    );
    document.querySelector('.agent-panel-error-close')?.click();
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.panelerrorclose = String(
      !document.querySelector('.agent-panel-overlay'),
    );
  }, 1200);`,
  { panelerror: 'true', panelerrorclose: 'true' },
  4000,
);
console.log('ui-dom panel host error test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateMarkdown,
      model: 'mock',
      context_tokens: 22000,
      context_window: 128000,
      compaction_threshold: 96000,
      model_selection: {
        provider: 'default',
        model: 'mock',
        reasoning_effort: null,
        base_url: 'http://127.0.0.1:1/v1',
        api_key: 'config',
      },
    },
    presets: {
      ok: true,
      active: 'standard',
      model: 'mock',
      base_url: 'http://127.0.0.1:1/v1',
      presets: [
        {
          id: 'standard',
          name: 'Standard',
          description: '沿用插件配置的技能、附加提示词与审批策略',
          builtin: true,
          active: true,
          system_prompt: null,
          skills_root: null,
          auto_approve: null,
          approval_timeout_secs: null,
        },
      ],
      defaults: {
        model: 'mock',
        base_url: 'http://127.0.0.1:1/v1',
        skills_root: '',
        auto_approve: false,
        approval_timeout_secs: 300,
      },
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    body.dataset.modelnav = String(!nav.some((node) => node.textContent.includes('模型配置')));
    document.querySelector('.agent-settings-close')?.click();
    await new Promise((r) => setTimeout(r, 120));
    const modelSelect = document.querySelector('.agent-model-select');
    const effortSelect = document.querySelector('.agent-effort-select');
    body.dataset.modelselectors = String(
      modelSelect?.tagName === 'BUTTON' &&
        effortSelect?.tagName === 'BUTTON' &&
        !effortSelect.hidden &&
        getComputedStyle(effortSelect).display !== 'none',
    );
    let modelMenuOpen = false;
    let modelMenuClosed = false;
    let optionCount = 0;
    if (modelSelect) {
      modelSelect.click();
      const menu = document.querySelector('.agent-model-menu');
      modelMenuOpen = Boolean(menu && !menu.hidden);
      const options = [...(menu?.querySelectorAll('.agent-model-option') ?? [])];
      optionCount = options.length;
      options.find((node) => node.textContent.includes('Mock Fast'))?.click();
      modelMenuClosed = Boolean(menu && menu.hidden);
    }
    await new Promise((r) => setTimeout(r, 300));
    const args = (globalThis.__pluginArgs ?? []).filter((entry) => entry.name === 'session_set_options');
    const last = args[args.length - 1]?.args ?? {};
    const usage = document.querySelector('.agent-composer-usage');
    const fastUsageText = usage?.textContent ?? '';
    let effortHidden = false;
    if (modelSelect) {
      modelSelect.click();
      const menu = document.querySelector('.agent-model-menu');
      [...(menu?.querySelectorAll('.agent-model-option') ?? [])]
        .find((node) => node.textContent.includes('Mock Plain'))
        ?.click();
      await new Promise((r) => setTimeout(r, 300));
      effortHidden = Boolean(
        effortSelect?.hidden && getComputedStyle(effortSelect).display === 'none',
      );
    }
    const plainUsageText = usage?.textContent ?? '';
    usage?.click();
    await new Promise((r) => setTimeout(r, 150));
    const usageModalText = document.querySelector('.agent-usage-dialog')?.textContent ?? '';
    body.dataset.modelselect = String(
      last.provider === 'default' &&
        last.model === 'mock-fast' &&
        modelMenuOpen &&
        modelMenuClosed &&
        optionCount >= 2 &&
        effortHidden,
    );
    body.dataset.contextsync = String(
      fastUsageText.includes('22K/66K') &&
        plainUsageText.includes('22K/1M') &&
        usageModalText.includes('22K / 1M tokens') &&
        usageModalText.includes('750K'),
    );
  }, 1200);`,
  { modelnav: 'true', modelselectors: 'true', modelselect: 'true', contextsync: 'true' },
  4000,
);
console.log('ui-dom session model selector test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    presets: {
      ok: true,
      active: 'standard',
      model: 'deepseek-flash',
      base_url: 'http://127.0.0.1:1/v1',
      model_config: { model: 'deepseek-flash', base_url: null },
      presets: [
        {
          id: 'standard',
          name: 'Standard',
          description: '沿用',
          builtin: true,
          active: true,
          tool_groups: null,
          host_tools: null,
          resident_host_tools: null,
          resident_builtin_tools: null,
        },
        {
          id: 'coding',
          name: '编程模式',
          description: '带 Deck 任务面板工具的编程预设',
          builtin: true,
          customized: true,
          active: false,
          tool_groups: [],
          host_tools: null,
          resident_host_tools: ['svcd.services', 'deck_context'],
          resident_builtin_tools: ['read_file', 'grep'],
        },
        {
          id: 'custom-filter',
          name: '自定义过滤',
          description: '限制宿主工具',
          builtin: false,
          active: false,
          tool_groups: ['host_read'],
          host_tools: [],
          resident_host_tools: ['deck_context', 'legacy.host'],
          resident_builtin_tools: ['read_file'],
        },
      ],
      defaults: {
        model: 'deepseek-chat',
        base_url: 'https://api.deepseek.com/v1',
        skills_root: '',
        auto_approve: false,
        approval_timeout_secs: 300,
      },
    },
    presetToolOptions: {
      ok: true,
      host_catalog_available: true,
      host_tool_limit: 16,
      warnings: [],
      host_tools: [
        { id: 'svcd.services', label: 'svcd_services', group: 'svcd', group_label: '宿主管理', description: 'List services', read_only: true },
        { id: 'svcd.logs', label: 'svcd_logs', group: 'svcd', group_label: '宿主管理', description: 'Show logs', read_only: true },
        { id: 'deck.context', label: 'deck_context', group: 'deck', group_label: '任务面板', description: 'Confirm workspace', read_only: true },
        { id: 'deck.probe', label: 'deck_probe', group: 'deck', group_label: '任务面板', description: 'Diagnose Deck', read_only: true },
        { id: 'acme.echo', label: 'acme_echo', group: 'acme', group_label: '新插件', description: '来自未来插件的工具', read_only: true },
      ],
      tool_groups: [
        { id: 'core', label: 'core', description: '内置核心工具' },
        { id: 'web', label: 'web', description: 'Web 工具' },
        { id: 'host_read', label: 'host_read', description: '宿主只读工具' },
        { id: 'deck', label: 'deck', description: '任务面板' },
        { id: 'svcd', label: 'svcd', description: '宿主管理' },
        { id: 'acme', label: 'acme', description: '新插件' },
      ],
      builtin_tools: [
        { id: 'read_file', label: 'read_file', group: 'core', group_label: '内置核心工具' },
        { id: 'write_file', label: 'write_file', group: 'core', group_label: '内置核心工具' },
        { id: 'grep', label: 'grep', group: 'core', group_label: '内置核心工具' },
        { id: 'web_search', label: 'web_search', group: 'web', group_label: 'Web 工具' },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    nav.find((node) => node.textContent.includes('Agent 预设'))?.click();
    await new Promise((r) => setTimeout(r, 180));
    const codingCard = [...document.querySelectorAll('.agent-settings-card')].find((node) =>
      node.textContent.includes('编程模式'),
    );
    body.dataset.codingpreset = String(
      codingCard?.textContent.includes('顶层宿主工具 2 个') &&
        Boolean(codingCard.querySelector('button[title="编辑预设"]')) &&
        Boolean(codingCard.querySelector('button[title="恢复初始预设"]')),
    );
    const pause = (ms) => new Promise((r) => setTimeout(r, ms));
    const cardFor = (name) =>
      [...document.querySelectorAll('.agent-settings-card')].find((node) =>
        node.textContent.includes(name),
      );
    const fieldFor = (label) =>
      [...document.querySelectorAll('.agent-settings-field')].find(
        (node) => node.querySelector('.agent-settings-label')?.textContent === label,
      );
    const modeFor = (label) => fieldFor(label)?.querySelector('[data-preset-mode]');
    const chipsFor = (label) =>
      [...(fieldFor(label)?.querySelectorAll('.agent-preset-chip') ?? [])].map(
        (node) => node.dataset.presetChip,
      );
    const openEditor = async (name) => {
      cardFor(name)?.querySelector('button[title="编辑预设"]')?.click();
      await pause(140);
    };
    const cancelEditor = async () => {
      document.querySelector('button[title="取消编辑"]')?.click();
      await pause(140);
    };
    const setSearch = async (field, text) => {
      const input = field?.querySelector('[data-preset-search]');
      input?.focus();
      if (input) {
        input.value = text;
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }
      await pause(25);
      return input;
    };

    await openEditor('Standard');
    body.dataset.standardmodes = String(
      ['工具组', '宿主工具白名单', '顶层宿主工具', '顶层内置工具'].every(
        (label) => modeFor(label)?.value === 'inherit',
      ),
    );
    await cancelEditor();

    await openEditor('编程模式');
    body.dataset.codingmodes = String(
      modeFor('工具组')?.value === 'empty' &&
        modeFor('宿主工具白名单')?.value === 'inherit' &&
        modeFor('顶层宿主工具')?.value === 'custom' &&
        modeFor('顶层内置工具')?.value === 'custom',
    );
    await cancelEditor();

    await openEditor('自定义过滤');
    const labels = [...document.querySelectorAll('.agent-settings-field .agent-settings-label')].map(
      (node) => node.textContent,
    );
    body.dataset.presetfields = String(
      labels.includes('工具组') &&
        labels.includes('宿主工具白名单') &&
        labels.includes('顶层宿主工具') &&
        labels.includes('顶层内置工具') &&
        modeFor('工具组')?.value === 'custom' &&
        modeFor('宿主工具白名单')?.value === 'empty' &&
        modeFor('顶层宿主工具')?.value === 'custom' &&
        modeFor('顶层内置工具')?.value === 'custom' &&
        JSON.stringify(chipsFor('工具组')) === JSON.stringify(['host_read']) &&
        JSON.stringify(chipsFor('顶层宿主工具')) ===
          JSON.stringify(['deck_context', 'legacy.host']) &&
        JSON.stringify(chipsFor('顶层内置工具')) === JSON.stringify(['read_file']),
    );

    const groupsField = fieldFor('工具组');
    await setSearch(groupsField, 'svcd');
    groupsField?.querySelector('[data-preset-option="svcd"]')?.click();
    await pause(25);
    await setSearch(groupsField, 'acme');
    body.dataset.arbitraryplugin = String(
      Boolean(groupsField?.querySelector('[data-preset-option="acme"]')),
    );

    const hostField = fieldFor('宿主工具白名单');
    const hostMode = modeFor('宿主工具白名单');
    if (hostMode) {
      hostMode.value = 'custom';
      hostMode.dispatchEvent(new Event('change', { bubbles: true }));
    }
    await pause(25);
    document.querySelector('.agent-settings-primary')?.click();
    await pause(90);
    const savesAfterInvalid = (globalThis.__pluginArgs ?? []).filter(
      (call) => call.name === 'preset_save',
    ).length;
    const hostError = hostField?.querySelector('[data-preset-error]');
    body.dataset.invalidblocked = String(
      savesAfterInvalid === 0 &&
        Boolean(hostError) &&
        !hostError.hidden &&
        hostError.textContent.includes('至少选择一个'),
    );
    await setSearch(hostField, 'svcd');
    hostField?.querySelector('[data-preset-add-group="svcd"]')?.click();
    await pause(25);

    const residentHostField = fieldFor('顶层宿主工具');
    await setSearch(residentHostField, 'probe');
    residentHostField?.querySelector('[data-preset-option="deck.probe"]')?.click();
    await pause(25);
    body.dataset.unknownkept = String(
      Boolean(residentHostField?.querySelector('[data-preset-chip="legacy.host"].is-missing')),
    );

    const builtinField = fieldFor('顶层内置工具');
    await setSearch(builtinField, 'grep');
    builtinField?.querySelector('[data-preset-option="grep"]')?.click();
    await pause(25);
    builtinField
      ?.querySelector('[data-preset-chip="read_file"] [data-preset-remove]')
      ?.click();
    await pause(25);

    document.querySelector('.agent-settings-primary')?.click();
    await pause(250);
    const calls = (globalThis.__pluginArgs ?? []).filter((call) => call.name === 'preset_save');
    const args = calls[calls.length - 1]?.args ?? {};
    body.dataset.presetsave = String(
      JSON.stringify(args.tool_groups) === JSON.stringify(['host_read', 'svcd']) &&
        JSON.stringify(args.host_tools) === JSON.stringify(['svcd.services', 'svcd.logs']) &&
        JSON.stringify(args.resident_host_tools) ===
          JSON.stringify(['deck_context', 'legacy.host', 'deck.probe']) &&
        JSON.stringify(args.resident_builtin_tools) === JSON.stringify(['grep']),
    );
  }, 1200);`,
  {
    codingpreset: 'true',
    standardmodes: 'true',
    codingmodes: 'true',
    arbitraryplugin: 'true',
    presetfields: 'true',
    invalidblocked: 'true',
    unknownkept: 'true',
    presetsave: 'true',
  },
);
console.log('ui-dom preset tool filters test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    presets: {
      ok: true,
      active: 'standard',
      model: 'deepseek-flash',
      base_url: 'http://127.0.0.1:1/v1',
      model_config: { model: 'deepseek-flash', base_url: null },
      presets: [
        {
          id: 'standard',
          name: 'Standard',
          description: '沿用',
          builtin: true,
          active: true,
          tool_groups: null,
          host_tools: null,
          resident_host_tools: null,
        },
        {
          id: 'limit-check',
          name: '上限测试',
          description: '',
          builtin: false,
          active: false,
          tool_groups: null,
          host_tools: null,
          resident_host_tools: Array.from({ length: 16 }, (_, index) => `limit.tool.${index}`),
          resident_builtin_tools: [],
        },
      ],
      defaults: {
        model: 'deepseek-chat',
        base_url: 'https://api.deepseek.com/v1',
        skills_root: '',
        auto_approve: false,
        approval_timeout_secs: 300,
      },
    },
    presetToolOptions: {
      ok: true,
      host_catalog_available: true,
      host_tool_limit: 16,
      warnings: [],
      host_tools: Array.from({ length: 17 }, (_, index) => ({
        id: `limit.tool.${index}`,
        label: `limit_tool_${index}`,
        group: 'limit',
        group_label: '上限插件',
        description: '用于验证上限',
        read_only: true,
      })),
      tool_groups: [{ id: 'core', label: 'core', description: '内置核心工具' }],
      builtin_tools: [
        { id: 'read_file', label: 'read_file', group: 'core', group_label: '内置核心工具' },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const pause = (ms) => new Promise((r) => setTimeout(r, ms));
    document.querySelector('.agent-settings-entry')?.click();
    await pause(180);
    [...document.querySelectorAll('.agent-settings-nav-item')]
      .find((node) => node.textContent.includes('Agent 预设'))?.click();
    await pause(180);
    const card = [...document.querySelectorAll('.agent-settings-card')].find((node) =>
      node.textContent.includes('上限测试'),
    );
    card?.querySelector('button[title="编辑预设"]')?.click();
    await pause(140);
    const field = [...document.querySelectorAll('.agent-settings-field')].find(
      (node) => node.querySelector('.agent-settings-label')?.textContent === '顶层宿主工具',
    );
    const search = field?.querySelector('[data-preset-search]');
    search?.focus();
    if (search) {
      search.value = 'limit.tool.16';
      search.dispatchEvent(new Event('input', { bubbles: true }));
    }
    await pause(25);
    const option = field?.querySelector('[data-preset-option="limit.tool.16"]');
    body.dataset.limit16 = String(
      Boolean(option) &&
        option.disabled &&
        field?.querySelector('[data-preset-meta]')?.textContent.includes('16 / 16'),
    );
    document.querySelector('.agent-settings-primary')?.click();
    await pause(200);
    const calls = (globalThis.__pluginArgs ?? []).filter((call) => call.name === 'preset_save');
    const args = calls[calls.length - 1]?.args ?? {};
    body.dataset.limitsave = String(
      Array.isArray(args.resident_host_tools) &&
        args.resident_host_tools.length === 16 &&
        args.resident_host_tools.includes('limit.tool.15'),
    );
  }, 800);`,
  { limit16: 'true', limitsave: 'true' },
);
console.log('ui-dom preset tool limit test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    extensions: {
      ok: true,
      protocol: 1,
      revision: 3,
      types: [
        { id: 'content', label: '内容渲染', description: '', permissions: [] },
        { id: 'panel', label: '面板', description: '', permissions: ['context.read'] },
      ],
      extensions: [
        {
          id: 'agent/produced-files',
          pluginId: 'agent',
          extensionId: 'produced-files',
          title: '产出文件列表',
          description: '按本轮工具入参列出改动文件',
          type: 'content',
          typeLabel: '内容渲染',
          entry: 'extensions/produced-files/index.js',
          permissions: [],
          source: { kind: 'builtin', pluginId: 'agent' },
          enabled: true,
          status: 'active',
          reason: null,
          configurable: false,
        },
        {
          id: 'deck/board',
          pluginId: 'deck',
          extensionId: 'board',
          title: 'Deck 任务板',
          description: '本地任务板面板',
          type: 'panel',
          typeLabel: '面板',
          entry: 'index.html',
          permissions: ['context.read'],
          source: { kind: 'plugin', pluginId: 'deck', version: '0.2.0', enabled: true },
          enabled: false,
          status: 'disabled',
          reason: null,
          configurable: true,
        },
      ],
      warnings: [],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 220));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    const tab = nav.find((node) => node.textContent.trim() === '扩展');
    tab?.click();
    await new Promise((r) => setTimeout(r, 160));
    const cards = [...document.querySelectorAll('.agent-ext-card')];
    const builtinCard = cards.find((node) => node.textContent.includes('agent/produced-files'));
    const deckCard = cards.find((node) => node.textContent.includes('deck/board'));
    body.dataset.extlist = String(
      Boolean(tab) &&
        cards.length === 2 &&
        Boolean(builtinCard) &&
        builtinCard.textContent.includes('内置') &&
        builtinCard.textContent.includes('权限：无') &&
        Boolean(deckCard) &&
        deckCard.textContent.includes('插件 deck v0.2.0') &&
        deckCard.textContent.includes('权限：context.read') &&
        deckCard.querySelector('.agent-ext-status')?.textContent === '已停用' &&
        deckCard.querySelector('.agent-ext-switch')?.getAttribute('aria-checked') === 'false' &&
        !deckCard.querySelector('.agent-ext-open') &&
        !deckCard.textContent.includes('打开来源插件'),
    );
    deckCard?.querySelector('.agent-ext-switch')?.click();
    await new Promise((r) => setTimeout(r, 260));
    const updatedDeck = [...document.querySelectorAll('.agent-ext-card')].find((node) =>
      node.textContent.includes('deck/board'),
    );
    const toggleCall = (globalThis.__pluginArgs ?? []).find(
      (call) => call.name === 'extensions_set_enabled',
    );
    body.dataset.exttoggle = String(
      updatedDeck?.querySelector('.agent-ext-switch')?.getAttribute('aria-checked') === 'true' &&
        updatedDeck?.querySelector('.agent-ext-status')?.textContent === '已启用' &&
        toggleCall?.args?.id === 'deck/board' &&
        toggleCall?.args?.enabled === true,
    );
    document.querySelector('.agent-ext-refresh')?.click();
    await new Promise((r) => setTimeout(r, 260));
    body.dataset.extrefresh = String(
      (globalThis.__pluginCalls ?? []).includes('extensions_refresh'),
    );
  }, 1200);`,
  { extlist: 'true', exttoggle: 'true', extrefresh: 'true' },
);
console.log('ui-dom extension settings test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    mcpList: {
      ok: true,
      servers: [],
      core_servers: [{ name: 'local', transport: 'stdio' }],
      projects: ['proj-a'],
      host_tools: true,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    nav.find((node) => node.textContent.includes('MCP 管理'))?.click();
    await new Promise((r) => setTimeout(r, 180));
    const cardText = [...document.querySelectorAll('.agent-settings-card')]
      .map((node) => node.textContent ?? '')
      .join(' ');
    body.dataset.mcphost = String(
      cardText.includes('local') &&
        cardText.includes('stdio') &&
        !cardText.includes('宿主工具桥接') &&
        !cardText.includes('宿主桥接保留'),
    );
  }, 1200);`,
  { mcphost: 'true' },
);
console.log('ui-dom host tools settings test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    mcpList: {
      ok: true,
      servers: [
        {
          id: 'mcp-1',
          name: 'demo',
          description: '',
          projects: ['proj-a'],
          all_projects: false,
          enabled: true,
          allow_tools: [],
          deny_tools: [],
          top_level: false,
        },
      ],
      core_servers: [{ name: 'demo', transport: 'stdio' }],
      projects: ['proj-a'],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    nav.find((node) => node.textContent.includes('MCP 管理'))?.click();
    await new Promise((r) => setTimeout(r, 180));
    document.querySelector('button[title="编辑 MCP 项目分配"]')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const field = [...document.querySelectorAll('.agent-settings-field')].find(
      (node) => node.querySelector('.agent-settings-label')?.textContent === '作为顶层工具',
    );
    const topLevel = field?.querySelector('input');
    const before = topLevel?.checked;
    if (topLevel) topLevel.checked = true;
    document.querySelector('button[title="保存 MCP 项目分配"]')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const calls = (globalThis.__pluginArgs ?? []).filter((call) => call.name === 'mcp_save');
    body.dataset.mcptoplevel = String(
      Boolean(field) &&
        before === false &&
        calls[calls.length - 1]?.args?.top_level === true,
    );
  }, 1200);`,
  { mcptoplevel: 'true' },
);
console.log('ui-dom MCP top_level settings test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(async () => {
    const body = document.body;
    const sidebar = document.querySelector('[data-agent-id="sidebar"]');
    const main = document.querySelector('[data-agent-id="main"]');
    const composer = document.querySelector('[data-agent-id="composer"]');
    const toggle = document.querySelector('.agent-mobile-sidebar-toggle');
    const start = document.querySelector('.agent-mobile-composer-trigger');
    const header = document.querySelector('[data-agent-id="header"]');
    const brandRow = document.querySelector('[data-agent-id="brand_row"]');
    const style = (node) => (node ? getComputedStyle(node) : null);
    const togglePath = () => toggle?.querySelector('svg path')?.getAttribute('d') ?? '';
    const closePath = 'M6 6l12 12M18 6L6 18';
    const dshPanelPath = 'M20.25 2.25H3.75C2.92158 2.25 2.25 2.92158 2.25 3.75V20.25C2.25 21.07845 2.92158 21.75 3.75 21.75H20.25C21.07845 21.75 21.75 21.07845 21.75 20.25V3.75C21.75 2.92158 21.07845 2.25 20.25 2.25ZM8.25 2.25V21.75';
    const inside = (parent, node) => {
      const parentRect = parent?.getBoundingClientRect();
      const nodeRect = node?.getBoundingClientRect();
      return Boolean(parentRect && nodeRect) &&
        nodeRect.left >= parentRect.left - 0.5 &&
        nodeRect.right <= parentRect.right + 0.5 &&
        nodeRect.top >= parentRect.top - 0.5 &&
        nodeRect.bottom <= parentRect.bottom + 0.5;
    };
    const initialTogglePath = togglePath();
    body.dataset.mobileinit = String(
      style(sidebar)?.display === 'none' &&
        style(main)?.display !== 'none' &&
        style(composer)?.display === 'none' &&
        style(toggle)?.display !== 'none' &&
        style(toggle)?.position !== 'fixed' &&
        header?.contains(toggle) &&
        inside(header, toggle) &&
        style(header)?.flexShrink === '0' &&
        style(header)?.paddingLeft === '12px' &&
        togglePath() !== closePath &&
        togglePath() === dshPanelPath &&
        Boolean(start) &&
        style(start)?.display !== 'none' &&
        !body.classList.contains('agent-mobile-sidebar-open') &&
        !body.classList.contains('agent-mobile-composer-open'),
    );
    toggle?.click();
    await new Promise((r) => setTimeout(r, 50));
    body.dataset.mobilesidebar = String(
      body.classList.contains('agent-mobile-sidebar-open') &&
        style(sidebar)?.display === 'flex' &&
        style(main)?.display === 'none' &&
        brandRow?.contains(toggle) &&
        style(toggle)?.display !== 'none' &&
        style(toggle)?.position !== 'fixed' &&
        inside(brandRow, toggle) &&
        togglePath() === initialTogglePath &&
        togglePath() !== closePath &&
        togglePath() === dshPanelPath,
    );
    toggle?.click();
    await new Promise((r) => setTimeout(r, 50));
    body.dataset.mobileback = String(
      !body.classList.contains('agent-mobile-sidebar-open') &&
        style(sidebar)?.display === 'none' &&
        style(main)?.display !== 'none' &&
        header?.contains(toggle) &&
        inside(header, toggle) &&
        togglePath() === initialTogglePath,
    );
    start?.click();
    await new Promise((r) => setTimeout(r, 150));
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    body.dataset.mobilecomposer = String(
      body.classList.contains('agent-mobile-composer-open') &&
        style(composer)?.display === 'flex' &&
        style(document.querySelector('.agent-mobile-composer-bar'))?.display === 'none' &&
        document.activeElement === input,
    );
    const more = document.querySelector('.agent-header-more');
    const taskButton = document.querySelector('.agent-header-tasks');
    const compact = document.querySelector('[data-agent-id="compact_button"]');
    const refresh = document.querySelector('[data-agent-id="refresh_button"]');
    body.dataset.mobileheader = String(
      style(more)?.display !== 'none' &&
        style(taskButton)?.display === 'none' &&
        style(compact)?.display === 'none' &&
        style(refresh)?.display === 'none',
    );
    more?.click();
    await new Promise((r) => setTimeout(r, 60));
    const moreItems = [...document.querySelectorAll('.agent-mobile-more-item')];
    body.dataset.mobilemore = String(
      moreItems.length === 3 &&
        moreItems[0]?.textContent?.includes('后台任务') &&
        moreItems[1]?.textContent?.includes('压缩上下文') &&
        moreItems[2]?.textContent?.includes('刷新'),
    );
    more?.click();
    await new Promise((r) => setTimeout(r, 40));
    moreItems[0]?.click();
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.mobilemoretask = String(
      document.querySelector('.agent-header-popover')?.hidden === false &&
        document.querySelector('.agent-header-popover')?.textContent?.includes('后台任务'),
    );
    const subagents = document.querySelector('.agent-header-subagents');
    subagents?.click();
    await new Promise((r) => setTimeout(r, 80));
    const popover = document.querySelector('.agent-header-popover');
    const popoverRect = popover?.getBoundingClientRect();
    const mainRect = main?.getBoundingClientRect();
    body.dataset.mobilepopover = String(
      Boolean(popover) &&
        popover.hidden === false &&
        Boolean(popoverRect && mainRect) &&
        Math.abs(
          popoverRect.left + popoverRect.width / 2 - (mainRect.left + mainRect.width / 2),
        ) <= 2 &&
        popoverRect.left >= mainRect.left &&
        popoverRect.right <= mainRect.right,
    );
    subagents?.click();
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 260));
    const dialog = document.querySelector('.agent-settings-dialog');
    const dialogRect = dialog?.getBoundingClientRect();
    const settingsBody = document.querySelector('.agent-settings-body');
    const settingsNav = document.querySelector('.agent-settings-nav');
    body.dataset.mobilesettings = String(
      style(settingsBody)?.flexDirection === 'column' &&
        style(settingsNav)?.flexDirection === 'row' &&
        Boolean(dialogRect) &&
        dialogRect.width <= window.innerWidth &&
        style(toggle)?.position !== 'fixed',
    );
    document.querySelector('.agent-settings-close')?.click();
  }, 1200);`,
  {
    mobileinit: 'true',
    mobilesidebar: 'true',
    mobileback: 'true',
    mobilecomposer: 'true',
    mobileheader: 'true',
    mobilemore: 'true',
    mobilemoretask: 'true',
    mobilepopover: 'true',
    mobilesettings: 'true',
  },
  4500,
  '390,844',
);
console.log('ui-dom mobile layout test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(() => {
    const body = document.body;
    const toggle = document.querySelector('.agent-mobile-sidebar-toggle');
    const sidebar = document.querySelector('[data-agent-id="sidebar"]');
    const main = document.querySelector('[data-agent-id="main"]');
    const style = (node) => (node ? getComputedStyle(node) : null);
    body.dataset.desktopmobiletoggle = String(
      style(toggle)?.display === 'none' &&
        style(sidebar)?.display !== 'none' &&
        style(main)?.display !== 'none',
    );
  }, 1000);`,
  { desktopmobiletoggle: 'true' },
  3000,
  '1280,800',
);
console.log('ui-dom desktop hides mobile sidebar toggle test passed');

await runCheck(
  browser,
  makeStub({ state: stateTall }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const findButton = () => document.querySelector('.agent-scroll-bottom');
    if (scroller) {
      scroller.scrollTop = 0;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 160));
    const button = findButton();
    const rect = button?.getBoundingClientRect();
    const scrollerRect = scroller?.getBoundingClientRect();
    const label = button?.querySelector('.agent-scroll-bottom-label');
    body.dataset.mobilescroll = String(
      Boolean(button) &&
        button.hidden === false &&
        Boolean(button.querySelector('svg')) &&
        !label &&
        Boolean(rect && scrollerRect) &&
        Math.round(rect.width) === 32 &&
        Math.round(rect.height) === 32 &&
        Math.abs(scrollerRect.right - rect.right - 12) <= 2 &&
        rect.left > scrollerRect.left + scrollerRect.width / 2,
    );
    button?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.mobilescrollback = String(
      Boolean(scroller) &&
        findButton()?.hidden === true &&
        scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 4,
    );
    document.querySelector('.agent-mobile-composer-trigger')?.click();
    await new Promise((r) => setTimeout(r, 100));
    const composer = document.querySelector('[data-agent-id="composer"]');
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    if (input) {
      input.value = 'draft 草稿';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }
    if (scroller) {
      scroller.scrollTop = 0;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.mobilecomposeropen = String(
      body.classList.contains('agent-mobile-composer-open') &&
        getComputedStyle(composer)?.display === 'flex',
    );
    if (scroller) {
      scroller.dispatchEvent(new Event('touchmove', { bubbles: true }));
      scroller.scrollTop = 20;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 80));
    const trigger = document.querySelector('.agent-mobile-composer-trigger');
    body.dataset.mobilecomposerscroll = String(
      !body.classList.contains('agent-mobile-composer-open') &&
        getComputedStyle(composer)?.display === 'none' &&
        getComputedStyle(trigger)?.display !== 'none' &&
        input?.value === 'draft 草稿',
    );
    trigger?.click();
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.mobilecomposerdraft = String(
      body.classList.contains('agent-mobile-composer-open') &&
        input?.value === 'draft 草稿',
    );
  }, 1200);`,
  {
    mobilescroll: 'true',
    mobilescrollback: 'true',
    mobilecomposeropen: 'true',
    mobilecomposerscroll: 'true',
    mobilecomposerdraft: 'true',
  },
  5500,
  '390,844',
);
console.log('ui-dom mobile scroll bottom test passed');

const suggestionTurnMessages = stateSuggestions.messages.map((message) => ({
  ...message,
  tool_calls: (message.tool_calls ?? []).map((call) =>
    call.name === 'suggest_next_steps' ? { ...call, id: 's2' } : call,
  ),
  tool_call_id: message.tool_call_id === 's1' ? 's2' : message.tool_call_id,
}));

await runCheck(
  browser,
  makeStub({ state: stateSuggestions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const host = document.querySelector('.agent-suggestions');
    const pills = [...document.querySelectorAll('.agent-suggestion-pill')];
    const pop = document.querySelector('.agent-suggestion-pop');
    const rows = [...(pop?.querySelectorAll('.agent-suggestion-pop-row') ?? [])].map(
      (row) => row.textContent,
    );
    body.dataset.suggestrender = String(
      pills.length === 2 &&
        pills[0].textContent === '先看结论' &&
        pills[1].textContent === '补一条测试',
    );
    body.dataset.suggestnoprocess = String(!document.querySelector('.agent-process'));
    body.dataset.suggestpop = String(
      rows.length === 4 &&
        rows[0].includes('推荐分') &&
        rows[0].includes('9') &&
        rows[1].includes('理由') &&
        rows[1].includes('刚完成调研') &&
        rows[2].includes('优点') &&
        rows[2].includes('拿到复核意见') &&
        rows[3].includes('缺点') &&
        rows[3].includes('需要几分钟'),
    );
    document.querySelector('.agent-suggestion-close')?.click();
    await new Promise((r) => setTimeout(r, 60));
    body.dataset.suggestclose = String(Boolean(host) && host.hidden === true);
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'turn_done',
      session_id: 'session-1',
      messages: ${JSON.stringify(suggestionTurnMessages)},
    });
    await new Promise((r) => setTimeout(r, 180));
    const reopened = [...document.querySelectorAll('.agent-suggestion-pill')];
    body.dataset.suggestreopen = String(
      reopened.length === 2 && Boolean(host) && host.hidden === false,
    );
    reopened[0]?.click();
    await new Promise((r) => setTimeout(r, 80));
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    body.dataset.suggestfill = String(
      input?.value === '/review 先看结论' && Boolean(host) && host.hidden === true,
    );
    const nextMessages = JSON.parse(JSON.stringify(${JSON.stringify(suggestionTurnMessages)}));
    nextMessages.push({
      role: 'user',
      content: '继续做别的',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    });
    nextMessages.push({
      role: 'assistant',
      content: '这一轮没有调用 suggest_next_steps。',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    });
    handler?.onMessage?.('notifications/message', {
      type: 'turn_done',
      session_id: 'session-1',
      messages: nextMessages,
    });
    await new Promise((r) => setTimeout(r, 200));
    body.dataset.suggeststale = String(
      !document.querySelector('.agent-suggestion-pill') &&
        (!host || host.hidden === true),
    );
  }, 1100);`,
  {
    suggestrender: 'true',
    suggestnoprocess: 'true',
    suggestpop: 'true',
    suggestclose: 'true',
    suggestreopen: 'true',
    suggestfill: 'true',
    suggeststale: 'true',
  },
  5000,
);
console.log('ui-dom next-step suggestions test passed');

await runCheck(
  browser,
  makeStub({ state: stateSuggestions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 220));
    const nav = [...document.querySelectorAll('.agent-settings-nav-item')];
    nav.find((node) => node.textContent.includes('通用'))?.click();
    await new Promise((r) => setTimeout(r, 120));
    const desc = document.querySelector('.agent-settings-general-card .agent-settings-card-desc')?.textContent ?? '';
    const switchButton = document.querySelector('.agent-settings-switch');
    body.dataset.generaldesc = String(
      desc.includes('工具仍正常注册') && switchButton?.getAttribute('aria-checked') === 'true',
    );
    switchButton?.click();
    await new Promise((r) => setTimeout(r, 180));
    const toggleCalls = (globalThis.__pluginArgs ?? []).filter(
      (call) => call.name === 'preferences_set',
    );
    body.dataset.generaltoggle = String(
      toggleCalls.length === 1 &&
        toggleCalls[0].args.suggestionsEnabled === false &&
        document.querySelector('.agent-settings-switch')?.getAttribute('aria-checked') === 'false',
    );
    document.querySelector('.agent-settings-close')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const host = document.querySelector('.agent-suggestions');
    body.dataset.generalhidden = String(Boolean(host) && host.hidden === true);
    document.querySelector('.agent-settings-entry')?.click();
    await new Promise((r) => setTimeout(r, 220));
    nav.find((node) => node.textContent.includes('通用'))?.click();
    await new Promise((r) => setTimeout(r, 100));
    document.querySelector('.agent-settings-switch')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const allToggleCalls = (globalThis.__pluginArgs ?? []).filter(
      (call) => call.name === 'preferences_set',
    );
    document.querySelector('.agent-settings-close')?.click();
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.generalshown = String(
      allToggleCalls.length === 2 &&
        allToggleCalls[1].args.suggestionsEnabled === true &&
        Boolean(host) &&
        host.hidden === false &&
        document.querySelectorAll('.agent-suggestion-pill').length === 2,
    );
  }, 1200);`,
  {
    generaldesc: 'true',
    generaltoggle: 'true',
    generalhidden: 'true',
    generalshown: 'true',
  },
  6000,
);
console.log('ui-dom general suggestion setting test passed');

await runCheck(
  browser,
  makeStub({ state: stateSuggestions, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector('[data-panel-extension="deck/board"]')?.click();
    await new Promise((r) => setTimeout(r, 700));
    const overlay = document.querySelector('.agent-panel-overlay');
    const panelCard = document.querySelector('.agent-panel-card');
    const suggestions = document.querySelector('.agent-suggestions');
    const capsule = document.querySelector('.agent-panel-entries-composer');
    const suggestionsRect = suggestions?.getBoundingClientRect();
    const capsuleRect = capsule?.getBoundingClientRect();
    const panelRect = panelCard?.getBoundingClientRect();
    const x = suggestionsRect && panelRect
      ? Math.max(panelRect.left, suggestionsRect.left) + 8
      : 0;
    const y = suggestionsRect ? suggestionsRect.top + 8 : 0;
    const hit = document.elementFromPoint(x, y);
    body.dataset.suggestabovecapsule = String(
      Boolean(suggestions) &&
        Boolean(capsule) &&
        (suggestions.compareDocumentPosition(capsule) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0 &&
        Boolean(suggestionsRect && capsuleRect) &&
        suggestionsRect.bottom <= capsuleRect.top + 1,
    );
    body.dataset.drawertop = String(
      Boolean(overlay) &&
        Boolean(panelCard) &&
        getComputedStyle(overlay).zIndex === '230' &&
        getComputedStyle(suggestions).zIndex !== '240' &&
        Boolean(suggestions) &&
        Boolean(capsule) &&
        Boolean(hit?.closest('.agent-panel-card')),
    );
    const capsuleParent = capsule?.parentElement;
    const capsuleParentRect = capsuleParent?.getBoundingClientRect();
    body.dataset.capsulecenter = String(
      Boolean(capsuleRect && capsuleParentRect) &&
        getComputedStyle(capsule).width !== '100%' &&
        capsuleRect.width < capsuleParentRect.width - 40 &&
        Math.abs(
          (capsuleRect.left + capsuleRect.right) / 2 -
            (capsuleParentRect.left + capsuleParentRect.right) / 2,
        ) <= 2 &&
        parseFloat(getComputedStyle(capsule).borderTopLeftRadius) <= 10,
    );
  }, 1300);`,
  { suggestabovecapsule: 'true', drawertop: 'true', capsulecenter: 'true' },
  4000,
  '1200,800',
);
console.log('ui-dom suggestions above deck capsule and drawer top test passed');

await runCheck(
  browser,
  makeStub({ state: stateTall, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    await new Promise((r) => setTimeout(r, 450));
    if (scroller) {
      scroller.scrollTop = 0;
      scroller.dispatchEvent(new Event('scroll'));
    }
    await new Promise((r) => setTimeout(r, 180));
    const button = document.querySelector('.agent-scroll-bottom');
    const capsule = document.querySelector('.agent-panel-entries-composer');
    const capsuleParent = capsule?.parentElement;
    const buttonRect = button?.getBoundingClientRect();
    const capsuleRect = capsule?.getBoundingClientRect();
    const parentRect = capsuleParent?.getBoundingClientRect();
    body.dataset.scrollaligned = String(
      Boolean(button && capsule && buttonRect && capsuleRect && parentRect) &&
        button.hidden === false &&
        button.title.includes('回到底部') &&
        button.textContent.trim() === '' &&
        Boolean(button.querySelector('svg')) &&
        Math.abs(
          (capsuleRect.left + capsuleRect.right) / 2 -
            (parentRect.left + parentRect.right) / 2,
        ) <= 2 &&
        Math.abs(
          buttonRect.top + buttonRect.height / 2 -
            (capsuleRect.top + capsuleRect.height / 2),
        ) <= 2 &&
        Math.abs(parentRect.right - buttonRect.right - 8) <= 3,
    );
  }, 900);`,
  { scrollaligned: 'true' },
  4000,
  '1200,800',
);
console.log('ui-dom scroll bottom icon aligned with deck bar test passed');

await runCheck(
  browser,
  makeStub({ state: stateProcess }),
  `setTimeout(async () => {
    const body = document.body;
    const group = () => document.querySelector('.agent-process');
    const beforeContent = [...document.querySelectorAll('.agent-assistant .agent-content')]
      .map((node) => node.textContent.trim());
    const summary = group()?.querySelector('.agent-process-summary');
    summary?.click();
    await new Promise((r) => setTimeout(r, 450));
    const opened = Boolean(group()?.open);
    const bodyVisible = Boolean(
      group()?.querySelector('.agent-process-body') &&
        group().querySelector('.agent-process-body').getBoundingClientRect().height > 0,
    );
    const afterContent = [...document.querySelectorAll('.agent-assistant .agent-content')]
      .map((node) => node.textContent.trim());
    const block = document.querySelector('.agent-virtual-block');
    const children = [...(block?.children ?? [])];
    const firstAssistant = children.findIndex((node) => node.querySelector('.agent-assistant'));
    const lastAssistant = children.reduce(
      (last, node, index) => (node.querySelector('.agent-assistant') ? index : last),
      -1,
    );
    const processIndexes = children
      .map((node, index) => (node.classList.contains('agent-process') ? index : -1))
      .filter((index) => index >= 0);
    const processOrder =
      firstAssistant >= 0 &&
      lastAssistant > firstAssistant &&
      processIndexes.length === 1 &&
      processIndexes[0] > firstAssistant &&
      processIndexes[0] < lastAssistant;
    group()?.querySelector('.agent-process-summary')?.click();
    await new Promise((r) => setTimeout(r, 300));
    body.dataset.processtoggle = String(
      Boolean(summary) &&
        opened &&
        bodyVisible &&
        !group()?.open &&
        JSON.stringify(beforeContent) === JSON.stringify(afterContent) &&
        beforeContent.length === 2 &&
        processOrder &&
        !group()?.querySelector('.agent-process-body .agent-content'),
    );
  }, 1200);`,
  { processtoggle: 'true' },
  3500,
);
console.log('ui-dom process toggle test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateProcess,
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
        {
          role: 'assistant',
          content: '先检查仓库状态。',
          tool_calls: [{ id: 'm1', name: 'exec', arguments: '{"argv":["git","status"]}' }],
          tool_call_id: null,
          image_count: 0,
        },
        { role: 'tool', content: 'clean', tool_calls: [], tool_call_id: 'm1', image_count: 0 },
        {
          role: 'assistant',
          content: '再读取文件。',
          tool_calls: [{ id: 'm2', name: 'read_file', arguments: '{"path":"notes.txt"}' }],
          tool_call_id: null,
          image_count: 0,
        },
        { role: 'tool', content: 'hello', tool_calls: [], tool_call_id: 'm2', image_count: 0 },
        { role: 'assistant', content: '完成。', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const groups = [...document.querySelectorAll('.agent-process')];
    const contents = [...document.querySelectorAll('.agent-assistant .agent-content')]
      .map((node) => node.textContent.trim());
    const block = document.querySelector('.agent-virtual-block');
    const children = [...(block?.children ?? [])];
    const firstAssistant = children.findIndex((node) => node.querySelector('.agent-assistant'));
    const lastAssistant = children.reduce(
      (last, node, index) => (node.querySelector('.agent-assistant') ? index : last),
      -1,
    );
    const processIndexes = children
      .map((node, index) => (node.classList.contains('agent-process') ? index : -1))
      .filter((index) => index >= 0);
    const sequence = children
      .map((node) => {
        if (node.classList.contains('agent-process')) return 'process';
        if (node.matches?.('.agent-assistant') || node.querySelector('.agent-assistant')) {
          return 'assistant';
        }
        if (node.matches?.('.agent-user-wrap') || node.querySelector('.agent-user-wrap')) {
          return 'user';
        }
        return 'other';
      })
      .filter((item) => item !== 'other');
    body.dataset.processmulti = String(
      groups.length === 2 &&
        contents.join(',') === '先检查仓库状态。,再读取文件。,完成。' &&
        processIndexes.length === 2 &&
        firstAssistant >= 0 &&
        lastAssistant > firstAssistant &&
        processIndexes.every((index) => index > firstAssistant && index < lastAssistant) &&
        groups.every((group) => group.querySelectorAll('.agent-process-item').length === 1) &&
        sequence.join(',') === 'user,assistant,process,assistant,process,assistant',
    );
  }, 1200);`,
  { processmulti: 'true' },
  3500,
);
console.log('ui-dom process group DSH split test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateProcess,
      running: true,
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '先检查仓库状态。' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'tool_call_finished',
        name: 'exec',
        arguments: JSON.stringify({ argv: ['git', 'status'] }),
      },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '完成。' },
    });
    await new Promise((r) => setTimeout(r, 350));
    const block = document.querySelector('.agent-virtual-block');
    const children = [...(block?.children ?? [])];
    const assistantIndexes = children
      .map((node, index) =>
        node.matches?.('.agent-assistant') || node.querySelector('.agent-assistant') ? index : -1,
      )
      .filter((index) => index >= 0);
    const processIndexes = children
      .map((node, index) => (node.classList.contains('agent-process') ? index : -1))
      .filter((index) => index >= 0);
    const contents = [...document.querySelectorAll('.agent-assistant .agent-content')]
      .map((node) => node.textContent.trim());
    body.dataset.processlive = String(
      assistantIndexes.length === 2 &&
        processIndexes.length === 1 &&
        assistantIndexes[0] < processIndexes[0] &&
        processIndexes[0] < assistantIndexes[1] &&
        contents.join(',') === '先检查仓库状态。,完成。',
    );
  }, 900);`,
  { processlive: 'true' },
  3500,
);
console.log('ui-dom live process order test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateProcess,
      running: true,
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    const argumentsText = JSON.stringify({ argv: ['echo', 'hi'], description: '列出文件' });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'tool_call_finished', id: 'live-tool-1', name: 'exec', arguments: argumentsText },
    });
    await new Promise((r) => setTimeout(r, 50));
    globalThis.__stateOverride = {
      ...(globalThis.__stateOverride ?? {}),
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
        {
          role: 'assistant',
          content: '',
          tool_calls: [{ id: 'live-tool-1', name: 'exec', arguments: argumentsText }],
          tool_call_id: null,
          image_count: 0,
        },
        {
          role: 'tool',
          content: 'live-output-line',
          tool_calls: [],
          tool_call_id: 'live-tool-1',
          image_count: 0,
        },
      ],
    };
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'tool_call_completed',
        tool_call_id: 'live-tool-1',
        tool_name: 'exec',
        success: true,
        kind: 'ok',
        duration_ms: 1,
      },
    });
    await new Promise((r) => setTimeout(r, 250));
    const card = [...document.querySelectorAll('.agent-tool-card')].at(-1);
    if (card) card.open = true;
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.livetooloutput = String(
      Boolean(card?.querySelector('.agent-tool-content')?.textContent.includes('live-output-line')),
    );
  }, 650);`,
  { livetooloutput: 'true' },
  3500,
);
console.log('ui-dom live tool output test passed');


await runCheck(
  browser,
  makeStub({
    state: {
      ...stateProcess,
      running: true,
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'reasoning_delta', delta: '先思考。' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '阶段回复。' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'tool_call_finished',
        name: 'exec',
        arguments: JSON.stringify({ argv: ['git', 'status'] }),
      },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '最终回答。' },
    });
    await new Promise((r) => setTimeout(r, 350));
    const block = document.querySelector('.agent-virtual-block');
    const children = [...(block?.children ?? [])];
    const sequence = children
      .map((node) => {
        if (node.classList.contains('agent-process')) return 'process';
        if (node.matches?.('.agent-assistant')) return 'assistant';
        return null;
      })
      .filter(Boolean);
    const groups = [...document.querySelectorAll('.agent-process')];
    const contents = [...document.querySelectorAll('.agent-assistant .agent-content')]
      .map((node) => node.textContent.trim());
    body.dataset.processdshlive = String(
      sequence.join(',') === 'process,assistant,process,assistant' &&
        groups.length === 2 &&
        contents.join(',') === '阶段回复。,最终回答。',
    );
  }, 900);`,
  { processdshlive: 'true' },
  3500,
);
console.log('ui-dom live DSH process split test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateProcess,
      running: true,
      messages: [
        { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
        {
          role: 'assistant',
          content: '阶段回复。',
          reasoning_content: '想1。',
          tool_calls: [
            { id: 'p1', name: 'exec', arguments: '{"argv":["git","status"]}' },
          ],
          tool_call_id: null,
          image_count: 0,
        },
        { role: 'tool', content: 'ok', tool_calls: [], tool_call_id: 'p1', image_count: 0 },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const handler = globalThis.__agentHandlers?.[0];
    document.querySelector('[data-agent-id="refresh_button"]')?.click();
    await new Promise((r) => setTimeout(r, 450));
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'reasoning_delta', delta: '想2。' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '最终。' },
    });
    await new Promise((r) => setTimeout(r, 350));
    const groups = [...document.querySelectorAll('.agent-process')];
    const contents = [...document.querySelectorAll('.agent-assistant .agent-content')].map(
      (node) => node.textContent.trim(),
    );
    body.dataset.processresume = String(
      groups.length === 3 &&
        groups[0].textContent.includes('想1。') &&
        groups[1].textContent.includes('执行命令') &&
        groups[2].textContent.includes('想2。') &&
        groups[2].querySelectorAll('.agent-reasoning').length === 1 &&
        contents.join(',') === '阶段回复。,最终。',
    );
  }, 1000);`,
  { processresume: 'true' },
  5000,
);
console.log('ui-dom process group refresh continuation test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 1000));
    const scroll = document.querySelector('[data-agent-id="messages_scroll"]');
    const messages = document.querySelector('[data-agent-id="messages"]');
    const composer = document.querySelector('[data-agent-id="composer"]');
    const main = document.querySelector('[data-agent-id="main"]');
    const style = getComputedStyle(scroll);
    const mainRect = main?.getBoundingClientRect();
    const compRect = composer?.getBoundingClientRect();
    const msgRect = messages?.getBoundingClientRect();
    body.dataset.chatspacing = String(
      Boolean(scroll && composer && mainRect && compRect && msgRect) &&
        parseFloat(style.paddingLeft) >= 36 &&
        parseFloat(style.paddingRight) >= 36 &&
        compRect.left - mainRect.left >= 36 &&
        mainRect.right - compRect.right >= 36 &&
        Math.abs(msgRect.left - compRect.left) <= 2 &&
        Math.abs(msgRect.right - compRect.right) <= 2,
    );
  }, 900);`,
  { chatspacing: 'true' },
  3500,
  '1200,800',
);
console.log('ui-dom chat spacing test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    const composer = document.querySelector('.agent-panel-entries-composer');
    const icon = () =>
      document.querySelector(
        '.agent-panel-entries-topbar [data-panel-extension="deck/composer"]',
      );
    await new Promise((r) => setTimeout(r, 500));
    const closeButton = composer?.querySelector('.agent-panel-composer-close');
    document.querySelector('.agent-panel-entry-composer[data-panel-extension="deck/composer"]')?.click();
    await new Promise((r) => setTimeout(r, 650));
    const opened = Boolean(document.querySelector('.agent-panel-overlay'));
    closeButton?.click();
    await new Promise((r) => setTimeout(r, 250));
    const topIcon = icon();
    const iconVisible = Boolean(
      topIcon &&
        topIcon.closest('[data-agent-id="header_actions"]') &&
        topIcon.dataset.composerCollapsed === 'true' &&
        getComputedStyle(topIcon).display !== 'none' &&
        topIcon.getBoundingClientRect().width > 0 &&
        topIcon.querySelector('svg path')?.getAttribute('d') ===
          'M3 6l2 2 3-4M11 6h9M3 12l2 2 3-4M11 12h9M3 18l2 2 3-4M11 18h7' &&
        getComputedStyle(topIcon.querySelector('span')).display === 'none',
    );
    body.dataset.composerclose = String(
      opened &&
        !document.querySelector('.agent-panel-overlay') &&
        !composer?.querySelector('.agent-panel-entry') &&
        iconVisible,
    );
    topIcon?.click();
    await new Promise((r) => setTimeout(r, 650));
    const iframe = document.querySelector('.agent-panel-frame');
    const reopened = Boolean(document.querySelector('.agent-panel-overlay'));
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 220));
    body.dataset.composertop = String(
      reopened &&
        !document.querySelector('.agent-panel-overlay') &&
        !composer?.querySelector('.agent-panel-entry') &&
        Boolean(icon()) &&
        getComputedStyle(icon()).display !== 'none',
    );
  }, 900);`,
  { composerclose: 'true', composertop: 'true' },
  5000,
  '1200,800',
);
console.log('ui-dom composer close and top icon test passed');

await runCheck(
  browser,
  makeStub({
    state: statePanel,
    extensions: panelExtensions,
    filePreview: {
      ok: true,
      kind: 'text',
      path: 'docs/map.md',
      name: 'map.md',
      text: '# map',
      reveal_supported: false,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const topEntry = () =>
      document.querySelector(
        '.agent-panel-entries-topbar [data-panel-extension="deck/composer"]',
      );
    const composerEntry = () =>
      document.querySelector(
        '.agent-panel-entry-composer[data-panel-extension="deck/composer"]',
      );
    const initPinned = () => {
      try {
        const received = JSON.parse(
          document.querySelector('.agent-panel-frame')?.contentDocument?.body?.dataset
            .received ?? '[]',
        );
        return received.filter((item) => item.type === 'init').at(-1)?.pinned;
      } catch {
        return null;
      }
    };
    await new Promise((r) => setTimeout(r, 500));
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const iframe = document.querySelector('.agent-panel-frame');
    const opened = Boolean(document.querySelector('.agent-panel-overlay')) && Boolean(iframe);
    const pinBefore = initPinned();
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'openFile',
      path: 'docs/map.md',
    });
    await new Promise((r) => setTimeout(r, 300));
    const drawerClosed = Boolean(
      !document.querySelector('.agent-panel-overlay') &&
        !document.querySelector('.agent-panel-frame') &&
        composerEntry() &&
        !topEntry(),
    );
    const fileOpened = (globalThis.__pluginArgs ?? []).some(
      (call) => call.name === 'file_preview' && call.args.path === 'docs/map.md',
    );
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const pinAfter = initPinned();
    body.dataset.fileopen = String(
      opened &&
        pinBefore === true &&
        drawerClosed &&
        fileOpened &&
        Boolean(document.querySelector('.agent-panel-overlay')) &&
        pinAfter === true,
    );
  }, 900);`,
  { fileopen: 'true' },
  6000,
  '1200,800',
);
console.log('ui-dom panel file open only closes drawer test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector('.agent-panel-composer-close')?.click();
    await new Promise((r) => setTimeout(r, 220));
    const icon = document.querySelector(
      '.agent-panel-entries-topbar [data-panel-extension="deck/composer"]',
    );
    const rect = icon?.getBoundingClientRect();
    body.dataset.mobilecomposericon = String(
      Boolean(icon && rect) &&
        getComputedStyle(icon).display !== 'none' &&
        rect.width > 0 &&
        rect.height > 0 &&
        rect.left >= 0 &&
        rect.right <= window.innerWidth &&
        !document.querySelector('.agent-panel-entries-composer .agent-panel-entry'),
    );
  }, 900);`,
  { mobilecomposericon: 'true' },
  4500,
  '390,844',
);
console.log('ui-dom mobile composer close top icon test passed');
const longMarkdown = Array.from(
  { length: 160 },
  (_, index) => `## 小节 ${index}\n\n这是第 ${index} 行的正文内容，用来产生足够的滚动高度。`,
).join('\n\n');

await runCheck(
  browser,
  makeStub({
    state: stateMarkdown,
    filePreview: {
      ok: true,
      kind: 'text',
      path: 'test.md',
      name: 'test.md',
      size: longMarkdown.length,
      mime: 'text/markdown',
      text: longMarkdown,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = () => document.querySelector('[data-agent-id="messages_scroll"]');
    document.querySelector('.agent-turn-file-open')?.click();
    await new Promise((r) => setTimeout(r, 700));
    const first = scroller();
    const maxScroll = first ? first.scrollHeight - first.clientHeight : 0;
    const initialTop = first?.scrollTop ?? -1;
    first.scrollTop = Math.min(620, Math.max(0, maxScroll - 20));
    first.dispatchEvent(new Event('scroll'));
    await new Promise((r) => setTimeout(r, 100));
    const savedTop = first.scrollTop;
    document.querySelector('.agent-chat-tabs .agent-chat-tab')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const fileTab = [...document.querySelectorAll('.agent-chat-tabs .agent-chat-tab')][1];
    fileTab?.click();
    await new Promise((r) => setTimeout(r, 220));
    const afterSwitch = scroller()?.scrollTop ?? -1;
    document
      .querySelector('.agent-chat-tabs .agent-chat-tab-holder:last-child .agent-chat-tab-close')
      ?.click();
    await new Promise((r) => setTimeout(r, 220));
    document.querySelector('.agent-turn-file-open')?.click();
    await new Promise((r) => setTimeout(r, 700));
    const afterReopen = scroller()?.scrollTop ?? -1;
    body.dataset.filescroll = String(
      maxScroll > 300 &&
        Math.abs(initialTop) <= 1 &&
        savedTop > 100 &&
        Math.abs(afterSwitch - savedTop) <= 2 &&
        Math.abs(afterReopen - savedTop) <= 2,
    );
  }, 1200);`,
  { filescroll: 'true' },
  6000,
  '1024,800',
);
console.log('ui-dom file tab scroll memory test passed');

const deepMessages = Array.from({ length: 24 }, (_, turn) => [
  {
    role: 'user',
    content: `第 ${turn + 1} 轮`,
    tool_calls: [],
    tool_call_id: null,
    image_count: 0,
  },
  {
    role: 'assistant',
    content: Array.from(
      { length: 4 },
      (_, paragraph) =>
        `第 ${turn + 1} 轮第 ${paragraph + 1} 段。`.repeat(12),
    ).join('\n\n'),
    tool_calls: [
      {
        id: `deep-write-${turn}`,
        name: 'write_file',
        arguments: JSON.stringify({ path: `deep/file-${turn + 1}.md`, content: 'x' }),
      },
    ],
    tool_call_id: null,
    image_count: 0,
  },
  {
    role: 'tool',
    content: 'done',
    tool_calls: [],
    tool_call_id: `deep-write-${turn}`,
    image_count: 0,
  },
  {
    role: 'assistant',
    content: `完成第 ${turn + 1} 轮。`,
    tool_calls: [],
    tool_call_id: null,
    image_count: 0,
  },
]).flat();
const stateDeepScroll = {
  ...stateMarkdown,
  user_prompts: Array.from({ length: 24 }, (_, turn) => `第 ${turn + 1} 轮`),
  user_attachments: Array.from({ length: 24 }, () => []),
  messages: deepMessages,
  messages_offset: 0,
  messages_total: deepMessages.length,
  user_turns_before: 0,
};

await runCheck(
  browser,
  makeStub({
    state: stateDeepScroll,
    filePreview: {
      ok: true,
      kind: 'text',
      path: 'deep/preview.md',
      name: 'preview.md',
      size: 1,
      mime: 'text/markdown',
      text: 'hello',
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    const scroller = () => document.querySelector('[data-agent-id="messages_scroll"]');
    await new Promise((r) => setTimeout(r, 800));
    let first = scroller();
    const maxScroll = first ? first.scrollHeight - first.clientHeight : 0;
    first.scrollTop = Math.min(1800, Math.max(0, maxScroll - 120));
    first.dispatchEvent(new Event('scroll'));
    await new Promise((r) => setTimeout(r, 250));
    first = scroller();
    const before = first?.scrollTop ?? -1;
    document.querySelector('.agent-turn-file-open')?.click();
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector('.agent-chat-tab-close')?.click();
    await new Promise((r) => setTimeout(r, 600));
    const after = scroller()?.scrollTop ?? -1;
    body.dataset.deepscroll = String(
      maxScroll > 700 && before > 500 && Math.abs(after - before) <= 1,
    );
  }, 1800);`,
  { deepscroll: 'true' },
  5000,
);
console.log('ui-dom deep file tab scroll exact restore test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    document
      .querySelector('.agent-panel-entry-composer[data-panel-extension="deck/composer"]')
      ?.click();
    await new Promise((r) => setTimeout(r, 650));
    const iframe = document.querySelector('.agent-panel-frame');
    const opened = Boolean(document.querySelector('.agent-panel-overlay'));
    iframe?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 220));
    const capsule = document.querySelector('.agent-panel-entries-composer');
    body.dataset.drawerclosekeep = String(
      opened &&
        !document.querySelector('.agent-panel-overlay') &&
        Boolean(
          capsule?.querySelector(
            '.agent-panel-entry-composer[data-panel-extension="deck/composer"]',
          ),
        ) &&
        Boolean(capsule?.querySelector('.agent-panel-composer-close')) &&
        !document.querySelector(
          '.agent-panel-entries-topbar [data-panel-extension="deck/composer"][data-composer-collapsed="true"]',
        ),
    );
  }, 900);`,
  { drawerclosekeep: 'true' },
  4500,
  '1200,800',
);
console.log('ui-dom drawer close keeps capsule test passed');

const stateExecPurpose = {
  ...stateMarkdown,
  user_prompts: ['检查'],
  messages: [
    { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        {
          id: 'x1',
          name: 'exec',
          arguments: JSON.stringify({
            argv: [
              'powershell.exe',
              '-NoProfile',
              '-Command',
              "$p='D:\\work\\proj\\.scratch\\pdf-edit\\issues\\03-text-content.md'; $t=[System.IO.File]::ReadAllText($p); $t=$t.Replace('**Status:** ready-for-agent','**Status:** done'); [System.IO.File]::WriteAllText($p,$t)",
            ],
          }),
        },
        {
          id: 'x2',
          name: 'exec',
          arguments: JSON.stringify({
            argv: [
              'powershell.exe',
              '-NoProfile',
              '-Command',
              "Get-Content 'D:\\work\\proj\\notes.md' -Raw",
            ],
          }),
        },
        {
          id: 'x3',
          name: 'exec',
          arguments: JSON.stringify({
            argv: [
              'powershell.exe',
              '-NoProfile',
              '-Command',
              "Remove-Item '.\\c1.txt','.\\c2.txt' -Force -ErrorAction SilentlyContinue",
            ],
          }),
        },
        {
          id: 'x4',
          name: 'exec',
          arguments: JSON.stringify({
            argv: [
              'powershell.exe',
              '-NoProfile',
              '-Command',
              "cd 'D:\\work\\proj'; & 'D:\\soft\\Git\\cmd\\git.exe' status --short",
            ],
          }),
        },
      ],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateExecPurpose }),
  `setTimeout(async () => {
    const body = document.body;
    const labels = [...document.querySelectorAll('.agent-tool-label')].map((node) =>
      node.textContent.trim(),
    );
    const latest = document.querySelector('.agent-process-latest')?.textContent ?? '';
    const rawShown = labels.some(
      (text) => text.includes('$p=') || text.includes('Get-Content') || text.includes('Remove-Item'),
    );
    body.dataset.execpurpose = String(
      labels.some((text) => text === '修改文件 · 03-text-content.md') &&
        labels.some((text) => text === '读取文件 · notes.md') &&
        labels.some((text) => text.startsWith('清理临时文件') && text.includes('c1.txt')) &&
        labels.some((text) => text === '查看 git 状态') &&
        !rawShown &&
        latest.includes('修改文件') &&
        latest.includes('读取文件'),
    );
  }, 1200);`,
  { execpurpose: 'true' },
  3500,
);
console.log('ui-dom exec purpose label test passed');

const childToolMessages = [
  { role: 'user', content: '子代理任务', tool_calls: [], tool_call_id: null, image_count: 0 },
  {
    role: 'assistant',
    content: '',
    tool_calls: [
      {
        id: 'ct1',
        name: 'exec',
        arguments: JSON.stringify({ argv: ['echo', 'hi'], description: '子代理执行命令' }),
      },
    ],
    tool_call_id: null,
    image_count: 0,
  },
  { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'ct1', image_count: 0 },
  {
    role: 'assistant',
    content: Array.from({ length: 80 }, (_, index) => `子代理输出行 ${index}`).join('\n'),
    tool_calls: [],
    tool_call_id: null,
    image_count: 0,
  },
];

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      children: [],
      pending: [{ label: '运行中子代理', prompt: 'running-prompt', session_id: 'child-1' }],
    },
    sessionView: {
      ok: true,
      session_id: 'child-1',
      title: '运行中子代理',
      messages: childToolMessages,
      user_message_times: [Date.now()],
      last_user_at: Date.now(),
      running: true,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    document.querySelector('.agent-popover-row.agent-popover-clickable')?.click();
    await new Promise((r) => setTimeout(r, 400));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    scroller.scrollTop = 120;
    const details = document.querySelector('.agent-process');
    const summary = details?.querySelector('.agent-process-summary');
    summary?.click();
    await new Promise((r) => setTimeout(r, 120));
    const opened = Boolean(details?.open);
    const scrollBefore = scroller.scrollTop;
    globalThis.__sessionViewOverride = {
      ok: true,
      session_id: 'child-1',
      title: '运行中子代理',
      messages: [
        ...${JSON.stringify(childToolMessages)},
        { role: 'assistant', content: '新增一段子代理输出。', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
      user_message_times: [Date.now()],
      last_user_at: Date.now(),
      running: true,
    };
    await new Promise((r) => setTimeout(r, 2400));
    const after = document.querySelector('.agent-process');
    body.dataset.childdetails = String(
      opened &&
        Boolean(after?.open) &&
        after.querySelector('.agent-tool-card') &&
        Math.abs((scroller?.scrollTop ?? 0) - scrollBefore) <= 2,
    );
  }, 1000);`,
  { childdetails: 'true' },
  6000,
);
console.log('ui-dom child details state across refresh test passed');

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      children: [],
      pending: [{ label: '运行中子代理', prompt: 'running-prompt', session_id: 'child-1' }],
    },
    sessionView: {
      ok: true,
      session_id: 'child-1',
      title: '运行中子代理',
      messages: [
        { role: 'user', content: '子代理任务', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
      user_message_times: [Date.now()],
      last_user_at: Date.now(),
      running: false,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    document.querySelector('.agent-popover-row.agent-popover-clickable')?.click();
    await new Promise((r) => setTimeout(r, 350));
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'reasoning_delta', delta: '主会话思考' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'tool_call_finished',
        name: 'subagent',
        arguments: JSON.stringify({ name: '票 05 新子会话', prompt: '主会话新开的子代理' }),
      },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'text_delta', delta: '主会话正文' },
    });
    handler?.onMessage?.('notifications/message', {
      type: 'approval_request',
      session_id: 'session-1',
      request: {
        tool_call_id: 'approval-main',
        tool_name: 'exec',
        arguments: { argv: ['echo', 'hi'] },
      },
    });
    await new Promise((r) => setTimeout(r, 250));
    const visibleText = document.querySelector('[data-agent-id="messages_scroll"]')?.textContent ?? '';
    body.dataset.childliveclear = String(
      !document.querySelector('.agent-process') &&
        !document.querySelector('.agent-tool-card') &&
        !document.querySelector('[data-approval-id="approval-main"]') &&
        !visibleText.includes('主会话思考') &&
        !visibleText.includes('主会话正文') &&
        !visibleText.includes('票 05 新子会话') &&
        (document.querySelector('.agent-chat-tab.active .agent-chat-tab-label')?.textContent ?? '').includes(
          '运行中子代理',
        ),
    );
  }, 1000);`,
  { childliveclear: 'true' },
  4000,
);
console.log('ui-dom child tab main live event isolation test passed');

const tabChildren = ['子会话一比较长的标题', '子会话二比较长的标题', '子会话三比较长的标题', '子会话四比较长的标题'];
await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      pending: [],
      children: tabChildren.map((title, index) => ({
        id: `tab-child-${index}`,
        parent_id: 'session-1',
        depth: 1,
        name: title,
        title,
        prompt: `prompt ${index}`,
        workspace: 'D:/repo',
        access: 'read',
        status: 'done',
      })),
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    for (const title of ${JSON.stringify(tabChildren)}) {
      document.querySelector('[title="查看子会话"]')?.click();
      await new Promise((r) => setTimeout(r, 120));
      const row = [...document.querySelectorAll('.agent-popover-row.agent-popover-clickable')].find(
        (item) => item.querySelector('.agent-popover-label')?.textContent === title,
      );
      row?.click();
      await new Promise((r) => setTimeout(r, 260));
    }
    const tabs = document.querySelector('.agent-chat-tabs');
    const scrollable = Boolean(tabs) && tabs.scrollWidth > tabs.clientWidth;
    const scrollbarWidth = tabs ? getComputedStyle(tabs).scrollbarWidth : '';
    const activeHolder = tabs?.querySelector('.agent-chat-tab-holder.active');
    const activeTarget = activeHolder ?? tabs?.querySelector('.agent-chat-tab.active');
    const targetRect = activeTarget?.getBoundingClientRect();
    const barRect = tabs?.getBoundingClientRect();
    const closeRect = activeHolder?.querySelector('.agent-chat-tab-close')?.getBoundingClientRect();
    const activeVisible =
      Boolean(targetRect && barRect && closeRect) &&
      targetRect.right <= barRect.right + 1 &&
      closeRect.right <= barRect.right + 1 &&
      closeRect.width > 0;
    const separated =
      Boolean(activeHolder) &&
      getComputedStyle(activeHolder).backgroundColor !== 'rgba(0, 0, 0, 0)';
    const holderLine = activeHolder ? getComputedStyle(activeHolder, '::after') : null;
    const activeButton = activeHolder?.querySelector('.agent-chat-tab.active');
    const underlineOnHolder =
      Boolean(holderLine && activeButton) &&
      holderLine.content !== 'none' &&
      holderLine.position === 'absolute' &&
      holderLine.height === '2px' &&
      getComputedStyle(activeButton).borderBottomColor === 'rgba(0, 0, 0, 0)';
    if (tabs) {
      tabs.scrollLeft = 0;
      tabs.dispatchEvent(
        new WheelEvent('wheel', { deltaY: 90, bubbles: true, cancelable: true }),
      );
    }
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.tabhide = String(
      scrollable &&
        scrollbarWidth === 'none' &&
        activeVisible &&
        separated &&
        underlineOnHolder &&
        tabs.scrollLeft > 0,
    );
  }, 900);`,
  { tabhide: 'true' },
  6000,
  '820,700',
);
console.log('ui-dom tab bar hidden scrollbar test passed');

const stateMainRunning = {
  ...stateBase,
  running: true,
  user_prompts: ['检查'],
  messages: [
    { role: 'user', content: '检查', tool_calls: [], tool_call_id: null, image_count: 0 },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        {
          id: 'main-t1',
          name: 'exec',
          arguments: JSON.stringify({ argv: ['echo', 'hi'], description: '查看主会话状态' }),
        },
      ],
      tool_call_id: null,
      image_count: 0,
    },
    { role: 'tool', content: 'done', tool_calls: [], tool_call_id: 'main-t1', image_count: 0 },
  ],
};

await runCheck(
  browser,
  makeStub({
    state: stateBase,
    subagentChildren: {
      ok: true,
      children: [],
      pending: [{ label: '运行中子代理', prompt: 'running-prompt', session_id: 'child-1' }],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('[title="查看子会话"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    document.querySelector('.agent-popover-row.agent-popover-clickable')?.click();
    await new Promise((r) => setTimeout(r, 400));
    globalThis.__stateOverride = ${JSON.stringify(stateMainRunning)};
    document.querySelector('.agent-chat-tabs .agent-chat-tab')?.click();
    await new Promise((r) => setTimeout(r, 500));
    body.dataset.mainrestore = String(
      Boolean(document.querySelector('.agent-process')) &&
        [...document.querySelectorAll('.agent-tool-label')].some((node) =>
          node.textContent.includes('查看主会话状态'),
        ),
    );
  }, 900);`,
  { mainrestore: 'true' },
  4500,
);
console.log('ui-dom return to running main restores process test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const summaryFrame = document.querySelector('.agent-panel-summary-frame');
    summaryFrame?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'summary',
      items: [
        {
          id: 'entry',
          label: '#42',
          tone: 'blue',
          icon: 'mapPin',
          title: '当前任务：#42（未完成）',
          action: { type: 'open', view: 'task' },
        },
        {
          id: 'maps',
          label: '需求列表',
          tone: 'purple',
          icon: 'map',
          action: { type: 'open', view: 'maps' },
        },
        {
          id: 'takeable',
          label: '可接',
          count: 3,
          tone: 'green',
          icon: 'target',
          action: { type: 'filter', filter: 'takeable', label: '' },
        },
        {
          id: 'fixate',
          label: '沉淀',
          tone: 'purple',
          icon: 'note',
          action: { type: 'insertPrompt', text: '请沉淀结论' },
        },
        {
          id: 'environment',
          label: '环境配置',
          tone: 'gray',
          icon: 'settings',
          action: { type: 'open', view: 'environment' },
        },
      ],
    });
    await new Promise((r) => setTimeout(r, 250));
    document.querySelector('.agent-mobile-composer-trigger')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const capsule = document.querySelector('.agent-panel-entries-composer');
    const buttons = [
      ...document.querySelectorAll(
        '.agent-panel-entries-composer .agent-panel-entry-composer',
      ),
    ];
    const labels = [
      ...document.querySelectorAll(
        '.agent-panel-entries-composer .agent-composer-seg-label, .agent-panel-entries-composer .agent-composer-seg-count',
      ),
    ];
    const entryLabel = capsule?.querySelector('.agent-panel-entry-composer > span');
    const visibleIcons = buttons.filter(
      (button) => button.querySelector('svg') && getComputedStyle(button).display !== 'none',
    ).length;
    const rect = capsule?.getBoundingClientRect();
    body.dataset.mobilesummary = String(
      buttons.length >= 5 &&
        visibleIcons === buttons.length &&
        labels.length >= 4 &&
        labels.every((node) => getComputedStyle(node).display === 'none') &&
        Boolean(entryLabel) &&
        getComputedStyle(entryLabel).display === 'none' &&
        Boolean(rect) &&
        rect.width > 0 &&
        rect.width <= window.innerWidth &&
        buttons.every((button) => {
          const box = button.getBoundingClientRect();
          return box.width > 0 && box.height > 0;
        }),
    );
  }, 1000);`,
  { mobilesummary: 'true' },
  5000,
  '390,844',
);
console.log('ui-dom mobile deck summary icons test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 800));
    const summaryFrame = document.querySelector('.agent-panel-summary-frame');
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    if (input) {
      input.value = '/implement #7';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    }
    document.querySelector('[data-agent-id="send_button"]')?.click();
    await new Promise((r) => setTimeout(r, 500));
    let received = [];
    try {
      received = JSON.parse(summaryFrame?.contentDocument?.body?.dataset.received ?? '[]');
    } catch {
      received = [];
    }
    body.dataset.promptbroadcast = String(
      received.some(
        (item) =>
          item.type === 'userPrompt' &&
          item.text === '/implement #7' &&
          item.sessionId === 'session-1' &&
          item.workspace === 'D:\\\\work\\\\proj-a\\\\default',
      ),
    );
  }, 1000);`,
  { promptbroadcast: 'true' },
  5000,
);
console.log('ui-dom prompt panel broadcast test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateMarkdown,
      messages: stateMarkdown.messages.map((message, index) =>
        index === stateMarkdown.messages.length - 1
          ? { ...message, reasoning_content: '先检查一下再回复。' }
          : message,
      ),
      usage: {
        input_tokens: 46500000,
        output_tokens: 168000,
        total_tokens: 46668000,
        cache_hit_tokens: 46000000,
        cache_miss_tokens: 500000,
      },
      turn_stats: [
        {
          turn: 1,
          duration_ms: 61000,
          usage: {
            input_tokens: 1000,
            output_tokens: 500,
            total_tokens: 1500,
            cache_hit_tokens: 500,
            cache_miss_tokens: 500,
          },
          subagent_usage: {
            input_tokens: 200,
            output_tokens: 50,
            total_tokens: 250,
            cache_hit_tokens: 50,
            cache_miss_tokens: 150,
          },
          subagent_count: 1,
        },
      ],
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 600));
    const turnStats = document.querySelector('.agent-turn-stats');
    const reasoning = document.querySelector('.agent-reasoning-body');
    const sessionStats = document.querySelector('.agent-session-token-stats');
    const turnStyle = turnStats ? getComputedStyle(turnStats) : null;
    const reasoningStyle = reasoning ? getComputedStyle(reasoning) : null;
    body.dataset.turnstats = String(
      Boolean(turnStats) &&
        !turnStats.title &&
        turnStats.textContent.includes('用时 1 分 1 秒') &&
        turnStats.textContent.includes('消耗 1.5K tokens') &&
        turnStats.textContent.includes('未命中入 0.5K / 出 0.5K / 已命中 0.5K') &&
        turnStats.textContent.includes('含子会话 0.25K tokens') &&
        Boolean(reasoning) &&
        turnStyle.fontSize === reasoningStyle.fontSize &&
        turnStyle.color === reasoningStyle.color,
    );
    body.dataset.sessiontokens = String(
      Boolean(sessionStats) &&
        !sessionStats.hidden &&
        !sessionStats.title &&
        sessionStats.textContent.includes('本会话 tokens 46.7M') &&
        sessionStats.textContent.includes('未命中入 500K / 出 168K / 已命中 46M'),
    );
  }, 900);`,
  { turnstats: 'true', sessiontokens: 'true' },
  5000,
);
console.log('ui-dom turn stats and session tokens test passed');

await runCheck(
  browser,
  makeStub({
    state: {
      ...stateMarkdown,
      running: true,
      sessions: [{ ...stateMarkdown.sessions[0], running: true, running_subagents: 0 }],
      messages_offset: 20,
      messages_total: 25,
      user_turns_before: 1,
      user_prompts: ['更早的问题', '当前问题'],
      user_message_times: [Date.now() - 60000, Date.now()],
      messages: [
        {
          role: 'assistant',
          content: '',
          tool_calls: [{ id: 'short-c1', name: 'read_file', arguments: '{}' }],
          tool_call_id: null,
          image_count: 0,
        },
        {
          role: 'tool',
          content: 'done',
          tool_calls: [],
          tool_call_id: 'short-c1',
          image_count: 0,
        },
        {
          role: 'assistant',
          content: '当前回复',
          tool_calls: [],
          tool_call_id: null,
          image_count: 0,
        },
      ],
    },
    historyOlder: {
      messages: [
        { role: 'user', content: '更早的问题', tool_calls: [], tool_call_id: null, image_count: 0 },
        { role: 'assistant', content: '更早的回答', tool_calls: [], tool_call_id: null, image_count: 0 },
      ],
      messages_offset: 18,
      messages_total: 25,
      user_turns_before: 0,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const fitsViewport = Boolean(scroller) && scroller.scrollHeight <= scroller.clientHeight + 1;
    scroller?.dispatchEvent(new WheelEvent('wheel', { deltaY: -120, bubbles: true }));
    await new Promise((r) => setTimeout(r, 500));
    const loaded = (globalThis.__pluginArgs ?? []).some(
      (call) => call.name === 'session_view' && Number(call.args?.offset) < 20,
    );
    const rendered = [...document.querySelectorAll('.agent-user')].some((node) =>
      node.textContent.includes('更早的问题'),
    );
    body.dataset.shortscroll = String(fitsViewport && loaded && rendered);
  }, 1100);`,
  { shortscroll: 'true' },
  5000,
);
console.log('ui-dom short running session loads older history on wheel test passed');

const stateFormula = {
  ...stateMarkdown,
  user_prompts: ['圆的方程公式'],
  messages: [
    {
      role: 'user',
      content: '圆的方程公式',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'assistant',
      content: [
        '若圆心坐标为 \\((a, b)\\)，半径为 \\(r\\)，则圆上任意一点 \\((x, y)\\) 满足：',
        '',
        '\\[',
        '\\boxed{(x - a)^2 + (y - b)^2 = r^2}',
        '\\]',
        '',
        '- 当圆心在原点 \\((0, 0)\\) 时，简化为：',
        '  \\[',
        '  \\boxed{x^2 + y^2 = r^2}',
        '  \\]',
      ].join('\n'),
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateFormula }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 2600));
    const rendered = [...document.querySelectorAll('.agent-math-rendered')];
    const display = rendered.filter((node) =>
      node.classList.contains('agent-math-rendered-display'),
    );
    const inline = rendered.filter((node) => !node.classList.contains('agent-math-rendered-display'));
    const displayStyle = display[0] ? getComputedStyle(display[0]) : null;
    body.dataset.formula = String(
      rendered.length === 6 &&
        display.length === 2 &&
        inline.length === 4 &&
        rendered.every((node) => Boolean(node.querySelector('.katex'))) &&
        !document.querySelector('.agent-math-inline') &&
        !document.querySelector('.agent-math-block') &&
        displayStyle?.overflowX === 'auto' &&
        displayStyle?.overflowY === 'hidden',
    );
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: {
        type: 'text_delta',
        delta: ${JSON.stringify('\n流式公式 \\((x+1)^2\\)：\n\\[\n\\boxed{x^2}\n\\]')},
      },
    });
    await new Promise((r) => setTimeout(r, 700));
    const streamRendered = [...document.querySelectorAll('.agent-math-rendered')].filter((node) =>
      node.textContent.includes('x'),
    );
    body.dataset.formulastream = String(
      document.querySelectorAll('.agent-math-rendered').length >= 8 &&
        streamRendered.length >= 2 &&
        streamRendered.every((node) => Boolean(node.querySelector('.katex'))),
    );
  }, 900);`,
  { formula: 'true', formulastream: 'true' },
  7000,
);
console.log('ui-dom formula katex rendering test passed');

const manyTurns = 30;
const stateManyTurns = {
  ...stateMarkdown,
  user_prompts: Array.from({ length: manyTurns }, (_, index) => `问题 ${index + 1}`),
  user_message_times: Array.from({ length: manyTurns }, (_, index) => Date.now() - (manyTurns - index) * 60000),
  messages: Array.from({ length: manyTurns }, (_, index) => [
    {
      role: 'user',
      content: `问题 ${index + 1}`,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'assistant',
      content: `回答 ${index + 1}`,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ]).flat(),
};
const manyTurnsRail = {
  ok: true,
  turns: Array.from({ length: manyTurns }, (_, index) => ({
    turn: index + 1,
    prompt: `问题 ${index + 1}`,
    response: `回答 ${index + 1}`,
  })),
  has_more: false,
};

await runCheck(
  browser,
  makeStub({ state: stateManyTurns, historyTurns: manyTurnsRail }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 600));
    const activeTurn = () => {
      const mark = document.querySelector('.agent-turn-mark.is-active');
      return mark ? mark.dataset.turn : '';
    };
    const atBottom = activeTurn();
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    scroller.scrollTop = 0;
    scroller.dispatchEvent(new Event('scroll'));
    await new Promise((r) => setTimeout(r, 250));
    const afterFastScroll = activeTurn();
    body.dataset.turnrailactive = String(
      atBottom === String(${manyTurns}) &&
        afterFastScroll !== String(${manyTurns}) &&
        Number(afterFastScroll) > 0 &&
        Number(afterFastScroll) <= 3,
    );
  }, 900);`,
  { turnrailactive: 'true' },
  5000,
);
console.log('ui-dom turn rail active stays at scrolled turn test passed');

const navTurns = 30;
const stateNavTurns = {
  ...stateMarkdown,
  user_prompts: Array.from({ length: navTurns }, (_, index) => `导航问题 ${index + 1}`),
  user_message_times: Array.from({ length: navTurns }, (_, index) => Date.now() - (navTurns - index) * 60000),
  messages: Array.from({ length: navTurns }, (_, index) => {
    const lines = [1, 12, 3, 20, 2][index % 5];
    const answer = Array.from(
      { length: lines },
      (_, line) => `回答 ${index + 1} 第 ${line + 1} 行，用于测试不同消息高度下的导航定位准确性。`,
    ).join('\n');
    return [
      {
        role: 'user',
        content: `导航问题 ${index + 1}`,
        tool_calls: [],
        tool_call_id: null,
        image_count: 0,
      },
      {
        role: 'assistant',
        content: answer,
        tool_calls: [],
        tool_call_id: null,
        image_count: 0,
      },
    ];
  }).flat(),
};
const navTurnsRail = {
  ok: true,
  turns: Array.from({ length: navTurns }, (_, index) => ({
    turn: index + 1,
    prompt: `导航问题 ${index + 1}`,
    response: `回答 ${index + 1}`,
  })),
  has_more: false,
};

await runCheck(
  browser,
  makeStub({ state: stateNavTurns, historyTurns: navTurnsRail }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 700));
    const mark = document.querySelector('.agent-turn-mark[data-turn="12"]');
    mark?.click();
    await new Promise((r) => setTimeout(r, 1100));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const user = document.querySelector('[data-agent-turn="12"]');
    const offset =
      scroller && user
        ? Math.round(user.getBoundingClientRect().top - scroller.getBoundingClientRect().top)
        : -999;
    const activeMark = document.querySelector('.agent-turn-mark.is-active');
    body.dataset.turnjump = String(offset);
    body.dataset.turnjumpclicked = String(Boolean(mark));
    body.dataset.turnjumpactive = String(activeMark?.dataset.turn ?? '');
  }, 600);`,
  { turnjump: '16', turnjumpclicked: 'true', turnjumpactive: '12' },
  5500,
  '1400,900',
);
console.log('ui-dom turn rail click lands at user message start test passed');

const scrollAnchorTurns = 30;
const scrollAnchorOlderTurns = 4;
const scrollAnchorLines = [1, 12, 3, 20, 2];
const scrollAnchorMessagesFor = (turn) => {
  const lines = scrollAnchorLines[(turn - 1) % scrollAnchorLines.length];
  const answer = Array.from(
    { length: lines },
    (_, line) => `定位回答 ${turn} 第 ${line + 1} 行，用于制造不同的消息块高度。`,
  ).join('\\n');
  return [
    {
      role: 'user',
      content: `定位问题 ${turn}`,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
    {
      role: 'assistant',
      content: answer,
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ];
};
const stateScrollAnchor = {
  ...stateMarkdown,
  user_prompts: Array.from(
    { length: scrollAnchorTurns },
    (_, index) => `定位问题 ${index + 1}`,
  ),
  user_message_times: Array.from(
    { length: scrollAnchorTurns },
    (_, index) => Date.now() - (scrollAnchorTurns - index) * 60000,
  ),
  messages: Array.from(
    { length: scrollAnchorTurns - scrollAnchorOlderTurns },
    (_, index) => scrollAnchorMessagesFor(index + scrollAnchorOlderTurns + 1),
  ).flat(),
  messages_offset: scrollAnchorOlderTurns * 2,
  messages_total: scrollAnchorTurns * 2,
  user_turns_before: scrollAnchorOlderTurns,
};
const scrollAnchorRail = {
  ok: true,
  turns: Array.from({ length: scrollAnchorTurns }, (_, index) => ({
    turn: index + 1,
    prompt: `定位问题 ${index + 1}`,
    response: `定位回答 ${index + 1}`,
  })),
  has_more: false,
};

await runCheck(
  browser,
  makeStub({
    state: stateScrollAnchor,
    historyTurns: scrollAnchorRail,
    historyOlderDelay: 400,
    historyOlder: {
      messages: Array.from(
        { length: scrollAnchorOlderTurns },
        (_, index) => scrollAnchorMessagesFor(index + 1),
      ).flat(),
      messages_offset: 0,
      messages_total: scrollAnchorTurns * 2,
      user_turns_before: 0,
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 800));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const mark = document.querySelector('.agent-turn-mark[data-turn="5"]');
    mark?.click();
    await new Promise((r) => setTimeout(r, 180));
    scroller?.dispatchEvent(
      new WheelEvent('wheel', { deltaY: -120, bubbles: true, cancelable: true }),
    );
    await new Promise((r) => setTimeout(r, 60));
    const targetBefore = document.querySelector('[data-agent-turn="5"]');
    const offsetBefore = targetBefore
      ? Math.round(
          targetBefore.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top,
        )
      : -999;
    await new Promise((r) => setTimeout(r, 650));
    const targetAfter = document.querySelector('[data-agent-turn="5"]');
    const offsetAfter = targetAfter
      ? Math.round(
          targetAfter.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top,
        )
      : -999;
    const loadedOlder = (globalThis.__pluginArgs ?? []).some(
      (call) => call.name === 'session_view' && Number(call.args?.offset) < 8,
    );
    body.dataset.scrollanchor = String(
      Boolean(mark) &&
        loadedOlder &&
        Boolean(targetBefore) &&
        Boolean(targetAfter) &&
        Math.abs(offsetAfter - offsetBefore) <= 2,
    );
  }, 900);`,
  { scrollanchor: 'true' },
  7000,
  '1400,900',
);
console.log('ui-dom older history load preserves jumped viewport test passed');

const midTurnTurns = 10;
const midTurnMessages = Array.from(
  { length: midTurnTurns },
  (_, index) => scrollAnchorMessagesFor(index + 1),
).flat();
const stateMidTurn = {
  ...stateMarkdown,
  user_prompts: Array.from(
    { length: midTurnTurns },
    (_, index) => `定位问题 ${index + 1}`,
  ),
  user_message_times: Array.from(
    { length: midTurnTurns },
    (_, index) => Date.now() - (midTurnTurns - index) * 60000,
  ),
  messages: midTurnMessages.slice(5),
  messages_offset: 5,
  messages_total: midTurnTurns * 2,
  user_turns_before: 3,
};
const midTurnRail = {
  ok: true,
  turns: Array.from({ length: midTurnTurns }, (_, index) => ({
    turn: index + 1,
    prompt: `定位问题 ${index + 1}`,
    response: `定位回答 ${index + 1}`,
  })),
  has_more: false,
};
const midTurnHistoryOlder = {
  messages: midTurnMessages.slice(0, 5),
  messages_offset: 0,
  messages_total: midTurnTurns * 2,
  user_turns_before: 0,
};

await runCheck(
  browser,
  makeStub({
    state: stateMidTurn,
    historyTurns: midTurnRail,
    historyOlder: midTurnHistoryOlder,
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 800));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    const mark = document.querySelector('.agent-turn-mark[data-turn="3"]');
    mark?.click();
    await new Promise((r) => setTimeout(r, 1100));
    const target = document.querySelector('[data-agent-turn="3"]');
    const offset = target
      ? Math.round(
          target.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top,
        )
      : -999;
    const olderLoaded = (globalThis.__pluginArgs ?? []).some(
      (call) =>
        call.name === 'session_view' &&
        Number(call.args?.offset) < 5,
    );
    const activeMark = document.querySelector('.agent-turn-mark.is-active');
    body.dataset.turnmidthistory = String(olderLoaded);
    body.dataset.turnmidoffset = String(offset);
    body.dataset.turnmidactive = String(activeMark?.dataset.turn ?? '');
  }, 600);`,
  { turnmidthistory: 'true', turnmidoffset: '16', turnmidactive: '3' },
  6000,
  '1400,900',
);
console.log('ui-dom turn rail mid-turn window loads user anchor test passed');

await runCheck(
  browser,
  makeStub({
    state: stateMidTurn,
    historyTurns: midTurnRail,
    historyOlder: midTurnHistoryOlder,
    historyOlderDelay: 300,
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 800));
    const scroller = document.querySelector('[data-agent-id="messages_scroll"]');
    document.querySelector('.agent-turn-mark[data-turn="1"]')?.click();
    document.querySelector('.agent-turn-mark[data-turn="2"]')?.click();
    await new Promise((r) => setTimeout(r, 1400));
    const olderCalls = (globalThis.__pluginArgs ?? []).filter(
      (call) =>
        call.name === 'session_view' &&
        Number(call.args?.offset) < 5,
    );
    const target = document.querySelector('[data-agent-turn="2"]');
    const offset = target
      ? Math.round(
          target.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top,
        )
      : -999;
    const activeMark = document.querySelector('.agent-turn-mark.is-active');
    body.dataset.turnrapidcalls = String(olderCalls.length);
    body.dataset.turnrapidoffset = String(offset);
    body.dataset.turnrapidactive = String(activeMark?.dataset.turn ?? '');
  }, 600);`,
  { turnrapidcalls: '1', turnrapidoffset: '16', turnrapidactive: '2' },
  6500,
  '1400,900',
);
console.log('ui-dom turn rail rapid clicks serialize history load test passed');

const stateSidebarAlign = {
  ...stateBase,
  running: false,
  projects: [
    { name: 'empty-proj', path: 'D:\\\\work\\\\empty-proj', session_count: 0 },
    { name: 'proj-a', path: 'D:\\\\work\\\\proj-a', session_count: 6 },
  ],
  sessions: Array.from({ length: 6 }, (_, index) => ({
    ...stateBase.sessions[0],
    id: `session-${index + 1}`,
    title: `会话 ${index + 1}`,
    active: index === 0,
    pinned: false,
    running: false,
    running_subagents: 0,
  })),
};

await runCheck(
  browser,
  makeStub({ state: stateSidebarAlign }),
  `setTimeout(async () => {
    const body = document.body;
    document.querySelector('.agent-expand-toggle')?.click();
    await new Promise((r) => setTimeout(r, 100));
    const empty = document.querySelector('.agent-project-empty');
    const expand = document.querySelector('.agent-expand-toggle');
    const title = document.querySelector('.agent-session-title');
    const textLeft = (node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      return range.getBoundingClientRect().left;
    };
    const titleLeft = title ? textLeft(title) : NaN;
    body.dataset.sidebaralign = String(
      empty?.textContent === '暂无会话' &&
        expand?.textContent === '收起会话' &&
        Boolean(title) &&
        Math.abs(textLeft(empty) - titleLeft) <= 1 &&
        Math.abs(textLeft(expand) - titleLeft) <= 1,
    );
  }, 900);`,
  { sidebaralign: 'true' },
  4500,
);
console.log('ui-dom sidebar empty and collapse text alignment test passed');

await runCheck(
  browser,
  makeStub({ state: stateSidebarAlign }),
  `setTimeout(() => {
    const body = document.body;
    const isNone = (node) => Boolean(node) && getComputedStyle(node).userSelect === 'none';
    const projectTitle = document.querySelector('.agent-project-title');
    const sessionTitle = document.querySelector('.agent-session-title');
    const headerTitle = document.querySelector('[data-agent-id="session_title"]');
    const meta = document.querySelector('.agent-session-meta');
    body.dataset.titleselect = String(
      isNone(projectTitle) && isNone(sessionTitle) && isNone(headerTitle) && Boolean(meta) && !isNone(meta),
    );
  }, 900);`,
  { titleselect: 'true' },
  4500,
);
console.log('ui-dom project and session titles disable text selection test passed');

await runCheck(
  browser,
  makeStub({ state: statePanel, extensions: panelExtensions }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const topEntry = () =>
      document.querySelector(
        '.agent-panel-entries-topbar [data-panel-extension="deck/composer"]',
      );
    const composerEntry = () =>
      document.querySelector(
        '.agent-panel-entry-composer[data-panel-extension="deck/composer"]',
      );
    const input = () => document.querySelector('[data-agent-id="prompt_input"] textarea');
    const initPinned = () => {
      try {
        const received = JSON.parse(
          document.querySelector('.agent-panel-frame')?.contentDocument?.body?.dataset
            .received ?? '[]',
        );
        return received.filter((item) => item.type === 'init').at(-1)?.pinned;
      } catch {
        return null;
      }
    };
    const sendPin = (pinned) =>
      document.querySelector('.agent-panel-frame')?.contentWindow?.__sendPanelMessage?.({
        source: 'agent-panel',
        version: 1,
        type: 'pin',
        pinned,
      });
    const panelVisible = Boolean(
      composerEntry() &&
        document.querySelector('.agent-panel-summary-frame') &&
        !topEntry(),
    );
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const drawerOpened = Boolean(
      document.querySelector('.agent-panel-overlay') &&
        document.querySelector('.agent-panel-frame') &&
        composerEntry() &&
        initPinned() === true,
    );
    sendPin(false);
    await new Promise((r) => setTimeout(r, 120));
    const pinFalseHidesPanel = Boolean(
      document.querySelector('.agent-panel-overlay') &&
        !composerEntry() &&
        topEntry(),
    );
    sendPin(true);
    await new Promise((r) => setTimeout(r, 120));
    const pinTrueShowsPanel = Boolean(
      document.querySelector('.agent-panel-overlay') &&
        composerEntry() &&
        !topEntry(),
    );
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await new Promise((r) => setTimeout(r, 180));
    const drawerClosedKeepsPanel = Boolean(
      !document.querySelector('.agent-panel-overlay') &&
        composerEntry() &&
        !topEntry(),
    );
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const pinSurvivesDrawerClose = Boolean(
      document.querySelector('.agent-panel-overlay') && initPinned() === true,
    );
    input()?.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    input()?.focus();
    await new Promise((r) => setTimeout(r, 180));
    const focusClosesDrawer = Boolean(
      !document.querySelector('.agent-panel-overlay') &&
        composerEntry() &&
        !topEntry(),
    );
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const pinSurvivesFocus = Boolean(
      document.querySelector('.agent-panel-overlay') && initPinned() === true,
    );
    document.querySelector('.agent-panel-composer-close')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const panelCloseHidesPanel = Boolean(
      !document.querySelector('.agent-panel-overlay') &&
        !composerEntry() &&
        topEntry(),
    );
    topEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const hiddenPanelHasPinFalse = Boolean(
      document.querySelector('.agent-panel-overlay') && initPinned() === false,
    );
    sendPin(true);
    await new Promise((r) => setTimeout(r, 120));
    const pinRevealsPanel = Boolean(
      document.querySelector('.agent-panel-overlay') &&
        composerEntry() &&
        !topEntry(),
    );
    sendPin(false);
    await new Promise((r) => setTimeout(r, 120));
    const pinOffHidesAgain = Boolean(
      document.querySelector('.agent-panel-overlay') &&
        !composerEntry() &&
        topEntry(),
    );
    sendPin(true);
    await new Promise((r) => setTimeout(r, 120));
    document.querySelector('.agent-panel-frame')?.contentWindow?.__sendPanelMessage?.({
      source: 'agent-panel',
      version: 1,
      type: 'close',
    });
    await new Promise((r) => setTimeout(r, 180));
    const drawerXKeepsPanel = Boolean(
      !document.querySelector('.agent-panel-overlay') &&
        composerEntry() &&
        !topEntry(),
    );
    composerEntry()?.click();
    await new Promise((r) => setTimeout(r, 650));
    const drawerXKeepsPin = Boolean(
      document.querySelector('.agent-panel-overlay') && initPinned() === true,
    );
    body.dataset.panelpin = String(
      panelVisible &&
        drawerOpened &&
        pinFalseHidesPanel &&
        pinTrueShowsPanel &&
        drawerClosedKeepsPanel &&
        pinSurvivesDrawerClose &&
        focusClosesDrawer &&
        pinSurvivesFocus &&
        panelCloseHidesPanel &&
        hiddenPanelHasPinFalse &&
        pinRevealsPanel &&
        pinOffHidesAgain &&
        drawerXKeepsPanel &&
        drawerXKeepsPin,
    );
  }, 900);`,
  { panelpin: 'true' },
  12000,
  '1200,800',
);
console.log('ui-dom panel pin matches panel visibility and drawer close keeps it test passed');

await runCheck(
  browser,
  makeStub({
    state: statePanel,
    extensions: {
      ...panelExtensions,
      extensions: panelExtensions.extensions.map((item) => ({
        ...item,
        enabled: false,
        status: 'disabled',
      })),
    },
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 400));
    const input = document.querySelector('[data-agent-id="prompt_input"] textarea');
    input.focus();
    input.value = 'deck 停用时仍可输入';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.deckdisabled = String(
      !document.querySelector('[data-panel-extension]') &&
        !document.querySelector('.agent-panel-overlay') &&
        !document.querySelector('.agent-panel-entries-composer .agent-panel-entry') &&
        input.value === 'deck 停用时仍可输入' &&
        !document.querySelector('[data-agent-id="prompt_input"] textarea')?.disabled,
    );
  }, 700);`,
  { deckdisabled: 'true' },
  4000,
  '1200,800',
);
console.log('ui-dom disabled deck leaves normal interaction untouched test passed');

const stateMissingImage = {
  ...stateBase,
  running: false,
  user_prompts: ['还是一样'],
  user_attachments: [
    [
      {
        name: '{D3433E0E-46D1-4D3B-87CC-25F1E09B85FD}.png',
        path: 'attachments/session-1/missing.png',
        mime: 'image/png',
        kind: 'image',
        size: 142864,
      },
    ],
  ],
  messages: [
    { role: 'user', content: '还是一样', tool_calls: [], tool_call_id: null, image_count: 1 },
    { role: 'assistant', content: '收到', tool_calls: [], tool_call_id: null, image_count: 0 },
  ],
};

await runCheck(
  browser,
  makeStub({
    state: stateMissingImage,
    filePreviewError: '文件不存在：attachments/session-1/missing.png',
  }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((r) => setTimeout(r, 500));
    const thumb = document.querySelector('.agent-image-thumb');
    const failed = Boolean(
      thumb &&
        thumb.classList.contains('failed') &&
        thumb.textContent.includes('图片文件已被清理'),
    );
    thumb?.click();
    await new Promise((r) => setTimeout(r, 180));
    const toast = document.querySelector('.agent-toast')?.textContent ?? '';
    body.dataset.imagecleaned = String(
      failed &&
        toast.includes('图片文件已被清理') &&
        !toast.includes('打开文件失败'),
    );
  }, 800);`,
  { imagecleaned: 'true' },
  4000,
  '1200,800',
);
console.log('ui-dom missing image attachment shows cleaned notice test passed');

const stateProjects = {
  ...stateBase,
  workspace: 'D:/work',
  running: false,
  projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
  sessions: [{ ...stateBase.sessions[0], running: false, running_subagents: 0 }],
};
const projectDirectories = {
  'D:/work': {
    path: 'D:/work',
    parent: 'D:/',
    entries: [
      { name: 'other', path: 'D:/other' },
      { name: 'proj-a', path: 'D:/work/proj-a' },
    ],
    truncated: false,
  },
  'D:/other': {
    path: 'D:/other',
    parent: 'D:/',
    entries: [{ name: 'sub', path: 'D:/other/sub' }],
    truncated: false,
  },
  'D:/work/proj-a': {
    path: 'D:/work/proj-a',
    parent: 'D:/work',
    entries: [],
    truncated: false,
  },
};
await runCheck(
  browser,
  makeStub({
    state: stateProjects,
    projectsList: {
      ok: true,
      root: 'D:/work',
      projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
    },
    directoryListings: projectDirectories,
  }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 2500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    const clickByTitle = (root, title) =>
      root?.querySelector('[title="' + title + '"]')?.click();
    const calls = (name) => (globalThis.__pluginArgs ?? []).filter((call) => call.name === name);
    const buttonByText = (root, text) =>
      [...(root?.querySelectorAll('button') ?? [])].find(
        (button) => button.textContent.trim() === text,
      );

    await wait(700);
    const sidebarReady = Boolean(
      document.querySelector('.agent-project-actions [title="迁移工作空间"]') &&
        document.querySelector('.agent-workspace-actions [title="打开项目"]') &&
        document.querySelector('.agent-workspace-actions [title="新建项目"]'),
    );

    document.querySelector('.agent-settings-entry')?.click();
    await wait(400);
    const navButton = [...document.querySelectorAll('.agent-settings-nav-item')].find(
      (item) => item.textContent.includes('项目管理'),
    );
    navButton?.click();
    await wait(250);

    const settingsReady = Boolean(
      document.querySelector('.agent-settings-tab-head [title="打开项目"]') &&
        document.querySelector('.agent-settings-tab-head [title="新建项目"]') &&
        document.querySelector('.agent-settings-card [title="迁移工作空间"]'),
    );

    clickByTitle(document.querySelector('.agent-settings-tab-head'), '新建项目');
    const form = await waitFor(() => document.querySelector('.agent-dialog-wide'));
    const nameInput = form?.querySelector('input[placeholder="例如：my-project"]');
    if (nameInput) {
      nameInput.value = 'demo';
      nameInput.dispatchEvent(new Event('input', { bubbles: true }));
    }
    buttonByText(form, '选择目录')?.click();
    const locationPicker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const locationEntry = await waitFor(() =>
      locationPicker?.querySelector('.agent-picker-entry[title="D:/other"]'),
    );
    const locationPickerReady = Boolean(
      locationPicker?.querySelector('.agent-picker-title')?.textContent === '选择项目位置' &&
        locationEntry,
    );
    locationEntry?.click();
    const locationPathText =
      (await waitFor(() => {
        const text = locationPicker?.querySelector('.agent-picker-current')?.textContent ?? '';
        return text.includes('D:/other') ? text : null;
      })) ?? '';
    const locationConfirm = locationPicker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => locationConfirm && !locationConfirm.disabled);
    locationConfirm?.click();
    await waitFor(() => !document.querySelector('.agent-picker-backdrop'));
    const locationAfterPicker = form?.querySelector('.agent-dialog-path-row input')?.value ?? '';
    const pickerClosedAfterLocation = !document.querySelector('.agent-picker-backdrop');
    buttonByText(form, '创建项目')?.click();
    await waitFor(() => calls('project_create').length > 0);
    await wait(250);
    const createProjectCall = calls('project_create').at(-1);
    const createdWithLocation = Boolean(
      createProjectCall &&
        createProjectCall.args.name === 'demo' &&
        createProjectCall.args.location === 'D:/other',
    );

    clickByTitle(document.querySelector('.agent-settings-tab-head'), '打开项目');
    const openPicker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const openEntry = await waitFor(() =>
      openPicker?.querySelector('.agent-picker-entry[title="D:/work/proj-a"]'),
    );
    const openPickerReady = Boolean(
      openPicker?.querySelector('.agent-picker-title')?.textContent === '打开项目' &&
        openEntry,
    );
    openEntry?.click();
    await waitFor(() => {
      const text = openPicker?.querySelector('.agent-picker-current')?.textContent ?? '';
      return text.includes('D:/work/proj-a');
    });
    const openConfirm = openPicker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => openConfirm && !openConfirm.disabled);
    openConfirm?.click();
    await waitFor(() => calls('project_open').length > 0);
    await wait(300);
    const openProjectCall = calls('project_open').at(-1);
    const openedProject = Boolean(
      openProjectCall &&
        openProjectCall.args.path === 'D:/work/proj-a' &&
        !document.querySelector('.agent-picker-backdrop'),
    );

    const migrateButton = document.querySelector('.agent-settings-card [title="迁移工作空间"]');
    migrateButton?.click();
    const migratePicker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const migrateEntry = await waitFor(() =>
      migratePicker?.querySelector('.agent-picker-entry[title="D:/other"]'),
    );
    const migratePickerReady = Boolean(
      migratePicker?.querySelector('.agent-picker-title')?.textContent === '迁移工作空间' &&
        migrateEntry,
    );
    migrateEntry?.click();
    await waitFor(() => {
      const text = migratePicker?.querySelector('.agent-picker-current')?.textContent ?? '';
      return text.includes('D:/other');
    });
    const migrateConfirm = migratePicker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => migrateConfirm && !migrateConfirm.disabled);
    migrateConfirm?.click();
    const confirmDialog = await waitFor(() => document.querySelector('.agent-dialog'));
    const confirmMessage = confirmDialog?.querySelector('.agent-dialog-message')?.textContent ?? '';
    const migrateConfirmReady = Boolean(
      confirmMessage.includes('D:/work/proj-a') &&
        confirmMessage.includes('D:/other/proj-a'),
    );
    confirmDialog?.querySelector('.agent-dialog-confirm')?.click();
    await waitFor(() => calls('project_migrate').length > 0);
    await wait(300);
    const migrateCall = calls('project_migrate').at(-1);
    const migrated = Boolean(
      migrateCall &&
        migrateCall.args.name === 'proj-a' &&
        migrateCall.args.location === 'D:/other' &&
        !document.querySelector('.agent-dialog'),
    );

    body.dataset.sidebarprojects = String(sidebarReady);
    body.dataset.projectssettings = String(settingsReady);
    body.dataset.locationpicker = String(
      locationPickerReady &&
        locationPathText.includes('D:/other') &&
        locationAfterPicker === 'D:/other' &&
        pickerClosedAfterLocation &&
        createdWithLocation,
    );
    body.dataset.openproject = String(openPickerReady && openedProject);
    body.dataset.migrateproject = String(migratePickerReady && migrateConfirmReady && migrated);

    document.querySelector('.agent-settings-card [title="删除项目"]')?.click();
    const deleteDialog = await waitFor(() => document.querySelector('.agent-dialog'));
    const deleteCheckbox = deleteDialog?.querySelector('.agent-dialog-checkbox input');
    const deleteDialogReady = Boolean(
      deleteDialog &&
        deleteCheckbox &&
        !deleteCheckbox.checked &&
        deleteDialog.textContent.includes('同时删除项目信息（.scratch）') &&
        (deleteDialog.querySelector('.agent-dialog-message')?.textContent ?? '').includes('只从项目注册表移除') &&
        (deleteDialog.querySelector('.agent-dialog-message')?.textContent ?? '').includes('.scratch'),
    );
    deleteDialog?.querySelector('.agent-dialog-confirm')?.click();
    await waitFor(() => calls('project_delete').length > 0);
    await wait(200);
    const defaultDeleteCall = calls('project_delete').at(-1);
    const nextDeleteButton = await waitFor(() =>
      document.querySelector('.agent-settings-card [title="删除项目"]'),
    );
    nextDeleteButton?.click();
    const secondDialog = await waitFor(() => document.querySelector('.agent-dialog'));
    secondDialog?.querySelector('.agent-dialog-checkbox input')?.click();
    secondDialog?.querySelector('.agent-dialog-confirm')?.click();
    await waitFor(() => calls('project_delete').length > 1);
    await wait(200);
    const checkedDeleteCall = calls('project_delete').at(-1);
    body.dataset.deleteproject = String(
      deleteDialogReady &&
        defaultDeleteCall?.args?.name === 'proj-a' &&
        defaultDeleteCall?.args?.delete_scratch === false &&
        checkedDeleteCall?.args?.name === 'proj-a' &&
        checkedDeleteCall?.args?.delete_scratch === true,
    );
  }, 800);`,
  {
    sidebarprojects: 'true',
    projectssettings: 'true',
    locationpicker: 'true',
    openproject: 'true',
    migrateproject: 'true',
    deleteproject: 'true',
  },
  8500,
  '1400,900',
);
console.log('ui-dom project workspace picker and migration test passed');

const stateUngrouped = {
  ...stateBase,
  workspace: 'D:/work',
  running: false,
  selected_project: 'proj-a',
  project: 'proj-a',
  projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
  sessions: [
    {
      ...stateBase.sessions[0],
      id: 'proj-session',
      title: '项目会话',
      project: 'proj-a',
      workspace: 'D:/work/proj-a',
      active: true,
      running: false,
      running_subagents: 0,
    },
    {
      ...stateBase.sessions[0],
      id: 'legacy-session',
      title: '未分组会话',
      project: null,
      workspace: 'D:/legacy/pdf-edit',
      active: false,
      running: false,
      running_subagents: 0,
    },
  ],
};
const ungroupedDirectories = {
  'D:/work': {
    path: 'D:/work',
    parent: 'D:/',
    entries: [{ name: 'target', path: 'D:/work/target' }],
    truncated: false,
  },
  'D:/work/target': {
    path: 'D:/work/target',
    parent: 'D:/work',
    entries: [],
    truncated: false,
  },
};
await runCheck(
  browser,
  makeStub({ state: stateUngrouped, directoryListings: ungroupedDirectories }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 2500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    await wait(700);
    const projectActiveBefore = Boolean(
      [...document.querySelectorAll('.agent-project-row.active')].some((row) =>
        row.textContent.includes('proj-a'),
      ),
    );
    const legacyRow = [...document.querySelectorAll('.agent-session-row')].find((row) =>
      row.textContent.includes('未分组会话'),
    );
    legacyRow?.click();
    const cleared = await waitFor(
      () => document.querySelectorAll('.agent-project-row.active').length === 0,
    );
    const legacyActive = Boolean(
      [...document.querySelectorAll('.agent-session-row.active')].some((row) =>
        row.textContent.includes('未分组会话'),
      ),
    );
    body.dataset.ungroupedhighlight = String(projectActiveBefore && Boolean(cleared) && legacyActive);

    const calls = (name) => (globalThis.__pluginArgs ?? []).filter((call) => call.name === name);
    const migrateButton = document.querySelector('.agent-project-row.legacy [title="迁移工作空间"]');
    const migrateActions = migrateButton?.closest('.agent-project-actions');
    body.dataset.ungroupedmigratevisible = String(
      Boolean(migrateButton) &&
        getComputedStyle(migrateActions).visibility === 'visible' &&
        getComputedStyle(migrateActions).opacity === '1',
    );
    migrateButton?.click();
    const migratePicker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const migrateEntry = await waitFor(() =>
      migratePicker?.querySelector('.agent-picker-entry[title="D:/work/target"]'),
    );
    migrateEntry?.click();
    await waitFor(() => {
      const text = migratePicker?.querySelector('.agent-picker-current')?.textContent ?? '';
      return text.includes('D:/work/target');
    });
    const migrateConfirm = migratePicker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => migrateConfirm && !migrateConfirm.disabled);
    migrateConfirm?.click();
    const confirmDialog = await waitFor(() => document.querySelector('.agent-dialog'));
    const confirmMessage = confirmDialog?.querySelector('.agent-dialog-message')?.textContent ?? '';
    confirmDialog?.querySelector('.agent-dialog-confirm')?.click();
    await waitFor(() => calls('ungrouped_migrate').length > 0);
    await wait(200);
    const migrateCall = calls('ungrouped_migrate').at(-1);
    body.dataset.ungroupedmigrate = String(
      Boolean(migrateButton) &&
        migrateCall &&
        migrateCall.args.location === 'D:/work/target' &&
        confirmMessage.includes('D:/legacy/pdf-edit') &&
        confirmMessage.includes('D:/work/target/pdf-edit') &&
        !document.querySelector('.agent-dialog'),
    );
  }, 1200);`,
  { ungroupedhighlight: 'true', ungroupedmigratevisible: 'true', ungroupedmigrate: 'true' },
  6500,
);
console.log('ui-dom ungrouped session highlight and migration test passed');

await runCheck(
  browser,
  makeStub({ state: stateUngrouped }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 2500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    await wait(700);
    const calls = (name) => (globalThis.__pluginArgs ?? []).filter((call) => call.name === name);
    const stateCallsBefore = calls('state').length;
    const legacyRow = [...document.querySelectorAll('.agent-session-row')].find((row) =>
      row.textContent.includes('未分组会话'),
    );
    legacyRow?.click();
    const legacyActive = await waitFor(() =>
      [...document.querySelectorAll('.agent-session-row.active')].some((row) =>
        row.textContent.includes('未分组会话'),
      ),
    );
    await wait(200);
    body.dataset.lightweightactive = String(Boolean(legacyActive));
    body.dataset.lightweightlists = String(
      document.querySelectorAll('.agent-session-row').length === 2 &&
        document.querySelectorAll('.agent-project-row').length === 2,
    );
    body.dataset.lightweightnostate = String(
      calls('session_switch').length === 1 &&
        calls('session_state').length === 1 &&
        calls('state').length === stateCallsBefore,
    );
    const sessionsBefore = calls('sessions_list').length;
    const sessionStateBefore = calls('session_state').length;
    globalThis.__agentHandlers?.[0]?.onMessage?.('notifications/message', {
      type: 'session_catalog_changed',
      revision: 9,
      kind: 'session_renamed',
      session_id: 's-ungrouped',
    });
    await wait(300);
    body.dataset.catalogsync = String(
      calls('sessions_list').length > sessionsBefore &&
        calls('session_state').length === sessionStateBefore &&
        calls('state').length === stateCallsBefore,
    );
  }, 1200);`,
  { lightweightactive: 'true', lightweightlists: 'true', lightweightnostate: 'true', catalogsync: 'true' },
  4000,
);
console.log('ui-dom lightweight switch state test passed');

const stateProjectExpand = {
  ...stateBase,
  running: false,
  project: 'proj-a',
  selected_project: 'proj-a',
  projects: [
    { name: 'proj-a', path: 'D:\\work\\proj-a', session_count: 1 },
    { name: 'proj-b', path: 'D:\\work\\proj-b', session_count: 1 },
  ],
  sessions: [
    {
      id: 'session-1',
      title: '项目会话',
      archived: false,
      pinned: false,
      active: true,
      running: false,
      running_subagents: 0,
      subagent_count: 0,
      last_user_at: Date.now(),
      workspace: 'D:\\work\\proj-a',
      project: 'proj-a',
    },
    {
      id: 'session-2',
      title: '其他会话',
      archived: false,
      pinned: false,
      active: false,
      running: false,
      running_subagents: 0,
      subagent_count: 0,
      last_user_at: Date.now() - 1000,
      workspace: 'D:\\work\\proj-b',
      project: 'proj-b',
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateProjectExpand, sessionNew: true }),
  `localStorage.setItem('agent.collapsedProjects', JSON.stringify(['proj-a']));
  setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const projectRow = (name) =>
      [...document.querySelectorAll('.agent-project-row')].find((row) =>
        row.textContent.includes(name),
      );
    const projectToggle = (name) => projectRow(name)?.querySelector('.agent-project-toggle');
    const visibleSessions = () =>
      document.querySelectorAll('.agent-project-sessions .agent-session-row').length;
    await wait(900);
    body.dataset.initialexpanded = String(
      projectToggle('proj-a')?.getAttribute('aria-expanded') === 'true' &&
        visibleSessions() === 2,
    );
    projectRow('proj-a')?.click();
    await wait(120);
    const singleClickCollapsed =
      projectToggle('proj-a')?.getAttribute('aria-expanded') === 'false' &&
      visibleSessions() === 1;
    body.dataset.singleclickcollapse = String(singleClickCollapsed);
    projectRow('proj-a')?.click();
    await wait(120);
    body.dataset.headerexpanded = String(
      singleClickCollapsed &&
        projectToggle('proj-a')?.getAttribute('aria-expanded') === 'true' &&
        visibleSessions() === 2,
    );
    projectToggle('proj-a')?.click();
    await wait(120);
    body.dataset.collapsed = String(
      projectToggle('proj-a')?.getAttribute('aria-expanded') === 'false',
    );
    document.querySelector('[data-agent-id="new_session"]')?.click();
    await wait(400);
    body.dataset.newsessionexpanded = String(
      projectToggle('proj-a')?.getAttribute('aria-expanded') === 'true' &&
        visibleSessions() === 3 &&
        !JSON.parse(localStorage.getItem('agent.collapsedProjects') || '[]').includes('proj-a'),
    );
  }, 1200);`,
  {
    initialexpanded: 'true',
    singleclickcollapse: 'true',
    collapsed: 'true',
    headerexpanded: 'true',
    newsessionexpanded: 'true',
  },
  5000,
);
console.log('ui-dom selected project session and new session expand project test passed');

const stateEmptyProjectSelected = {
  ...stateBase,
  running: false,
  project: 'proj-a',
  selected_project: 'proj-a',
  projects: [
    { name: 'proj-a', path: 'D:\\\\work\\\\proj-a', session_count: 1 },
    { name: 'proj-b', path: 'D:\\\\work\\\\proj-b', session_count: 0 },
  ],
  sessions: [
    {
      id: 'session-1',
      title: '新会话',
      archived: false,
      pinned: false,
      active: true,
      running: false,
      running_subagents: 0,
      subagent_count: 0,
      last_user_at: Date.now(),
      workspace: 'D:\\\\work\\\\proj-a',
      project: 'proj-a',
    },
  ],
  messages: [
    {
      role: 'user',
      content: '旧项目的消息',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};

await runCheck(
  browser,
  makeStub({ state: stateEmptyProjectSelected, sessionNew: true }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 2500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    const calls = (name) => (globalThis.__pluginArgs ?? []).filter((call) => call.name === name);
    const projectRow = (name) =>
      [...document.querySelectorAll('.agent-project-row')].find((row) =>
        row.textContent.includes(name),
      );
    const createButton = () => document.querySelector('.agent-create-session-button');
    const composerHidden = () =>
      getComputedStyle(document.querySelector('[data-agent-id="composer"]')).display === 'none';
    await wait(900);
    body.dataset.initialactive = String(
      document.querySelectorAll('.agent-session-row.active').length === 1 &&
        document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息'),
    );
    projectRow('proj-b')?.click();
    await waitFor(() => createButton());
    await wait(150);
    body.dataset.emptyselected = String(
      [...document.querySelectorAll('.agent-project-row.active')].some((row) =>
        row.textContent.includes('proj-b'),
      ) &&
        document.querySelectorAll('.agent-session-row.active').length === 0 &&
        !document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息') &&
        createButton()?.textContent === '创建会话' &&
        composerHidden() &&
        calls('project_select').at(-1)?.args?.name === 'proj-b',
    );
    const oldSessionRow = [...document.querySelectorAll('.agent-session-row')].find((row) =>
      row.textContent.includes('新会话'),
    );
    oldSessionRow?.click();
    await waitFor(
      () =>
        document.querySelectorAll('.agent-session-row.active').length === 1 &&
        !createButton() &&
        document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息'),
    );
    await wait(100);
    body.dataset.reselectsession = String(
      document.querySelectorAll('.agent-session-row.active').length === 1 &&
        !createButton() &&
        document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息') &&
        !composerHidden(),
    );
    projectRow('proj-b')?.click();
    await waitFor(() => createButton());
    createButton()?.click();
    await waitFor(() => calls('session_new').length > 0 && document.querySelectorAll('.agent-session-row').length === 2);
    await wait(300);
    body.dataset.createfromempty = String(
      calls('session_new').at(-1)?.args?.project === 'proj-b' &&
        !createButton() &&
        document.querySelectorAll('.agent-session-row.active').length === 1 &&
        [...document.querySelectorAll('.agent-session-row.active')].some((row) =>
          row.textContent.includes('新会话'),
        ),
    );
  }, 1200);`,
  {
    initialactive: 'true',
    emptyselected: 'true',
    reselectsession: 'true',
    createfromempty: 'true',
  },
  6500,
  '1280,800',
);
console.log('ui-dom empty project selection shows create session test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    await wait(900);
    const input = document.querySelector('.agent-composer-toolbar input[type="file"]');
    const files = new DataTransfer();
    files.items.add(new File([new Uint8Array([1, 2, 3, 4])], 'shot.png', { type: 'image/png' }));
    input.files = files.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
    await wait(500);
    const uploaded = globalThis.__uploadedBlobs ?? [];
    const call = (globalThis.__pluginArgs ?? []).find((item) => item.name === 'attachment_upload');
    body.dataset.blobupload = String(
      uploaded.length === 1 &&
        uploaded[0].name === 'shot.png' &&
        uploaded[0].size === 4 &&
        call?.args?.blob?.$blob === 'sha256:' + 'a'.repeat(64) &&
        !Object.prototype.hasOwnProperty.call(call?.args ?? {}, 'data_base64'),
    );
    body.dataset.blobchip = String(document.querySelectorAll('.agent-attachment-image').length === 1);
  }, 1000);`,
  { blobupload: 'true', blobchip: 'true' },
  4000,
  '1280,800',
);
console.log('ui-dom attachment upload streams host blob test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown, uploadError: 'HTTP 413 ' + 'X'.repeat(600) }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const trigger = async () => {
      const input = document.querySelector('.agent-composer-toolbar input[type="file"]');
      const files = new DataTransfer();
      files.items.add(new File(['x'], 'shot.png', { type: 'image/png' }));
      input.files = files.files;
      input.dispatchEvent(new Event('change', { bubbles: true }));
      await wait(350);
    };
    await wait(900);
    await trigger();
    const toast = document.querySelector('.agent-toast');
    const text = toast?.querySelector('.agent-toast-text');
    const close = toast?.querySelector('.agent-toast-close');
    const rect = toast?.getBoundingClientRect();
    body.dataset.uploadnotice = String(
      toast?.classList.contains('agent-toast-error') &&
        text?.textContent.includes('上传附件失败：HTTP 413') &&
        getComputedStyle(text).overflowWrap === 'anywhere' &&
        text.scrollWidth <= text.clientWidth + 1 &&
        Boolean(rect) &&
        rect.right <= window.innerWidth &&
        document.querySelectorAll('.agent-error').length === 0,
    );
    body.dataset.uploadclose = String(Boolean(close));
    close?.click();
    await wait(80);
    body.dataset.uploadclosed = String(!document.querySelector('.agent-toast'));
    await trigger();
    await wait(6200);
    body.dataset.uploadautogone = String(!document.querySelector('.agent-toast'));
  }, 1000);`,
  { uploadnotice: 'true', uploadclose: 'true', uploadclosed: 'true', uploadautogone: 'true' },
  9500,
  '1280,800',
);
console.log('ui-dom upload failure notice wraps and dismisses test passed');

await runCheck(
  browser,
  makeStub({ state: stateMarkdown }),
  `setTimeout(async () => {
    const body = document.body;
    await new Promise((resolve) => setTimeout(resolve, 900));
    const long = 'X'.repeat(400);
    const handler = globalThis.__agentHandlers?.[0];
    handler?.onMessage?.('notifications/message', {
      type: 'agent_event',
      session_id: 'session-1',
      event: { type: 'error', message: long },
    });
    await new Promise((resolve) => setTimeout(resolve, 150));
    const node = document.querySelector('.agent-error');
    const rect = node?.getBoundingClientRect();
    body.dataset.turnerrorwrap = String(
      Boolean(node) &&
        node.textContent.includes(long) &&
        getComputedStyle(node).overflowWrap === 'anywhere' &&
        node.scrollWidth <= node.clientWidth + 1 &&
        Boolean(rect) &&
        rect.right <= window.innerWidth,
    );
    body.dataset.turnerrortoast = String(!document.querySelector('.agent-toast'));
  }, 1000);`,
  { turnerrorwrap: 'true', turnerrortoast: 'true' },
  4000,
  '1280,800',
);
console.log('ui-dom long turn error stays inside border test passed');

const stateOpenEmptyProject = {
  ...stateBase,
  workspace: 'D:/work',
  running: false,
  selected_project: 'proj-a',
  project: 'proj-a',
  projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
  sessions: [
    {
      ...stateBase.sessions[0],
      running: false,
      running_subagents: 0,
    },
  ],
  messages: [
    {
      role: 'user',
      content: '旧项目的消息',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};
const openEmptyDirectories = {
  'D:/work': {
    path: 'D:/work',
    parent: 'D:/',
    entries: [{ name: 'empty', path: 'D:/work/empty' }],
    truncated: false,
  },
  'D:/work/empty': {
    path: 'D:/work/empty',
    parent: 'D:/work',
    entries: [],
    truncated: false,
  },
};
await runCheck(
  browser,
  makeStub({ state: stateOpenEmptyProject, directoryListings: openEmptyDirectories }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 1500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    await wait(700);
    document.querySelector('.agent-workspace-actions [title="打开项目"]')?.click();
    const picker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const entry = await waitFor(() =>
      picker?.querySelector('.agent-picker-entry[title="D:/work/empty"]'),
    );
    entry?.click();
    await waitFor(() => {
      const text = picker?.querySelector('.agent-picker-current')?.textContent ?? '';
      return text.includes('D:/work/empty');
    });
    const confirm = picker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => confirm && !confirm.disabled);
    confirm?.click();
    const createView = await waitFor(() => document.querySelector('.agent-create-session'));
    await wait(200);
    const openedReady = Boolean(
      createView?.textContent.includes('empty') &&
        !document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息') &&
        document.querySelectorAll('.agent-session-row.active').length === 0,
    );
    body.dataset.emptyopened = String(openedReady);
    const projectName = [...document.querySelectorAll('.agent-project-title')].find(
      (node) => node.textContent === 'empty',
    );
    projectName?.click();
    await wait(200);
    body.dataset.emptyclicked = String(
      Boolean(document.querySelector('.agent-create-session')) &&
        !document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息'),
    );
    body.dataset.emptycreated = String(
      openedReady &&
        Boolean(document.querySelector('.agent-create-session')) &&
        !document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息'),
    );
  }, 1200);`,
  { emptyopened: 'true', emptyclicked: 'true', emptycreated: 'true' },
  14000,
  '1280,800',
);
console.log('ui-dom open empty project shows create session test passed');

const stateOpenStaleProject = {
  ...stateBase,
  workspace: 'D:/work',
  running: false,
  selected_project: 'proj-a',
  project: 'proj-a',
  projects: [{ name: 'proj-a', path: 'D:/work/proj-a', session_count: 1 }],
  sessions: [
    {
      ...stateBase.sessions[0],
      running: false,
      running_subagents: 0,
    },
  ],
  messages: [
    {
      role: 'user',
      content: '旧项目的消息',
      tool_calls: [],
      tool_call_id: null,
      image_count: 0,
    },
  ],
};
const openStaleDirectories = {
  'D:/work': {
    path: 'D:/work',
    parent: 'D:/',
    entries: [{ name: 'stale', path: 'D:/work/stale' }],
    truncated: false,
  },
  'D:/work/stale': {
    path: 'D:/work/stale',
    parent: 'D:/work',
    entries: [],
    truncated: false,
  },
};
await runCheck(
  browser,
  makeStub({ state: stateOpenStaleProject, directoryListings: openStaleDirectories }),
  `setTimeout(async () => {
    const body = document.body;
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const waitFor = async (check, timeout = 1500) => {
      const started = Date.now();
      while (Date.now() - started < timeout) {
        const value = check();
        if (value) return value;
        await wait(60);
      }
      return null;
    };
    await wait(700);
    document.querySelector('.agent-workspace-actions [title="打开项目"]')?.click();
    const picker = await waitFor(() => document.querySelector('.agent-picker-backdrop'));
    const entry = await waitFor(() =>
      picker?.querySelector('.agent-picker-entry[title="D:/work/stale"]'),
    );
    entry?.click();
    await waitFor(() => {
      const text = picker?.querySelector('.agent-picker-current')?.textContent ?? '';
      return text.includes('D:/work/stale');
    });
    const confirm = picker?.querySelector('.agent-picker-actions .agent-picker-button.primary');
    await waitFor(() => confirm && !confirm.disabled);
    confirm?.click();
    const createView = await waitFor(() => document.querySelector('.agent-create-session'));
    await wait(200);
    body.dataset.stalecreated = String(
      createView?.textContent.includes('stale') &&
        !document.querySelector('[data-agent-id="messages"]')?.textContent.includes('旧项目的消息'),
    );
  }, 1200);`,
  { stalecreated: 'true' },
  25000,
  '1280,800',
);
console.log('ui-dom opened project response renders create session test passed');

await runCheck(
  browser,
  makeStub({ state: stateBase }),
  `setTimeout(() => {
    const body = document.body;
    const rules = [];
    for (const sheet of document.styleSheets) {
      let list;
      try {
        list = sheet.cssRules;
      } catch {
        continue;
      }
      for (const rule of list) {
        if (rule.selectorText) rules.push(rule);
      }
    }
    const bySelector = (selector, exact = true) =>
      rules.filter((rule) =>
        exact ? rule.selectorText === selector : rule.selectorText.includes(selector),
      );
    const bar = bySelector('::-webkit-scrollbar')[0];
    const thumb = bySelector('::-webkit-scrollbar-thumb')[0];
    const button = bySelector('::-webkit-scrollbar-button')[0];
    const darkThumb = bySelector('html[data-theme="dark"] ::-webkit-scrollbar-thumb')[0];
    const legacyWidth = rules.some(
      (rule) => rule.selectorText.includes('messages_scroll') && rule.style.width === '8px',
    );
    const globalThumbSelectors = new Set([
      '::-webkit-scrollbar-thumb',
      '::-webkit-scrollbar-thumb:hover',
      'html[data-theme="dark"] ::-webkit-scrollbar-thumb',
      'html[data-theme="dark"] ::-webkit-scrollbar-thumb:hover',
    ]);
    const perElementThumb = rules.some(
      (rule) =>
        rule.selectorText.includes('::-webkit-scrollbar-thumb') &&
        !globalThumbSelectors.has(rule.selectorText),
    );
    const alpha = (value) => {
      const match = /^rgba\\([^,]+,[^,]+,[^,]+,\\s*([\\d.]+)\\)$/.exec(value ?? '');
      return match ? Number(match[1]) : 1;
    };
    const thumbAlpha = alpha(thumb?.style.backgroundColor);
    const darkThumbAlpha = alpha(darkThumb?.style.backgroundColor);
    body.dataset.globalscrollbar = String(
      bar?.style.width === '6px' &&
        bar?.style.height === '6px' &&
        thumbAlpha > 0 &&
        thumbAlpha < 1 &&
        darkThumbAlpha > 0 &&
        darkThumbAlpha < 1 &&
        button?.style.display === 'none' &&
        !legacyWidth &&
        !perElementThumb,
    );
  }, 900);`,
  { globalscrollbar: 'true' },
);
console.log('ui-dom global scrollbar style test passed');
