import { pluginUI } from './plugin-ui.mjs';
import { renderMarkdown } from './agent-markdown.js';
import { enhanceContent, enhanceTurn } from './agent-content.js';
import { createExtensionClient } from './agent-extensions-client.js';
import { createExtensionHostContext } from './agent-extensions-context.js';
import { createExtensionModuleRuntime } from './agent-extension-runtime.js';
import { createInteractionSystem } from './agent-interactions.js';
import { createPanelHost } from './agent-panel-host.js';
import { renderExtensionSettings } from './agent-settings-extensions.js';
import { createModelSelector } from './agent-model-selector.js';
import { createProjectController } from './agent-projects.js';
import {
  applySessionState,
  handleSessionPushEvent,
  subagentStatusLabel,
  subagentStatusTone,
} from './agent-session-state.js';
import { appendToolOutputSection, hydrateLiveToolOutput } from './agent-tool-output.js';

const ui = pluginUI();
const extensionClient = createExtensionClient((name, args, options) =>
  ui.invoke(name, args, options),
);
const extensionHost = createExtensionHostContext();
const interactionSystem = createInteractionSystem();
const extensionRuntime = createExtensionModuleRuntime({
  ui,
  extensionClient,
  extensionHost,
  interactions: interactionSystem.forExtensions(),
});
const panelHost = createPanelHost({
  extensionClient,
  extensionHost,
  ui,
  getRegions: () => ensurePanelRegions(),
  renderIcon: (name, size = 14) =>
    iconSvg(ICON_PATHS[name] ? name : 'layers', size),
  actions: {
    insertPrompt: (text, options) => panelInsertPromptWithFiles(text, options),
    newSession: (text, title, attachments) => panelNewSession(text, title, attachments),
    openFile: (path, options) => openFilePath(path, options),
    revealPath: (path, options) => revealFilePath(path, options),
    notify: (message, level) => showToast(message, level === 'error' ? 6000 : 4000),
  },
});
interactionSystem.store.subscribe(() => updateSendButton());
const byId = (id) => document.querySelector(`[data-agent-id="${id}"]`);
const promptInput = () => byId('prompt_input')?.querySelector('textarea');

if (typeof document !== 'undefined') {
  const closePanelForComposer = (event) => {
    const target = event?.target;
    if (!panelHost.activeId) return;
    if (!(target instanceof Element)) return;
    if (
      !target.matches('textarea, input, [contenteditable="true"]') ||
      !target.closest('[data-agent-id="prompt_input"]')
    ) {
      return;
    }
    panelHost.close('composer-focus');
  };
  document.addEventListener('focusin', closePanelForComposer);
  document.addEventListener('pointerdown', closePanelForComposer, true);
}
const sessionList = () => byId('session_list');
const messagesEl = () => byId('messages');

const UNREAD_DONE_KEY = 'agent.unreadDoneSessions';
const UNREAD_INTERRUPTED_KEY = 'agent.unreadInterruptedSessions';
const UNREAD_FAILED_KEY = 'agent.unreadFailedSessions';
const SESSION_GROUP_LIMIT = 5;

const view = {
  sessionId: null,
  running: false,
  turnStartedAt: null,
  runningStatus: null,
  workspace: '',
  model: '',
  baseUrl: '',
  apiKeySource: 'missing',
  usage: null,
  contextTokens: 0,
  contextWindow: 0,
  compactionThreshold: 0,

  mobileUi: null,
  mobileMoreMenu: null,
  mobileSidebarOpen: false,
  mobileComposerOpen: false,
  revealSupported: false,
  sessions: [],
  projects: [],
  project: null,
  selectedProject: null,
  showArchived: false,
  stream: null,
  collapsedProjects: new Set(loadCollapsedProjects()),
  expandedProjects: new Set(loadExpandedProjects()),
  unreadDoneSessions: new Set(loadUnreadDoneSessions()),
  unreadInterruptedSessions: new Set(loadUnreadInterruptedSessions()),
  unreadFailedSessions: new Set(loadUnreadFailedSessions()),
  sessionRunningStates: new Map(),
  liveToolCards: new Map(),
  childTabs: [],
  fileTabs: [],
  fileScroll: new Map(),
  tabScroll: new Map(),
  activeTab: 'main',
  mainMessages: [],
  childMessages: new Map(),
  childMessageVersions: new Map(),
  childPaintedId: null,
  childTitles: new Map(),
  userTimes: [],
  lastUserAt: null,
  userPrompts: [],
  userAttachments: [],
  pendingAttachments: [],
  inputDrafts: new Map(),
  sessionAutoApprove: null,
  defaultAutoApprove: false,
  agentMode: 'workspace_write',
  composerUi: null,
  modeMenu: null,
  presetMenu: null,
  presetsCache: null,
  activePreset: 'standard',
  imagePreviews: new Map(),
  imagePreviewErrors: new Map(),
  imageObjectUrls: [],
  imageLightbox: null,
  sessionQuery: '',
  sessionSearchResults: null,
  sessionSearchTimer: null,
  searchOpen: false,
  childUserTimes: new Map(),
  childLastUserAt: new Map(),
  quoteButton: null,
  quoteText: '',
  version: '',
  mainMessagesOffset: 0,
  mainMessagesTotal: 0,
  mainUserTurnsBefore: 0,
  turnStats: [],
  historyLoading: false,
  historyGeneration: 0,
  virtualList: null,
  followBottom: true,
  scrollBottomButton: null,
  toast: null,
  toastTimer: null,
  lastTurnError: null,
  pendingApprovals: [],
  suggestionGroup: null,
  suggestionsEnabled: true,
  preferencesLoaded: false,
  dismissedSuggestionCalls: new Map(),
  queuedPrompts: [],
  queueCounter: 0,
  cancelling: false,
  stopRequested: false,
  sessionMenu: null,
  atMenu: null,
  atMenuCleanup: null,
  atMenuFiles: [],
  atMenuIndex: 0,
  atMenuToken: null,
  atMenuTimer: null,
  atMenuRequest: 0,
  compactions: [],
  contextMaintenance: [],
  contextSavings: null,
  slashData: null,
  slashMenu: null,
  slashItems: [],
  slashToken: null,
  slashIndex: 0,
  slashVisible: false,
  subagents: { children: [], pending: [] },
  subagentCleanupBusy: false,
  tasks: [],
  jobs: [],
  liveSubagents: new Map(),
  headerUi: null,
  chatTabs: null,
  turnRail: {
    turns: [],
    hasMore: false,
    loading: false,
    busyTurn: null,
    activeTurn: null,
    previewTurn: null,
    pointerInside: false,
    extended: false,
    generation: 0,
    sessionId: null,
  },
};
Object.assign(view, { modelSelection: null, modelCatalog: null, modelCatalogLoading: false });

const modelSelector = createModelSelector({ view, ui, showError, onCatalogLoaded: () => renderComposerToolbar() });
const projectController = createProjectController({
  ui,
  view,
  panelHost,
  openDialog: openAgentDialog,
  showError,
  refresh,
  renderSessions,
  renderSelectedProjectContent,
  reloadSettings: async () => {
    if (settingsDom && !settingsDom.overlay.hidden) await loadSettingsData();
  },
  settingsHeader,
  settingsActionButton,
  renderIcon: (name, size = 14) => iconSvg(name, size),
});

function setText(id, text) {
  const el = byId(id);
  if (!el) return;
  el.textContent = text ?? '';
}

function escapeText(value) {
  return value == null ? '' : String(value);
}

function formatSessionTime(value) {
  const ms = Number(value);
  if (!Number.isFinite(ms) || ms <= 0) return '—';
  const date = new Date(ms);
  const now = new Date();
  const pad = (number) => String(number).padStart(2, '0');
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) return `今天 ${time}`;
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const sameYesterday =
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate();
  if (sameYesterday) return `昨天 ${time}`;
  const day = `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${time}`;
  return date.getFullYear() === now.getFullYear()
    ? day
    : `${date.getFullYear()}-${day}`;
}

const ICON_PATHS = {
  sidebar: 'M4 4h16v16H4zM9 4v16',
  settings: 'M12 15.5A3.5 3.5 0 1 0 12 8.5a3.5 3.5 0 0 0 0 7ZM19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1 1.55V21a2 2 0 1 1-4 0v-.09a1.7 1.7 0 0 0-1.11-1.55 1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.7 1.7 0 0 0 .34-1.87 1.7 1.7 0 0 0-1.55-1H3a2 2 0 1 1 0-4h.09a1.7 1.7 0 0 0 1.55-1.11 1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.7 1.7 0 0 0 1.87.34h.08A1.7 1.7 0 0 0 10 3.09V3a2 2 0 1 1 4 0v.09a1.7 1.7 0 0 0 1 1.55 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.7 1.7 0 0 0-.34 1.87v.08A1.7 1.7 0 0 0 20.91 10H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1Z',
  plus: 'M12 5v14M5 12h14',
  close: 'M6 6l12 12M18 6L6 18',
  edit: 'M4 20h4l10-10-4-4L4 16v4ZM13.5 6.5l4 4',
  trash: 'M4 7h16M9 7V4h6v3M7 7l1 13h8l1-13M10 11v6M14 11v6',
  archive: 'M4 5h16v4H4zM6 9v10h12V9M10 13h4',
  check: 'M20 6L9 17l-5-5',
  users: 'M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8ZM22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75',
  layers: 'M12 2l9 5-9 5-9-5 9-5ZM3 12l9 5 9-5M3 17l9 5 9-5',
  taskList: 'M3 6l2 2 3-4M11 6h9M3 12l2 2 3-4M11 12h9M3 18l2 2 3-4M11 18h7',
  'icons/deck.svg': 'M3 6l2 2 3-4M11 6h9M3 12l2 2 3-4M11 12h9M3 18l2 2 3-4M11 18h7',
  map: 'M3 6l6-3 6 3 6-3v15l-6 3-6-3-6 3V6ZM9 3v15M15 6v15',
  folder: 'M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6Z',
  folderOpen: 'M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v2H3V6ZM3 10h18l-2 9H5l-2-9Z',
  folderPlus: 'M3 6a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6ZM12 11v5M9.5 13.5h5',
  refresh: 'M20 11a8 8 0 1 0 2 5M20 4v7h-7',
  stop: 'M6 6h12v12H6z',
  compact: 'M4 9h16M4 15h16M9 4l3 5 3-5M9 20l3-5 3 5',
  send: 'M22 2L11 13M22 2l-7 20-4-9-9-4 20-7Z',
  steer: 'M13 2L4 14h7l-1 8 9-12h-7l1-8Z',
  download: 'M12 3v12M7 10l5 5 5-5M4 20h16',
  locate: 'M14 3h7v7M10 21H3v-7M21 3l-9 9M3 21l9-9',
  copy: 'M9 9h11v11H9zM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1',
  more: 'M12 5h.01M12 12h.01M12 19h.01',
  file: 'M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8l-6-6ZM14 2v6h6',
  chevronDown: 'M6 9l6 6 6-6',
  chevronRight: 'M9 6l6 6-6 6',
  upload: 'M12 21V9M7 14l5-5 5 5M4 4h16',
  play: 'M8 5l11 7-11 7V5Z',
  quote: 'M9 11H5V7h4v4Zm10 0h-4V7h4v4ZM5 11c0 4 2 6 5 7M15 11c0 4 2 6 5 7',
  sparkles: 'M12 3l1.8 4.2L18 9l-4.2 1.8L12 15l-1.8-4.2L6 9l4.2-1.8L12 3ZM19 14l.9 2.1L22 17l-2.1.9L19 20l-.9-2.1L16 17l2.1-.9L19 14Z',
  paperclip: 'M21.44 11.05l-9.19 9.19a5 5 0 0 1-7.07-7.07l9.19-9.19a3 3 0 0 1 4.24 4.24l-9.2 9.19a1 1 0 0 1-1.41-1.41l8.48-8.48',
  shield: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z',
  unlock: 'M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2ZM7 11V7a5 5 0 0 1 9.9-1',
  eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z',
  search: 'M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16ZM21 21l-4.35-4.35',
  target: 'M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z',
  alert: 'M12 3 2 21h20L12 3ZM12 9v5M12 17h.01',
  note: 'M4 4h16v16H4zM8 8h8M8 12h8M8 16h5',
  handoff: 'M5 12h14M13 6l6 6-6 6',
  loader: 'M12 2v4M12 18v4M4.93 4.93l2.83 2.83M16.24 16.24l2.83 2.83M2 12h4M18 12h4M4.93 19.07l2.83-2.83M7.76 7.76l2.83 2.83',
  clock: 'M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 7v5l3 2',
  pin: 'M9 3h6l1 6 3 3H5l3-3 1-6ZM12 12v9',
  mapPin: 'M20 10c0 6-8 12-8 12S4 16 4 10a8 8 0 1 1 16 0ZM12 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z',
  fork: 'M6 3v12a3 3 0 0 0 3 3h6M18 3v6M4 3a2 2 0 1 0 4 0 2 2 0 0 0-4 0ZM16 3a2 2 0 1 0 4 0 2 2 0 0 0-4 0ZM10 18a2 2 0 1 0 4 0 2 2 0 0 0-4 0Z',
  undo: 'M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3',
  top: 'M12 19V5M5 12l7-7 7 7',
  tool: 'M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.4 2.4-2.1-2.1 2.5-3.3Z',
  sun: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM12 2v2M12 20v2M4 12H2M22 12h-2M5.64 5.64L4.22 4.22M19.78 19.78l-1.42-1.42M18.36 5.64l1.42-1.42M4.22 19.78l1.42-1.42',
  moon: 'M20.5 14.5A8.5 8.5 0 1 1 9.5 3.5a6.8 6.8 0 0 0 11 11Z',
};

function iconSvg(name, size = 14) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('d', ICON_PATHS[name] ?? ICON_PATHS.file);
  svg.append(path);
  return svg;
}

function setIconButton(button, icon, title) {
  button.type = 'button';
  button.className = `${button.className || ''} agent-icon-button`.trim();
  button.replaceChildren(iconSvg(icon));
  button.title = title;
  button.setAttribute('aria-label', title);
  return button;
}

function openAgentDialog({
  title,
  message = '',
  input = false,
  defaultValue = '',
  placeholder = '',
  checkboxLabel = '',
  checkboxDefault = false,
  confirmIcon = 'check',
  confirmTitle = '确认',
  danger = false,
}) {
  return new Promise((resolve) => {
    const overlay = document.createElement('div');
    overlay.className = 'agent-dialog-overlay';
    const card = document.createElement('div');
    card.className = `agent-dialog${danger ? ' danger' : ''}`;
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    const header = document.createElement('div');
    header.className = 'agent-dialog-header';
    const heading = document.createElement('div');
    heading.className = 'agent-dialog-title';
    heading.textContent = title;
    const close = setIconButton(document.createElement('button'), 'close', '关闭');
    close.classList.add('agent-dialog-close');
    header.append(heading, close);
    const body = document.createElement('div');
    body.className = 'agent-dialog-body';
    if (message) {
      const text = document.createElement('div');
      text.className = 'agent-dialog-message';
      text.textContent = message;
      body.append(text);
    }
    let field = null;
    if (input) {
      field = document.createElement('input');
      field.type = 'text';
      field.className = 'agent-dialog-input';
      field.value = defaultValue;
      field.placeholder = placeholder;
      body.append(field);
    }
    let checkbox = null;
    if (checkboxLabel) {
      const label = document.createElement('label');
      label.className = 'agent-dialog-checkbox';
      checkbox = document.createElement('input');
      checkbox.type = 'checkbox';
      checkbox.checked = Boolean(checkboxDefault);
      label.append(checkbox, document.createTextNode(checkboxLabel));
      body.append(label);
    }
    const footer = document.createElement('div');
    footer.className = 'agent-dialog-actions';
    const cancel = setIconButton(document.createElement('button'), 'close', '取消');
    cancel.classList.add('agent-dialog-cancel');
    const confirm = setIconButton(document.createElement('button'), confirmIcon, confirmTitle);
    confirm.classList.add('agent-dialog-confirm');
    footer.append(cancel, confirm);
    card.append(header, body, footer);
    overlay.append(card);
    document.body.append(overlay);
    const finish = (confirmed) => {
      document.removeEventListener('keydown', onKey);
      overlay.remove();
      resolve({
        confirmed,
        value: field ? field.value : '',
        checked: Boolean(checkbox?.checked),
      });
    };
    const onKey = (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        finish(false);
      } else if (event.key === 'Enter' && input && document.activeElement === field) {
        event.preventDefault();
        finish(true);
      }
    };
    document.addEventListener('keydown', onKey);
    overlay.addEventListener('click', (event) => {
      if (event.target === overlay) finish(false);
    });
    close.addEventListener('click', () => finish(false));
    cancel.addEventListener('click', () => finish(false));
    confirm.addEventListener('click', () => finish(true));
    (field || confirm).focus();
  });
}

const SCROLL_BOTTOM_THRESHOLD = 24;

function isNearScrollBottom(scroller = byId('messages_scroll')) {
  if (!scroller) return true;
  return (
    scroller.scrollTop + scroller.clientHeight >=
    scroller.scrollHeight - SCROLL_BOTTOM_THRESHOLD
  );
}

function ensureScrollBottomButton() {
  if (view.scrollBottomButton?.isConnected) return view.scrollBottomButton;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'agent-scroll-bottom';
  button.title = '回到底部';
  button.setAttribute('aria-label', '回到底部');
  button.hidden = true;
  button.append(iconSvg('chevronDown', 14));
  button.addEventListener('click', () => scrollToBottom());
  document.body.append(button);
  view.scrollBottomButton = button;
  return button;
}

function positionScrollBottomButton() {
  const button = view.scrollBottomButton;
  const scroller = byId('messages_scroll');
  if (!button || button.hidden || !scroller) return;
  const rect = scroller.getBoundingClientRect();
  if (isMobileLayout()) {
    const width = button.offsetWidth || 32;
    const height = button.offsetHeight || 32;
    button.style.left = `${Math.max(8, rect.right - width - 12)}px`;
    button.style.right = 'auto';
    button.style.top = `${Math.max(rect.top + 8, rect.bottom - height - 12)}px`;
    button.style.bottom = 'auto';
    button.style.transform = 'none';
    return;
  }
  const width = button.offsetWidth || 30;
  const height = button.offsetHeight || 30;
  const capsule = document.querySelector('.agent-panel-entries-composer');
  const capsuleRect =
    capsule && !capsule.hidden && capsule.getClientRects().length
      ? capsule.getBoundingClientRect()
      : null;
  if (capsuleRect) {
    const parentRect = capsule.parentElement?.getBoundingClientRect() ?? capsuleRect;
    button.style.left = `${Math.max(rect.left + 8, parentRect.right - width - 8)}px`;
    button.style.right = 'auto';
    button.style.top = `${capsuleRect.top + (capsuleRect.height - height) / 2}px`;
    button.style.bottom = 'auto';
    button.style.transform = 'none';
    return;
  }
  button.style.left = `${Math.max(rect.left + 8, rect.right - width - 64)}px`;
  button.style.right = 'auto';
  button.style.top = `${Math.max(rect.top + 8, rect.bottom - height - 12)}px`;
  button.style.bottom = 'auto';
  button.style.transform = 'none';
}

function updateScrollBottomButton() {
  const button = ensureScrollBottomButton();
  const scroller = byId('messages_scroll');
  if (!button) return;
  const visible = Boolean(
    scroller &&
      !activeFileTab() &&
      scroller.scrollHeight > scroller.clientHeight + 1 &&
      !isNearScrollBottom(scroller),
  );
  button.hidden = !visible;
  if (visible) positionScrollBottomButton();
}

function scrollToBottom() {
  const scroller = byId('messages_scroll');
  if (!scroller) return;
  view.followBottom = true;
  const vl = view.virtualList;
  if (vl) {
    vl.stickToBottom = true;
    if (vl.blocks.length > 0) {
      const last = vl.blocks.length - 1;
      if (!vl.mounted.has(last)) mountVirtualBlock(vl, last);
      updateVirtualPositions(vl);
    }
  }
  scroller.scrollTop = scroller.scrollHeight;
  updateScrollBottomButton();
}

function followBottom() {
  if (!view.followBottom) {
    updateScrollBottomButton();
    return;
  }
  scrollToBottom();
}

function appendErrorNode(container, message) {
  const node = document.createElement('div');
  node.className = 'agent-error';
  node.textContent = String(message ?? '');
  container.append(node);
}

function appendTurnError(message) {
  const container = transientContainer();
  if (!container) return;
  const text = String(message ?? '');
  const duplicate = [...container.querySelectorAll('.agent-error')].some(
    (node) => node.textContent === text,
  );
  if (!duplicate) {
    appendErrorNode(container, text);
  }
  followBottom();
}

function showError(message) {
  showToast(String(message ?? ''), 6000, { tone: 'error' });
}

function ensurePanelRegions() {
  const regions = { topbar: null, sidebar: null, drawer: null, composer: null };
  const header = ensureHeaderControls();
  if (header?.root) {
    let node = header.root.querySelector('.agent-panel-entries-topbar');
    if (!node) {
      node = document.createElement('div');
      node.className = 'agent-panel-entries agent-panel-entries-topbar';
      header.root.prepend(node);
    }
    regions.topbar = node;
  }
  const footer = byId('sidebar_footer');
  if (footer) {
    let node = footer.querySelector('.agent-panel-entries-sidebar');
    if (!node) {
      node = document.createElement('div');
      node.className = 'agent-panel-entries agent-panel-entries-sidebar';
      footer.append(node);
    }
    regions.sidebar = node;
  }
  let drawer = document.querySelector('.agent-panel-drawer');
  if (!drawer) {
    drawer = document.createElement('div');
    drawer.className = 'agent-panel-drawer';
    document.body.append(drawer);
  }
  regions.drawer = drawer;
  const composer = byId('composer');
  if (composer) {
    let node = composer.querySelector('.agent-panel-entries-composer');
    if (!node) {
      node = document.createElement('div');
      node.className = 'agent-panel-entries agent-panel-entries-composer';
      const box = composer.querySelector('.agent-composer-box');
      if (box) composer.insertBefore(node, box);
      else composer.prepend(node);
    }
    regions.composer = node;
  }
  return regions;
}

async function panelInsertPromptWithFiles(
  text,
  { send = false, attachments = [] } = {},
) {
  if (Array.isArray(attachments) && attachments.length > 0) {
    await uploadFiles(attachments);
  }
  return panelInsertPrompt(text, { send });
}

function panelInsertPrompt(text, { send = false } = {}) {
  const input = promptInput();
  if (!input || view.activeTab !== 'main') {
    showToast('当前不在主会话输入区，无法填入提示词', 4000);
    return false;
  }
  input.value = text;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  autoSize(input);
  updateSendButton();
  if (send) {
    if (view.running) {
      showToast('Agent 正在运行，提示词已填入输入框，可排队发送', 4000);
      return true;
    }
    input.value = '';
    autoSize(input);
    updateSendButton();
    sendPrompt(text);
  }
  return true;
}

function showToast(message, duration = 4000, { tone = '' } = {}) {
  if (view.toast?.isConnected) view.toast.remove();
  if (view.toastTimer) window.clearTimeout(view.toastTimer);
  const toast = document.createElement('div');
  toast.className = `agent-toast${tone ? ` agent-toast-${tone}` : ''}`;
  toast.setAttribute('role', tone === 'error' ? 'alert' : 'status');
  toast.title = message;
  const text = document.createElement('span');
  text.className = 'agent-toast-text';
  text.textContent = message;
  const close = setIconButton(document.createElement('button'), 'close', '关闭提示');
  close.classList.add('agent-toast-close');
  const dismiss = () => {
    if (view.toastTimer) {
      window.clearTimeout(view.toastTimer);
      view.toastTimer = null;
    }
    if (view.toast === toast) view.toast = null;
    toast.remove();
  };
  close.addEventListener('click', dismiss);
  toast.append(text, close);
  document.body.append(toast);
  view.toast = toast;
  view.toastTimer = window.setTimeout(() => {
    if (view.toast === toast) {
      view.toast = null;
      view.toastTimer = null;
    }
    toast.remove();
  }, duration);
}

function showTurnError(message) {
  view.lastTurnError = message;
  if (view.activeTab === 'main') appendTurnError(message);
}

function parseCommand(content) {
  const text = String(content ?? '');
  const match = text.match(/^\s*\/(skill:)?([A-Za-z0-9][A-Za-z0-9_-]*)([\s\S]*)$/);
  if (!match) return null;
  const name = match[2];
  const isSkill = !(match[1] === undefined && (name === 'clear' || name === 'compact'));
  return {
    token: `/${match[1] ?? ''}${name}`,
    rest: match[3] ?? '',
    name,
    isSkill,
  };
}

function loadCollapsedProjects() {
  try {
    const raw = window.localStorage.getItem('agent.collapsedProjects');
    const value = raw ? JSON.parse(raw) : [];
    return Array.isArray(value) ? value.filter((item) => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

function loadExpandedProjects() {
  try {
    const raw = window.localStorage.getItem('agent.expandedProjects');
    const value = raw ? JSON.parse(raw) : [];
    return Array.isArray(value) ? value.filter((item) => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

function saveExpandedProjects() {
  try {
    window.localStorage.setItem(
      'agent.expandedProjects',
      JSON.stringify([...view.expandedProjects]),
    );
  } catch {
    // 存储不可用时仅保留当前页面内展开状态。
  }
}

function saveCollapsedProjects() {
  try {
    window.localStorage.setItem(
      'agent.collapsedProjects',
      JSON.stringify([...view.collapsedProjects]),
    );
  } catch {
    // 存储不可用时只保留当前会话内折叠状态。
  }
}

function revealProjectSession(projectName, sessionId) {
  if (!projectName) return false;
  let changed = view.collapsedProjects.delete(projectName);
  const sessions = view.sessions.filter(
    (session) =>
      session.project === projectName && (view.showArchived || !session.archived),
  );
  const index = sessions.findIndex(
    (session) => String(session.id) === String(sessionId),
  );
  if (index >= SESSION_GROUP_LIMIT && !view.expandedProjects.has(projectName)) {
    view.expandedProjects.add(projectName);
    saveExpandedProjects();
    changed = true;
  }
  if (changed) saveCollapsedProjects();
  return changed;
}

function revealSelectedProjectSession() {
  if (!view.sessionId || !view.selectedProject) return false;
  const active = view.sessions.find(
    (session) => String(session.id) === String(view.sessionId),
  );
  if (!active || active.project !== view.selectedProject) return false;
  return revealProjectSession(view.selectedProject, view.sessionId);
}

function loadUnreadSessionSet(key) {
  try {
    const raw = window.localStorage.getItem(key);
    const value = raw ? JSON.parse(raw) : [];
    return Array.isArray(value) ? value.map(String) : [];
  } catch {
    return [];
  }
}

function loadUnreadDoneSessions() {
  return loadUnreadSessionSet(UNREAD_DONE_KEY);
}

function loadUnreadInterruptedSessions() {
  return loadUnreadSessionSet(UNREAD_INTERRUPTED_KEY);
}

function loadUnreadFailedSessions() {
  return loadUnreadSessionSet(UNREAD_FAILED_KEY);
}

function saveUnreadSessionSets() {
  try {
    window.localStorage.setItem(
      UNREAD_DONE_KEY,
      JSON.stringify([...view.unreadDoneSessions]),
    );
    window.localStorage.setItem(
      UNREAD_INTERRUPTED_KEY,
      JSON.stringify([...view.unreadInterruptedSessions]),
    );
    window.localStorage.setItem(
      UNREAD_FAILED_KEY,
      JSON.stringify([...view.unreadFailedSessions]),
    );
  } catch {
    // 存储不可用时仅保留当前页面内的结束标记。
  }
}

function clearUnreadDone(sessionId) {
  if (!sessionId) return;
  const key = String(sessionId);
  const removed =
    view.unreadDoneSessions.delete(key) ||
    view.unreadInterruptedSessions.delete(key) ||
    view.unreadFailedSessions.delete(key);
  if (removed) {
    saveUnreadSessionSets();
    renderSessions();
  }
}

function markSessionStatus(sessionId, status = 'done') {
  if (!sessionId) return;
  const key = String(sessionId);
  view.unreadDoneSessions.delete(key);
  view.unreadInterruptedSessions.delete(key);
  view.unreadFailedSessions.delete(key);
  if (status === 'interrupted') view.unreadInterruptedSessions.add(key);
  else if (status === 'failed') view.unreadFailedSessions.add(key);
  else view.unreadDoneSessions.add(key);
  saveUnreadSessionSets();
  renderSessions();
}

function observeSessionStates(sessions) {
  const current = view.sessionId ? String(view.sessionId) : null;
  const alive = new Set();
  for (const session of sessions ?? []) {
    const id = String(session.id);
    alive.add(id);
    const running =
      Boolean(session.running) || Number(session.running_subagents ?? 0) > 0;
    const previous = view.sessionRunningStates.get(id);
    if (previous === true && !running && id !== current) {
      // 被中止/失败的会话已在事件里标记，不能再被 running→false 覆盖成“完成”绿点。
      if (
        !view.unreadInterruptedSessions.has(id) &&
        !view.unreadFailedSessions.has(id)
      ) {
        view.unreadDoneSessions.add(id);
      }
    }
    if (running) {
      view.unreadDoneSessions.delete(id);
      view.unreadInterruptedSessions.delete(id);
      view.unreadFailedSessions.delete(id);
    }
    if (id === current) {
      // 当前会话的被中止/失败状态保留到用户真正切走再回来查看；
      // 否则中止后立刻刷新会话列表会把黄点误清掉，切走时又落成绿点。
      view.unreadDoneSessions.delete(id);
    }
    view.sessionRunningStates.set(id, running);
  }
  for (const set of [
    view.unreadDoneSessions,
    view.unreadInterruptedSessions,
    view.unreadFailedSessions,
  ]) {
    for (const id of [...set]) {
      if (!alive.has(id)) set.delete(id);
    }
  }
  view.sessionRunningStates = new Map(
    [...view.sessionRunningStates].filter(([id]) => alive.has(id)),
  );
  saveUnreadSessionSets();
}

function positionHeaderPopover() {
  const ui = view.headerUi;
  if (!ui || !ui.open) return;
  const button = ui.open === 'subagents' ? ui.subButton : ui.taskButton;
  const rect = button.getBoundingClientRect();
  const top = `${Math.min(rect.bottom + 8, Math.max(8, window.innerHeight - 120))}px`;
  if (isMobileLayout()) {
    const mainRect = byId('main')?.getBoundingClientRect();
    const panelLeft = mainRect && mainRect.width > 0 ? mainRect.left : 0;
    const panelWidth =
      mainRect && mainRect.width > 0 ? mainRect.width : window.innerWidth;
    const width = Math.max(240, Math.min(420, panelWidth - 24));
    ui.popover.style.width = `${width}px`;
    ui.popover.style.left = `${panelLeft + (panelWidth - width) / 2}px`;
    ui.popover.style.right = 'auto';
    ui.popover.style.transform = 'none';
    ui.popover.style.top = top;
    return;
  }
  ui.popover.style.width = '';
  ui.popover.style.left = '';
  ui.popover.style.transform = '';
  ui.popover.style.top = top;
  ui.popover.style.right = `${Math.max(12, window.innerWidth - rect.right)}px`;
}

function closeHeaderPopover() {
  const ui = view.headerUi;
  if (!ui) return;
  ui.open = null;
  ui.popover.hidden = true;
  ui.popover.replaceChildren();
}

function pendingSubagentKeys() {
  const ids = new Set();
  const prompts = new Set();
  const titles = new Set();
  for (const item of view.subagents?.pending ?? []) {
    const id = item?.session_id || item?.id;
    if (id) ids.add(String(id));
    if (item?.prompt) prompts.add(item.prompt);
    const title = item?.title || item?.label || item?.name;
    if (title) titles.add(title);
  }
  return { ids, prompts, titles };
}

// 只纳入已结束的子会话；运行中/pending 的子会话即使出现在 children 里也排除。
function endedSubagentChildren() {
  const { ids, prompts, titles } = pendingSubagentKeys();
  return (view.subagents?.children ?? []).filter((child) => {
    if (!child?.id) return false;
    if (child.status && !['done', 'interrupted', 'failed'].includes(child.status)) return false;
    if (ids.has(String(child.id))) return false;
    if (child.prompt && prompts.has(child.prompt)) return false;
    if (child.title && titles.has(child.title)) return false;
    return true;
  });
}

// 正在重跑的任务只显示运行中的那一条，旧重试的已结束/已中断记录不并列展示。
function visibleSubagentChildren() {
  const titles = pendingSubagentKeys().titles;
  return (view.subagents?.children ?? []).filter(
    (child) => !(child?.title && titles.has(child.title)),
  );
}

function subagentSubtreeIds(childId, allChildren, endedIds) {
  const rootId = String(childId);
  if (!endedIds.has(rootId)) return { ids: [], blocked: false };
  const descendants = new Set([rootId]);
  let changed = true;
  while (changed) {
    changed = false;
    for (const child of allChildren ?? []) {
      const id = String(child?.id ?? '');
      const parentId = String(child?.parent_id ?? '');
      if (!id || descendants.has(id) || !descendants.has(parentId)) continue;
      descendants.add(id);
      changed = true;
    }
  }
  const ids = [...descendants];
  if (ids.some((id) => !endedIds.has(id))) {
    return { ids: [], blocked: true };
  }
  return { ids, blocked: false };
}

function blockedSubagentAncestors(allChildren, endedIds) {
  const byId = new Map();
  for (const child of allChildren ?? []) {
    const id = String(child?.id ?? '');
    if (id) byId.set(id, child);
  }
  const blocked = new Set();
  for (const child of allChildren ?? []) {
    const id = String(child?.id ?? '');
    if (!id || endedIds.has(id)) continue;
    let current = byId.get(id);
    const seen = new Set();
    while (current) {
      const parentId = String(current.parent_id ?? '');
      if (!parentId || seen.has(parentId)) break;
      seen.add(parentId);
      if (endedIds.has(parentId)) blocked.add(parentId);
      current = byId.get(parentId);
    }
  }
  return blocked;
}

function subagentDeleteOrder(ids, allChildren) {
  const depths = new Map(
    (allChildren ?? []).map((child) => [
      String(child?.id ?? ''),
      Number(child?.depth) || 0,
    ]),
  );
  return [...ids].sort(
    (left, right) =>
      (depths.get(String(right)) ?? 0) - (depths.get(String(left)) ?? 0),
  );
}

async function refreshSubagentViewsAfterDelete(ids) {
  const removed = new Set(ids.map(String));
  const activeRemoved = removed.has(String(view.activeTab));
  view.childTabs = view.childTabs.filter((tab) => !removed.has(String(tab.id)));
  for (const map of [
    view.childMessages,
    view.childTitles,
    view.childUserTimes,
    view.childLastUserAt,
  ]) {
    for (const key of [...map.keys()]) {
      if (removed.has(String(key))) map.delete(key);
    }
  }
  if (activeRemoved) {
    await setActiveTab('main');
  } else {
    renderChatTabs();
    await refreshHeaderData();
  }
  await refreshSessions();
}

async function deleteSubagentSessionLogs(ids) {
  const deleted = [];
  const failed = [];
  for (const id of ids) {
    try {
      await ui.invoke('session_delete', { session_id: id }, { timeoutMs: 30000 });
      deleted.push(id);
    } catch (error) {
      failed.push({ id, error: error.message ?? String(error) });
    }
  }
  if (deleted.length > 0) {
    await refreshSubagentViewsAfterDelete(deleted);
  } else if (view.headerUi?.open === 'subagents') {
    await refreshHeaderData();
  }
  return { deleted, failed };
}

async function deleteSubagentChild(child) {
  if (view.subagentCleanupBusy) return;
  const allChildren = view.subagents?.children ?? [];
  const endedIds = new Set(endedSubagentChildren().map((item) => String(item.id)));
  const subtree = subagentSubtreeIds(child?.id, allChildren, endedIds);
  if (subtree.blocked) {
    showError('该子会话包含运行中的下级子会话，无法删除');
    return;
  }
  if (subtree.ids.length === 0) {
    showError('只能删除已结束的子会话');
    return;
  }
  const title = child.title || child.name || child.prompt || child.id;
  const nested = subtree.ids.length - 1;
  const answer = await openAgentDialog({
    title: '删除子会话',
    message: `删除子会话“${title}”？会永久删除会话日志，无法恢复；不会删除工作区文件。${nested > 0 ? `\n同时删除其 ${nested} 个下级子会话日志。` : ''}`,
    confirmIcon: 'trash',
    confirmTitle: '删除',
    danger: true,
  });
  if (!answer.confirmed) return;
  view.subagentCleanupBusy = true;
  for (const button of document.querySelectorAll('.agent-subagent-delete')) {
    button.disabled = true;
  }
  try {
    const ids = subagentDeleteOrder(subtree.ids, allChildren);
    const { failed } = await deleteSubagentSessionLogs(ids);
    if (failed.length > 0) showError(`删除子会话失败：${failed[0].error}`);
  } finally {
    view.subagentCleanupBusy = false;
  }
}

async function clearEndedSubagentChildren() {
  if (view.subagentCleanupBusy) return;
  const allChildren = view.subagents?.children ?? [];
  const ended = endedSubagentChildren();
  if (ended.length === 0) return;
  const endedIds = new Set(ended.map((item) => String(item.id)));
  const blocked = blockedSubagentAncestors(allChildren, endedIds);
  const removable = ended
    .map((child) => String(child.id))
    .filter((id) => !blocked.has(id));
  if (removable.length === 0) {
    showError('没有可删除的已结束子会话');
    return;
  }
  const answer = await openAgentDialog({
    title: '清空子会话',
    message: `清空 ${removable.length} 个已结束的子会话日志？运行中的子会话会保留；此操作不可恢复，也不会删除工作区文件。`,
    confirmIcon: 'trash',
    confirmTitle: '清空',
    danger: true,
  });
  if (!answer.confirmed) return;
  view.subagentCleanupBusy = true;
  const clearButton = view.headerUi?.popover?.querySelector('.agent-popover-clear');
  if (clearButton) {
    clearButton.disabled = true;
    clearButton.textContent = '清空中…';
  }
  for (const button of document.querySelectorAll('.agent-subagent-delete')) {
    button.disabled = true;
  }
  try {
    const ids = subagentDeleteOrder(removable, allChildren);
    const { deleted, failed } = await deleteSubagentSessionLogs(ids);
    if (failed.length > 0) {
      showError(`已删除 ${deleted.length} 个，${failed.length} 个删除失败：${failed[0].error}`);
    }
  } finally {
    view.subagentCleanupBusy = false;
  }
}

function renderHeaderPopover() {
  const headerUi = view.headerUi;
  if (!headerUi || !headerUi.open) return;
  const scrollTop = headerUi.popover.scrollTop;
  headerUi.popover.replaceChildren();
  const head = document.createElement('div');
  head.className = 'agent-popover-head';
  const title = document.createElement('div');
  title.className = 'agent-popover-title';
  title.textContent = headerUi.open === 'subagents' ? '子会话' : '后台任务';
  head.append(title);
  if (headerUi.open === 'subagents') {
    const clear = document.createElement('button');
    clear.type = 'button';
    clear.className = 'agent-popover-clear';
    clear.textContent = '清空';
    clear.title = '清空已结束的子会话';
    clear.disabled = endedSubagentChildren().length === 0;
    clear.addEventListener('click', async (event) => {
      event.stopPropagation();
      if (clear.disabled) return;
      await clearEndedSubagentChildren();
    });
    head.append(clear);
  }
  if (headerUi.open === 'tasks') {
    const clear = document.createElement('button');
    clear.type = 'button';
    clear.className = 'agent-popover-clear';
    clear.textContent = '清空';
    clear.title = '清空已完成的后台任务';
    const hasCompleted =
      view.tasks.some((task) => task.status !== 'running') ||
      view.jobs.some((job) => job.status !== 'running' && job.status !== 'stopping');
    clear.disabled = !hasCompleted;
    clear.addEventListener('click', async (event) => {
      event.stopPropagation();
      if (clear.disabled) return;
      clear.disabled = true;
      try {
        await ui.invoke('background_tasks_clear', { session_id: view.sessionId }, { timeoutMs: 15000 });
        headerUi.expandedJobs.clear();
        headerUi.jobOutputs.clear();
        await refreshHeaderData();
      } catch (error) {
        clear.disabled = false;
        showError(`清空后台任务失败：${error.message ?? error}`);
      }
    });
    head.append(clear);
  }
  headerUi.popover.append(head);
  if (headerUi.open === 'subagents') {
    const { children, pending } = view.subagents;
    const endedIds = new Set(endedSubagentChildren().map((item) => String(item.id)));
    const pendingList = pending ?? [];
    const childList = visibleSubagentChildren();
    const catalog = [...pendingList, ...(children ?? [])];
    const orderedRows = [];
    if (pendingList.length === 0 && childList.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-popover-empty';
      empty.textContent = '暂无子会话';
      headerUi.popover.append(empty);
    }
    pendingList.forEach((item, index) => {
      const id = item.session_id || item.id;
      const clickable = Boolean(id);
      const row = document.createElement(clickable ? 'button' : 'div');
      if (clickable) row.type = 'button';
      row.className = `agent-popover-row running${clickable ? ' agent-popover-clickable' : ''}`;
      const dot = document.createElement('span');
      dot.className = 'agent-session-waiting';
      const spinner = document.createElement('span');
      spinner.className = 'agent-session-spinner';
      dot.append(spinner);
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = subagentDisplayTitle(item, catalog) || '子代理运行中';
      label.title = label.textContent;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = ['运行中', item.prompt || ''].filter(Boolean).join(' · ');
      detail.title = detail.textContent;
      text.append(label, detail);
      row.append(dot, text);
      if (clickable) {
        row.append(iconSvg('chevronRight', 12));
        row.addEventListener('click', () =>
          openChildTab({
            id,
            title: label.textContent || '子代理',
            prompt: item.prompt,
            name: item.name,
          }),
        );
      }
      orderedRows.push({
        order: Number.isFinite(Number(item.order)) ? Number(item.order) : index,
        node: row,
      });
    });
    childList.forEach((child, index) => {
      const row = document.createElement('div');
      row.className = 'agent-popover-row agent-popover-clickable agent-subagent-row';
      row.setAttribute('role', 'button');
      row.tabIndex = 0;
      row.style.paddingLeft = `${Math.max(0, (child.depth ?? 1) - 1) * 14}px`;
      const content = document.createElement('span');
      content.className = 'agent-subagent-open';
      const dot = document.createElement('span');
      const childTone = subagentStatusTone(child.status);
      dot.className = `agent-session-dot${childTone ? ` ${childTone}` : ''}`;
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = subagentDisplayTitle(child, catalog) || child.id;
      label.title = label.textContent;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = [
        subagentStatusLabel(child.status),
        child.access,
        child.status === 'failed' && child.error
          ? `原因：${child.error}`
          : child.prompt || child.workspace,
      ]
        .filter(Boolean)
        .join(' · ');
      detail.title = [
        detail.textContent,
        child.status === 'failed' ? child.error : '',
        child.prompt,
      ]
        .filter(Boolean)
        .join('\n');
      text.append(label, detail);
      content.append(dot, text, iconSvg('chevronRight', 12));
      row.append(content);
      row.addEventListener('click', () => openChildTab(child));
      row.addEventListener('keydown', (event) => {
        if (event.target !== row) return;
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        openChildTab(child);
      });
      if (endedIds.has(String(child.id))) {
        const remove = setIconButton(document.createElement('button'), 'trash', '删除子会话');
        remove.classList.add('danger', 'agent-subagent-delete');
        remove.title = `删除子会话 ${label.textContent}`;
        remove.setAttribute('aria-label', remove.title);
        remove.addEventListener('click', (event) => {
          event.stopPropagation();
          deleteSubagentChild(child);
        });
        row.append(remove);
      }
      orderedRows.push({
        order: Number.isFinite(Number(child.order))
          ? Number(child.order)
          : pendingList.length + index,
        node: row,
      });
    });
    orderedRows.sort((left, right) => left.order - right.order);
    for (const { node } of orderedRows) headerUi.popover.append(node);
  } else {
    const tasks = view.tasks;
    const jobs = view.jobs;
    if (tasks.length === 0 && jobs.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-popover-empty';
      empty.textContent = '暂无后台任务';
      headerUi.popover.append(empty);
    }
    for (const task of tasks) {
      const clickable = Boolean(task.session_id) && task.kind === 'subagent';
      const runningTask = task.status === 'running';
      const row = document.createElement('div');
      row.className = `agent-popover-row${clickable ? ' agent-popover-clickable' : ''}`;
      if (clickable) {
        row.tabIndex = 0;
        row.setAttribute('role', 'button');
        row.addEventListener('click', (event) => {
          if (event.target instanceof Element && event.target.closest('.agent-task-stop')) return;
          openChildTab({ id: task.session_id, title: task.label });
        });
        row.addEventListener('keydown', (event) => {
          if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            openChildTab({ id: task.session_id, title: task.label });
          }
        });
      }
      if (runningTask) row.classList.add('running');
      const dot = document.createElement('span');
      dot.className = `agent-session-dot${runningTask ? ' running' : ''}`;
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = task.label || task.id;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = [
        task.kind === 'session' ? '主会话' : task.kind === 'subagent' ? '子会话' : task.kind,
        runningTask ? '运行中' : '已完成',
        task.detail || '',
      ]
        .filter(Boolean)
        .join(' · ');
      text.append(label, detail);
      row.append(dot, text);
      if (clickable) row.append(iconSvg('chevronRight', 12));
      if (runningTask) {
        const stop = setIconButton(
          document.createElement('button'),
          'stop',
          '停止任务',
        );
        stop.classList.add('agent-job-action', 'agent-task-stop');
        stop.addEventListener('click', async (event) => {
          event.stopPropagation();
          stop.disabled = true;
          await cancelRun();
          await refreshHeaderData();
        });
        row.append(stop);
      }
      headerUi.popover.append(row);
    }
    if (jobs.length > 0) {
      const jobsTitle = document.createElement('div');
      jobsTitle.className = 'agent-popover-title';
      jobsTitle.textContent = '执行作业';
      headerUi.popover.append(jobsTitle);
    }
    for (const job of jobs) {
      const row = document.createElement('div');
      row.className = 'agent-popover-job';
      const details = document.createElement('details');
      details.className = 'agent-job-details';
      const summary = document.createElement('summary');
      summary.className = 'agent-job-summary';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = backgroundJobLabel(job);
      label.title = label.textContent;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = [
        job.status === 'running'
          ? '运行中'
          : job.status === 'stopping'
            ? '停止中'
            : job.status === 'interrupted'
              ? '已中断'
              : '已结束',
        job.exit_code !== null && job.exit_code !== undefined
          ? `exit ${job.exit_code}`
          : '',
        job.error_class ? `错误 ${job.error_class}` : '',
        job.stdout_truncated ? '输出已截断' : '',
      ]
        .filter(Boolean)
        .join(' · ');
      summary.append(label, detail);
      details.append(summary);
      const body = document.createElement('pre');
      body.className = 'agent-job-output';
      details.append(body);
      const cachedOutput = headerUi.jobOutputs.get(job.id);
      if (cachedOutput !== undefined) body.textContent = cachedOutput;
      const refreshOutput = async () => {
        if (body.dataset.loading === '1') return;
        body.dataset.loading = '1';
        if (cachedOutput === undefined && !body.textContent) body.textContent = '读取输出中…';
        try {
          const raw = await ui.invoke('jobs_output', { id: job.id }, { timeoutMs: 15000 });
          const data = JSON.parse(raw);
          const output = data.job?.output ?? '';
          headerUi.jobOutputs.set(job.id, output);
          if (body.textContent !== output) body.textContent = output;
        } catch (error) {
          if (cachedOutput === undefined) {
            body.textContent = `读取输出失败：${error.message ?? error}`;
          }
        } finally {
          delete body.dataset.loading;
        }
      };
      details.addEventListener('toggle', () => {
        if (details.open) {
          headerUi.expandedJobs.add(job.id);
          refreshOutput();
        } else {
          headerUi.expandedJobs.delete(job.id);
        }
      });
      details.open = headerUi.expandedJobs.has(job.id);
      if (details.open) refreshOutput();
      row.append(details);
      if (job.status === 'running' || job.status === 'stopping') {
        const stop = setIconButton(
          document.createElement('button'),
          'stop',
          job.status === 'running' ? '停止后台任务' : '正在停止后台任务',
        );
        stop.classList.add('agent-job-action');
        stop.disabled = job.status === 'stopping';
        stop.addEventListener('click', async () => {
          stop.disabled = true;
          try {
            await ui.invoke('jobs_kill', { id: job.id }, { timeoutMs: 15000 });
            await refreshHeaderData();
          } catch (error) {
            showError(`停止后台任务失败：${error.message ?? error}`);
          }
        });
        row.append(stop);
      } else {
        const remove = setIconButton(
          document.createElement('button'),
          'trash',
          '清理后台任务',
        );
        remove.classList.add('agent-job-action');
        remove.addEventListener('click', async () => {
          try {
            await ui.invoke('jobs_remove', { id: job.id }, { timeoutMs: 15000 });
            await refreshHeaderData();
          } catch (error) {
            showError(`清理后台任务失败：${error.message ?? error}`);
          }
        });
        row.append(remove);
      }
      headerUi.popover.append(row);
    }
  }
  headerUi.popover.scrollTop = scrollTop;
}

function toggleHeaderPopover(kind) {
  const ui = view.headerUi;
  if (!ui) return;
  if (ui.open === kind) {
    closeHeaderPopover();
    return;
  }
  ui.open = kind;
  renderHeaderPopover();
  ui.popover.hidden = false;
  positionHeaderPopover();
  // 打开弹层时补一次后端刷新，避免后台命令已启动/结束但前端还没拿到最新列表。
  void refreshHeaderData();
}

function hideMobileMoreMenu() {
  if (view.mobileMoreMenu) view.mobileMoreMenu.hidden = true;
}

function ensureMobileMoreMenu() {
  if (view.mobileMoreMenu?.isConnected) return view.mobileMoreMenu;
  const menu = document.createElement('div');
  menu.className = 'agent-mobile-more-menu';
  menu.hidden = true;
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', '更多操作');
  document.body.append(menu);
  view.mobileMoreMenu = menu;
  document.addEventListener('click', (event) => {
    if (!view.mobileMoreMenu || view.mobileMoreMenu.hidden) return;
    const target = event.target instanceof Node ? event.target : null;
    if (!target) return;
    if (
      view.headerUi?.moreButton?.contains(target) ||
      view.mobileMoreMenu.contains(target)
    ) {
      return;
    }
    hideMobileMoreMenu();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') hideMobileMoreMenu();
  });
  window.addEventListener('resize', hideMobileMoreMenu);
  return menu;
}

function renderMobileMoreMenu() {
  const menu = ensureMobileMoreMenu();
  menu.replaceChildren();
  const runningTasks =
    view.tasks.filter((task) => task.status === 'running').length +
    view.jobs.filter((job) => ['running', 'stopping'].includes(job.status)).length;
  const taskCount = runningTasks > 0 ? runningTasks : view.tasks.length + view.jobs.length;
  const items = [
    {
      icon: 'layers',
      label: `后台任务${taskCount ? `（${taskCount}）` : ''}`,
      action: () => {
        hideMobileMoreMenu();
        toggleHeaderPopover('tasks');
      },
    },
    {
      icon: 'compact',
      label: '压缩上下文',
      disabled: view.running || view.activeTab !== 'main',
      action: () => {
        hideMobileMoreMenu();
        sendPrompt('/compact', { visible: false });
      },
    },
    {
      icon: 'refresh',
      label: '刷新',
      action: () => {
        hideMobileMoreMenu();
        refresh();
      },
    },
  ];
  for (const item of items) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'agent-mobile-more-item';
    button.setAttribute('role', 'menuitem');
    button.disabled = Boolean(item.disabled);
    button.append(iconSvg(item.icon, 14), document.createTextNode(item.label));
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      item.action();
    });
    menu.append(button);
  }
}

function toggleMobileMoreMenu() {
  const menu = view.mobileMoreMenu;
  if (menu && !menu.hidden) {
    hideMobileMoreMenu();
    return;
  }
  closeHeaderPopover();
  renderMobileMoreMenu();
  const rect = view.headerUi?.moreButton?.getBoundingClientRect();
  menu.style.top = `${(rect?.bottom ?? 44) + 6}px`;
  menu.style.right = '10px';
  menu.hidden = false;
}

function ensureHeaderControls() {
  if (view.headerUi?.root?.isConnected) return view.headerUi;
  const actions = byId('header_actions');
  if (!actions) return null;
  const root = document.createElement('div');
  root.className = 'agent-header-controls';
  const subButton = setIconButton(document.createElement('button'), 'users', '查看子会话');
  subButton.classList.add('agent-header-action', 'agent-header-subagents');
  const taskButton = setIconButton(document.createElement('button'), 'layers', '查看后台任务');
  taskButton.classList.add('agent-header-action', 'agent-header-tasks');
  const moreButton = setIconButton(document.createElement('button'), 'more', '更多操作');
  moreButton.classList.add('agent-header-action', 'agent-header-more');
  root.append(subButton, taskButton, moreButton);
  actions.prepend(root);
  const popover = document.createElement('div');
  popover.className = 'agent-header-popover';
  popover.hidden = true;
  document.body.append(popover);
  subButton.addEventListener('click', () => {
    hideMobileMoreMenu();
    toggleHeaderPopover('subagents');
  });
  taskButton.addEventListener('click', () => {
    hideMobileMoreMenu();
    toggleHeaderPopover('tasks');
  });
  moreButton.addEventListener('click', (event) => {
    event.stopPropagation();
    toggleMobileMoreMenu();
  });
  document.addEventListener('click', (event) => {
    const ui = view.headerUi;
    if (!ui?.open) return;
    const target = event.target instanceof Node ? event.target : null;
    if (!target) return;
    if (ui.root.contains(target) || ui.popover.contains(target)) return;
    closeHeaderPopover();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeHeaderPopover();
  });
  window.addEventListener('resize', () => {
    closeHeaderPopover();
    hideMobileMoreMenu();
  });
  view.headerUi = {
    root,
    subButton,
    taskButton,
    moreButton,
    popover,
    open: null,
    expandedJobs: new Set(),
    jobOutputs: new Map(),
  };
  return view.headerUi;
}

function updateHeaderControls() {
  const ui = ensureHeaderControls();
  if (!ui) return;
  const runningChildren = visibleSubagentChildren().filter(
    (child) => child.status === 'running',
  ).length;
  const subagentCount =
    visibleSubagentChildren().length + (view.subagents.pending?.length ?? 0);
  const runningSubagents = (view.subagents.pending?.length ?? 0) + runningChildren;
  ui.subButton.replaceChildren(iconSvg('users', 14));
  const subLabel = document.createElement('span');
  subLabel.textContent = String(subagentCount);
  ui.subButton.append(subLabel);
  if (runningSubagents > 0) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    ui.subButton.append(dot);
  }
  const runningTasks =
    view.tasks.filter((task) => task.status === 'running').length +
    view.jobs.filter((job) => ['running', 'stopping'].includes(job.status)).length;
  const totalTasks = view.tasks.length + view.jobs.length;
  ui.taskButton.replaceChildren(iconSvg('layers', 14));
  const taskLabel = document.createElement('span');
  taskLabel.textContent = String(runningTasks > 0 ? runningTasks : totalTasks);
  ui.taskButton.append(taskLabel);
  if (runningTasks > 0) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    ui.taskButton.append(dot);
  }
}

let headerRefreshCache = null;

function refreshHeaderData() {
  const sessionId = view.sessionId;
  if (!sessionId) {
    view.subagents = { children: [], pending: [] };
    view.tasks = [];
    updateHeaderControls();
    return Promise.resolve();
  }
  if (headerRefreshCache?.sessionId === sessionId) return headerRefreshCache.promise;
  const promise = doRefreshHeaderData(sessionId).finally(() => {
    if (headerRefreshCache?.promise === promise) headerRefreshCache = null;
  });
  headerRefreshCache = { sessionId, promise };
  return promise;
}

function applyHeaderData(sessionId, subagents, tasks) {
  if (view.sessionId !== sessionId) return;
  const children = Array.isArray(subagents?.children) ? subagents.children : [];
    const backendPending = Array.isArray(subagents.pending) ? subagents.pending : [];
    const live = view.liveSubagents ?? new Map();
    const pending = backendPending.map((item) => {
      const key = item.prompt || item.label || '';
      const known = live.get(key);
      const id = item.session_id || item.id || known?.session_id || known?.id || null;
      return {
        ...item,
        id,
        session_id: id,
        name: item.name ?? known?.name ?? null,
        title: item.title || item.label || known?.title || '子代理运行中',
      };
    });
    for (const [key, info] of [...live]) {
      if (
        pending.some(
          (item) =>
            (item.prompt && key && item.prompt === key) ||
            (info.id && item.id && String(info.id) === String(item.id)),
        )
      ) {
        continue;
      }
      if (info.id && children.some((child) => child.id === info.id)) {
        live.delete(key);
        continue;
      }
      if (view.running) {
        pending.push(info);
      } else {
        live.delete(key);
      }
    }
  view.subagents = { children, pending };
  view.tasks = Array.isArray(tasks?.tasks) ? tasks.tasks : [];
  view.jobs = Array.isArray(tasks?.jobs) ? tasks.jobs : [];
  updateHeaderControls();
  if (view.headerUi?.open) {
    renderHeaderPopover();
    positionHeaderPopover();
  }
}

async function doRefreshHeaderData(sessionId) {
  try {
    const [subRaw, taskRaw] = await Promise.all([
      ui.invoke('subagent_children', { session_id: sessionId }, { timeoutMs: 15000 }),
      ui.invoke('background_tasks', { session_id: sessionId }, { timeoutMs: 15000 }),
    ]);
    if (view.sessionId !== sessionId) return;
    const subagents = JSON.parse(subRaw);
    const tasks = JSON.parse(taskRaw);
    applyHeaderData(sessionId, subagents, tasks);
  } catch {
    // 子会话/任务摘要读取失败时保留入口，不打断主对话。
  }
}

function ensureChatTabs() {
  if (view.chatTabs?.isConnected) return view.chatTabs;
  const header = byId('header');
  const actions = byId('header_actions');
  if (!header) return null;
  const tabs = document.createElement('div');
  tabs.className = 'agent-chat-tabs';
  tabs.hidden = true;
  tabs.addEventListener(
    'pointerdown',
    () => {
      view.chatTabsUserScrolled = true;
    },
    { passive: true },
  );
  tabs.addEventListener(
    'wheel',
    (event) => {
      if (tabs.scrollWidth <= tabs.clientWidth) return;
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
      view.chatTabsUserScrolled = true;
      event.preventDefault();
      tabs.scrollLeft += event.deltaY;
    },
    { passive: false },
  );
  header.insertBefore(tabs, actions ?? null);
  view.chatTabs = tabs;
  return tabs;
}

function activeFileTab() {
  return view.fileTabs.find((tab) => tab.key === view.activeTab) ?? null;
}

function saveFileTabScroll(key = view.activeTab) {
  const tab = view.fileTabs.find((item) => item.key === key);
  if (!tab) return;
  const scroller = byId('messages_scroll');
  const body = scroller?.querySelector('.agent-file-page-body');
  if (!scroller || !body) return;
  view.fileScroll.set(key, { outer: scroller.scrollTop, inner: body.scrollTop });
}

function saveActiveFileScroll() {
  const tab = activeFileTab();
  if (tab) saveFileTabScroll(tab.key);
}

function virtualBlockKeys(blocks) {
  return (blocks ?? []).map(
    (block) =>
      `${block.turnNumber ?? ''}:${block.userTurn ?? ''}:${(block.messages ?? []).length}`,
  );
}

function virtualAnchorFor(vl, scrollTop) {
  if (!vl?.blocks?.length || !Array.isArray(vl.offsets)) return null;
  let index = 0;
  for (let i = 0; i < vl.blocks.length; i += 1) {
    if ((vl.offsets[i] ?? 0) <= scrollTop) index = i;
    else break;
  }
  const block = vl.blocks[index];
  return {
    index,
    turnNumber: block?.turnNumber ?? null,
    userTurn: block?.userTurn ?? null,
    firstMessage: block?.messages?.[0] ?? null,
    offset: Math.max(0, scrollTop - (vl.offsets[index] ?? 0)),
  };
}

function virtualAnchorIndex(vl, anchor) {
  if (!vl || !anchor) return -1;
  if (anchor.firstMessage) {
    const byMessage = vl.blocks.findIndex((block) =>
      (block.messages ?? []).some((message) => message === anchor.firstMessage),
    );
    if (byMessage >= 0) return byMessage;
  }
  if (anchor.turnNumber != null && anchor.userTurn != null) {
    return vl.blocks.findIndex(
      (block) =>
        block.turnNumber === anchor.turnNumber && block.userTurn === anchor.userTurn,
    );
  }
  return -1;
}

function cacheInputDraft(sessionId = view.sessionId) {
  const key = sessionId ? String(sessionId) : '';
  if (!key) return;
  const input = promptInput();
  if (!input) return;
  const value = input.value ?? '';
  if (value) view.inputDrafts.set(key, value);
  else view.inputDrafts.delete(key);
}

function clearInputDraft(sessionId = view.sessionId) {
  const key = sessionId ? String(sessionId) : '';
  if (key) view.inputDrafts.delete(key);
}

function applyInputDraft(sessionId = view.sessionId) {
  const input = promptInput();
  if (!input) return;
  const key = sessionId ? String(sessionId) : '';
  const value = key ? view.inputDrafts.get(key) ?? '' : '';
  if (input.value === value) return;
  input.value = value;
  autoSize(input);
  updateSendButton();
}

function saveActiveTabScroll() {
  const key = view.activeTab;
  if (!key) return;
  if (activeFileTab()) {
    saveFileTabScroll(key);
    return;
  }
  if (key !== 'main' && !view.childTabs.some((tab) => tab.id === key)) return;
  const scroller = byId('messages_scroll');
  if (!scroller) return;
  const vl = view.virtualList;
  view.tabScroll.set(key, {
    top: scroller.scrollTop,
    followBottom: view.followBottom !== false,
    anchor: virtualAnchorFor(vl, scroller.scrollTop),
    layout: vl
      ? {
          keys: virtualBlockKeys(vl.blocks),
          heights: [...vl.heights],
          measured: [...vl.measured],
        }
      : null,
  });
}

function savedTabRenderOptions(saved) {
  const layout = saved?.layout;
  if (!layout || !Array.isArray(layout.keys)) return {};
  return {
    blockLayout: {
      keys: layout.keys,
      heights: layout.heights,
      measured: layout.measured,
    },
  };
}

function restoreTabScroll(key) {
  const saved = view.tabScroll.get(key);
  if (!saved) return;
  view.followBottom = saved.followBottom;
  if (view.virtualList) view.virtualList.stickToBottom = saved.followBottom;
  const scroller = byId('messages_scroll');
  if (scroller) {
    let top = saved.top;
    const vl = view.virtualList;
    const anchor = saved.anchor;
    if (vl && anchor) {
      let index = virtualAnchorIndex(vl, anchor);
      if (
        index < 0 &&
        anchor.index >= 0 &&
        anchor.index < vl.blocks.length &&
        layoutMatchesBlocks(saved.layout, vl.blocks)
      ) {
        index = anchor.index;
      }
      if (index >= 0) top = Math.max(0, (vl.offsets[index] ?? 0) + anchor.offset);
    }
    scroller.scrollTop = top;
    // followBottom 允许“接近底部”的容差；恢复精确位置后只有确实仍在底部才继续跟随，
    // 否则后续异步扩展撑高内容时 measureVirtualBlock 会把视口再次吸到底部。
    if (view.followBottom) {
      const atBottom =
        scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1;
      if (!atBottom) {
        view.followBottom = false;
        if (view.virtualList) view.virtualList.stickToBottom = false;
      }
    }
  }
  updateScrollBottomButton();
  updateActiveTurn();
}

function layoutMatchesBlocks(layout, blocks) {
  if (!layout || !Array.isArray(layout.keys)) return false;
  const keys = virtualBlockKeys(blocks);
  return (
    layout.keys.length === keys.length &&
    layout.keys.every((key, index) => key === keys[index])
  );
}

function activeChildTabId() {
  if (view.activeTab === 'main' || activeFileTab()) return null;
  return view.activeTab;
}

function revealActiveChatTab(tabs) {
  const active = tabs.querySelector('.agent-chat-tab.active');
  if (!active) return;
  const target = active.closest('.agent-chat-tab-holder') ?? active;
  const reveal = () => {
    if (!tabs.isConnected || tabs.hidden) return;
    const targetRect = target.getBoundingClientRect();
    const barRect = tabs.getBoundingClientRect();
    if (targetRect.left < barRect.left) {
      tabs.scrollLeft -= barRect.left - targetRect.left;
    } else if (targetRect.right > barRect.right) {
      tabs.scrollLeft += targetRect.right - barRect.right;
    }
  };
  reveal();
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(reveal);
}

function renderChatTabs() {
  const tabs = ensureChatTabs();
  if (!tabs) return;
  const show =
    !showsCreateSessionView() &&
    (view.childTabs.length > 0 || view.fileTabs.length > 0);
  tabs.hidden = !show;
  byId('header')?.classList.toggle('has-chat-tabs', show);
  const activeChanged = view.chatTabsRenderedActive !== view.activeTab;
  view.chatTabsRenderedActive = show ? view.activeTab : null;
  if (activeChanged) view.chatTabsUserScrolled = false;
  tabs.replaceChildren();
  if (!show) return;
  const mainTitle =
    view.sessions.find((session) => session.id === view.sessionId)?.title || '主会话';
  const mainTab = document.createElement('button');
  mainTab.type = 'button';
  mainTab.className = `agent-chat-tab${view.activeTab === 'main' ? ' active' : ''}`;
  mainTab.title = mainTitle;
  const mainLabel = document.createElement('span');
  mainLabel.className = 'agent-chat-tab-label';
  mainLabel.textContent = mainTitle;
  mainTab.append(mainLabel);
  if (view.running) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    mainTab.append(dot);
  }
  mainTab.addEventListener('click', () => setActiveTab('main'));
  tabs.append(mainTab);
  for (const tab of view.childTabs) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-chat-tab${view.activeTab === tab.id ? ' active' : ''}`;
    button.title = tab.title || tab.id;
    const label = document.createElement('span');
    label.className = 'agent-chat-tab-label';
    label.textContent = `↳ ${tab.title || tab.id}`;
    button.append(label);
    if (tab.running) {
      const dot = document.createElement('span');
      dot.className = 'agent-session-dot running';
      button.append(dot);
    }
    button.addEventListener('click', () => setActiveTab(tab.id));
    const close = setIconButton(document.createElement('button'), 'close', '关闭子会话标签');
    close.classList.add('agent-chat-tab-close');
    close.addEventListener('click', (event) => {
      event.stopPropagation();
      closeChildTab(tab.id);
    });
    const holder = document.createElement('span');
    holder.className = `agent-chat-tab-holder${view.activeTab === tab.id ? ' active' : ''}`;
    holder.append(button, close);
    tabs.append(holder);
  }
  for (const tab of view.fileTabs) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-chat-tab${view.activeTab === tab.key ? ' active' : ''}`;
    button.title = tab.path;
    const label = document.createElement('span');
    label.className = 'agent-chat-tab-label';
    label.textContent = tab.name || tab.path;
    button.append(iconSvg('file', 12), label);
    button.addEventListener('click', () => setActiveFileTab(tab.key));
    const close = setIconButton(document.createElement('button'), 'close', '关闭文件标签');
    close.classList.add('agent-chat-tab-close');
    close.addEventListener('click', (event) => {
      event.stopPropagation();
      closeFileTab(tab.key);
    });
    const holder = document.createElement('span');
    holder.className = `agent-chat-tab-holder${view.activeTab === tab.key ? ' active' : ''}`;
    holder.append(button, close);
    tabs.append(holder);
  }
  if (!view.chatTabsUserScrolled) revealActiveChatTab(tabs);
}

function hideTurnRail() {
  const dom = turnRailDom;
  if (!dom) return;
  dom.nav.hidden = true;
  dom.inner.replaceChildren();
  hideTurnPreview();
}

async function loadChildSession(id) {
  try {
    const raw = await ui.invoke('session_view', { session_id: id }, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    const messages = Array.isArray(data.messages) ? data.messages : [];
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
}

// 兼容旧评审子会话标题：模型可能只给了提交哈希，prompt 里却写明“票 N（本次实现对象）”。
// 标题缺票号时优先从评审 prompt 补，其次借用同一评审对象（如 caf9de1）的另一轴标题里的票号；
// 仅用于展示；新会话由系统提示要求模型直接写进 name。
function reviewTicketFromPrompt(prompt) {
  const match = /票\s*#?(\d+)\s*[（(]\s*本次实现对象/.exec(String(prompt ?? ''));
  return match ? `#${Number(match[1])}` : '';
}

function subagentBaseTitle(entry) {
  return String(entry?.title || entry?.name || entry?.prompt || entry?.id || '');
}

function reviewObjectKey(title) {
  const match = /审查\s*(?:#\s*\d+\s*)?(.*)$/.exec(String(title ?? ''));
  return match ? match[1].trim() : '';
}

function reviewTicketFromTitle(title) {
  const match = /#\s*(\d+)/.exec(String(title ?? ''));
  return match ? `#${Number(match[1])}` : '';
}

function subagentDisplayTitle(entry, catalog = []) {
  const base = subagentBaseTitle(entry);
  if (!base || /#\s*\d+/.test(base) || !/审查/.test(base)) return base;
  let ticket = reviewTicketFromPrompt(entry?.prompt);
  if (!ticket) {
    const key = reviewObjectKey(base);
    if (key) {
      for (const other of catalog ?? []) {
        if (other === entry) continue;
        const otherBase = subagentBaseTitle(other);
        if (reviewObjectKey(otherBase) !== key) continue;
        ticket = reviewTicketFromTitle(otherBase) || reviewTicketFromPrompt(other?.prompt);
        if (ticket) break;
      }
    }
  }
  if (!ticket) return base;
  return base.replace(/(审查)\s*/, `$1 ${ticket} `).trim();
}

async function openChildTab(entry) {
  const id = typeof entry === 'string' ? entry : entry?.id;
  if (!id) return;
  const catalog = [...(view.subagents?.pending ?? []), ...(view.subagents?.children ?? [])];
  const title =
    (typeof entry === 'object' && entry && subagentDisplayTitle(entry, catalog)) ||
    view.childTitles.get(id) ||
    id;
  if (!view.childTabs.some((tab) => tab.id === id)) {
    view.childTabs.push({ id, title });
  }
  closeHeaderPopover();
  if (view.activeTab === id) {
    await loadChildSession(id);
    return;
  }
  view.activeTab = id;
  hideTurnRail();
  renderChatTabs();
  await loadChildSession(id);
  updateChrome();
}

function closeChildTab(id) {
  view.childTabs = view.childTabs.filter((tab) => tab.id !== id);
  view.childMessages.delete(id);
  view.childMessageVersions.delete(id);
  if (view.childPaintedId === id) view.childPaintedId = null;
  view.childTitles.delete(id);
  if (view.activeTab === id) {
    setActiveTab('main');
  } else {
    renderChatTabs();
  }
}

function setActiveFileTab(key) {
  const tab = view.fileTabs.find((item) => item.key === key);
  if (!tab) return;
  saveActiveTabScroll();
  view.childPaintedId = null;
  view.activeTab = key;
  hideTurnRail();
  renderActiveChat();
}

function closeFileTab(key) {
  if (view.activeTab === key) saveFileTabScroll(key);
  const closing = view.fileTabs.find((tab) => tab.key === key);
  releaseFileTabUrls(closing);
  view.fileTabs = view.fileTabs.filter((tab) => tab.key !== key);
  if (view.activeTab === key) {
    setActiveTab('main');
  } else {
    renderChatTabs();
  }
}

function releaseFileTabUrls(tab) {
  const url = tab?.data?.data_url;
  if (typeof url === 'string' && url.startsWith('blob:')) URL.revokeObjectURL(url);
}

function releaseImageObjectUrls() {
  for (const url of view.imageObjectUrls ?? []) {
    if (typeof url === 'string' && url.startsWith('blob:')) URL.revokeObjectURL(url);
  }
  view.imageObjectUrls = [];
}

function renderFilePage(tab) {
  const container = messagesEl();
  if (!container) return;
  destroyVirtualList();
  container.classList.remove('agent-virtualized');
  container.replaceChildren();
  const page = document.createElement('div');
  page.className = 'agent-file-page';
  const head = document.createElement('div');
  head.className = 'agent-file-page-head';
  const info = document.createElement('div');
  info.className = 'agent-file-page-info';
  const title = document.createElement('div');
  title.className = 'agent-file-page-title';
  title.textContent = tab.name || baseName(tab.path);
  title.title = tab.path;
  const meta = document.createElement('div');
  const markdownFile =
    tab.data?.kind === 'text' && /\.(md|markdown|mdx)$/i.test(tab.path || tab.name || '');
  meta.className = 'agent-file-page-meta';
  meta.textContent = [
    tab.data?.kind === 'image' ? '图片' : markdownFile ? 'Markdown' : '文本',
    formatFileSize(tab.data?.size),
    tab.data?.mime || '',
  ]
    .filter(Boolean)
    .join(' · ');
  info.append(title, meta);
  const actions = document.createElement('div');
  actions.className = 'agent-file-page-actions';
  if (view.revealSupported) {
    const reveal = setIconButton(
      document.createElement('button'),
      'locate',
      '在资源管理器中定位',
    );
    reveal.addEventListener('click', () =>
      revealFilePath(tab.path, { workspace: tab.workspace }),
    );
    actions.append(reveal);
  }
  const download = setIconButton(document.createElement('button'), 'download', '下载文件');
  download.addEventListener('click', () =>
    downloadFilePath(tab.path, { workspace: tab.workspace }),
  );
  actions.append(download);
  head.append(info, actions);
  const body = document.createElement('div');
  body.className = `agent-file-page-body${markdownFile ? ' agent-file-markdown' : ''}`;
  if (tab.data?.kind === 'image' && tab.data.data_url) {
    const image = document.createElement('img');
    image.src = tab.data.data_url;
    image.alt = tab.name || '图片预览';
    body.append(image);
  } else if (markdownFile) {
    const content = document.createElement('div');
    content.className = 'agent-content agent-file-markdown';
    content.innerHTML = renderMarkdown(tab.data?.text ?? '');
    body.append(content);
  } else {
    const pre = document.createElement('pre');
    pre.className = 'agent-file-preview-text';
    pre.textContent = tab.data?.text ?? '';
    body.append(pre);
  }
  page.append(head, body);
  container.append(page);
  view.followBottom = false;
  if (view.virtualList) view.virtualList.stickToBottom = false;
  const saved = view.fileScroll.get(tab.key);
  const innerTop = saved?.inner ?? 0;
  const outerTop = saved?.outer ?? 0;
  const scroller = byId('messages_scroll');
  body.addEventListener(
    'scroll',
    () => {
      if (activeFileTab()?.key !== tab.key) return;
      view.fileScroll.set(tab.key, {
        outer: scroller?.scrollTop ?? 0,
        inner: body.scrollTop,
      });
    },
    { passive: true },
  );
  const restoreScroll = () => {
    if (activeFileTab()?.key !== tab.key) return;
    body.scrollTop = innerTop;
    const current = byId('messages_scroll');
    if (current) current.scrollTop = outerTop;
  };
  restoreScroll();
  if (saved && typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(restoreScroll);
  }
  updateScrollBottomButton();
}

async function setActiveTab(id) {
  if (view.activeTab === id) return;
  saveActiveTabScroll();
  view.activeTab = id;
  const saved = view.tabScroll.get(id);
  view.followBottom = saved ? saved.followBottom : true;
  if (id === 'main') {
    view.childPaintedId = null;
    if (view.running) {
      await refresh();
    } else {
      paintMessages(view.mainMessages ?? [], null, savedTabRenderOptions(saved));
      resetTurnRailState();
      loadTurnRail({ reset: true });
      updateChrome();
      refreshHeaderData();
    }
    restoreTabScroll(id);
  } else {
    hideTurnRail();
    const cached = view.childMessages.get(id) ?? [];
    paintMessages(cached, id, savedTabRenderOptions(saved));
    restoreTabScroll(id);
    view.childPaintedId = id;
    view.childMessageVersions.set(id, JSON.stringify(cached));
    updateChrome();
    await loadChildSession(id);
  }
  renderChatTabs();
}

function renderActiveChat() {
  const fileTab = activeFileTab();
  if (view.activeTab === 'main') {
    paintMessages(view.mainMessages ?? []);
  } else if (fileTab) {
    hideTurnRail();
    renderFilePage(fileTab);
  } else {
    hideTurnRail();
    const messages = view.childMessages.get(view.activeTab) ?? [];
    paintMessages(messages, view.activeTab);
    view.childPaintedId = view.activeTab;
    view.childMessageVersions.set(view.activeTab, JSON.stringify(messages));
  }
  updateChrome();
  renderChatTabs();
  renderSuggestions();
}

function formatTokenCount(value) {
  const count = Math.max(0, Number(value) || 0);
  if (count >= 1_000_000) {
    return `${(count / 1_000_000).toFixed(1).replace(/\.0$/, '')}M`;
  }
  if (count >= 10_000) return `${Math.round(count / 1000)}K`;
  if (count >= 1000) return `${(count / 1000).toFixed(1).replace(/\.0$/, '')}K`;
  return String(Math.round(count));
}

function formatTokenUnit(value) {
  const count = Math.max(0, Number(value) || 0);
  if (count === 0) return '0K';
  if (count >= 999_500) {
    return `${(count / 1_000_000).toFixed(1).replace(/\.0$/, '')}M`;
  }
  const k = count / 1000;
  if (k < 1) return `${Math.max(0.01, k).toFixed(2).replace(/\.?0+$/, '')}K`;
  if (k < 10) return `${k.toFixed(1).replace(/\.0$/, '')}K`;
  return `${Math.round(k)}K`;
}

// 缓存命中率固定保留 2 位小数；只要仍有未命中，最高显示 99.99%，避免显示成 100.00%。
function formatCacheHitPercent(hit, total) {
  if (!(total > 0)) return '0.00';
  const missed = Math.max(0, total - hit);
  if (missed === 0) return '100.00';
  const percent = Math.max(0, Math.min(100, (Number(hit) / total) * 100));
  return Math.min(99.99, percent).toFixed(2);
}

function cacheHitSummary(usage) {
  if (!usage) return null;
  const hit = Math.max(0, Number(usage.cache_hit_tokens) || 0);
  const miss = Math.max(0, Number(usage.cache_miss_tokens) || 0);
  const input = Math.max(0, Number(usage.input_tokens) || 0);
  const total = hit + miss || input;
  if (!total) return null;
  return { hit, total, percent: formatCacheHitPercent(hit, total) };
}

// “消耗”= 输入（含缓存命中）+ 输出，即提供方返回的 total_tokens；缺失时按 input + output 兜底。
function consumedTokenCount(usage) {
  const total = Math.max(0, Number(usage?.total_tokens) || 0);
  if (total > 0) return total;
  const input = Math.max(0, Number(usage?.input_tokens) || 0);
  const output = Math.max(0, Number(usage?.output_tokens) || 0);
  return input + output;
}

function uncachedInputTokens(usage) {
  const input = Math.max(0, Number(usage?.input_tokens) || 0);
  const hit = Math.max(0, Number(usage?.cache_hit_tokens) || 0);
  return Math.max(0, input - hit);
}

function tokenUsageBreakdown(usage) {
  return `未命中入 ${formatTokenUnit(uncachedInputTokens(usage))} / 出 ${formatTokenUnit(Number(usage?.output_tokens) || 0)} / 已命中 ${formatTokenUnit(Number(usage?.cache_hit_tokens) || 0)}`;
}

function formatElapsedDuration(ms) {
  const total = Math.max(1, Math.floor(Math.max(0, Number(ms) || 0) / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = total % 60;
  const parts = [];
  if (hours > 0) parts.push(`${hours} 小时`);
  if (total >= 60) parts.push(`${minutes} 分`);
  parts.push(`${seconds} 秒`);
  return parts.join(' ');
}

function runningStatusText() {
  const started = Number(view.turnStartedAt);
  if (!Number.isFinite(started) || started <= 0) return '思考中…';
  return `用时 ${formatElapsedDuration(Date.now() - started)} …`;
}

function updateRunningStatusLabel(node) {
  const label = node?.querySelector('.agent-running-status-text');
  if (label) label.textContent = runningStatusText();
}

// 对齐 DSH：在运行中回合末尾显示已用时间，图标与过程分组左侧箭头对齐。
function syncRunningStatus() {
  const tail = view.virtualList?.tail;
  const visible = view.running && view.activeTab === 'main' && Boolean(tail);
  if (!visible) {
    if (view.runningStatus?.isConnected) view.runningStatus.remove();
    view.runningStatus = null;
    return;
  }
  const started = Number(view.turnStartedAt);
  if (!Number.isFinite(started) || started <= 0) view.turnStartedAt = Date.now();
  let node = view.runningStatus;
  if (!node || !node.isConnected || node.parentElement !== tail) {
    if (node?.isConnected) node.remove();
    node = document.createElement('div');
    node.className = 'agent-running-status';
    node.setAttribute('role', 'status');
    node.setAttribute('aria-live', 'polite');
    node.setAttribute('aria-atomic', 'true');
    const icon = document.createElement('span');
    icon.className = 'agent-running-status-icon';
    icon.append(iconSvg('clock', 12));
    const label = document.createElement('span');
    label.className = 'agent-running-status-text';
    node.append(icon, label);
    view.runningStatus = node;
  }
  updateRunningStatusLabel(node);
  tail.append(node);
}

const CONTEXT_MAINTENANCE_LABELS = {
  tool_result_pruned: '工具结果已修剪',
  tool_result_spilled: '工具结果已写入 spill',
  tool_result_deduped: '重复工具结果已省略',
  summary_retry: '摘要重试',
  summary_recovered: '摘要恢复成功',
  summary_degraded: '摘要降级',
  overflow_recovery: '溢出恢复',
  active_state_reattached: '活跃状态已重挂',
  new_session_advised: '建议新建会话',
};

function contextMaintenanceLabel(kind) {
  return CONTEXT_MAINTENANCE_LABELS[kind] || kind || '上下文维护';
}

function contextMaintenanceLine(event) {
  const label = contextMaintenanceLabel(event?.kind);
  const detail = event?.detail ? `：${event.detail}` : '';
  const metrics = [];
  if (event?.tokens_before != null && event?.tokens_after != null) {
    metrics.push(`tokens ${event.tokens_before} → ${event.tokens_after}`);
  }
  if (event?.chars_before != null && event?.chars_after != null) {
    metrics.push(`${event.chars_before} → ${event.chars_after} 字符`);
  }
  if (event?.spill_path) metrics.push(`spill ${event.spill_path}`);
  return `上下文维护：${label}${detail}${metrics.length ? `（${metrics.join('；')}）` : ''}`;
}

function applyContextUsage(data) {
  if (!data || typeof data !== 'object') return;
  if (data.context_tokens !== undefined) {
    view.contextTokens = Number(data.context_tokens) || 0;
  }
  if (data.context_window !== undefined) {
    view.contextWindow = Number(data.context_window) || 0;
  }
  if (data.compaction_threshold !== undefined) {
    view.compactionThreshold = Number(data.compaction_threshold) || 0;
  }
  updateSidebarUsage();
}

async function refreshContextUsage() {
  try {
    const raw = await ui.invoke('status', {}, { timeoutMs: 10000 });
    const data = JSON.parse(raw);
    if (data.session_id && view.sessionId && data.session_id !== view.sessionId) return;
    if (!(Number(data.context_window) > 0)) return;
    applyContextUsage(data);
  } catch {
    // 状态暂不可达时保留已有计量显示。
  }
}

let usageDom = null;

function usageRow(label, value, detail = '') {
  const row = document.createElement('div');
  row.className = 'agent-usage-row';
  const labelNode = document.createElement('span');
  labelNode.className = 'agent-usage-row-label';
  labelNode.textContent = label;
  const valueNode = document.createElement('span');
  valueNode.className = 'agent-usage-row-value';
  valueNode.textContent = value;
  if (detail) {
    const detailNode = document.createElement('span');
    detailNode.className = 'agent-usage-row-detail';
    detailNode.textContent = detail;
    valueNode.append(detailNode);
  }
  row.append(labelNode, valueNode);
  return row;
}

function ensureUsageModal() {
  if (usageDom?.overlay?.isConnected) return usageDom;
  const overlay = document.createElement('div');
  overlay.className = 'agent-settings-overlay agent-usage-overlay';
  overlay.hidden = true;
  const card = document.createElement('div');
  card.className = 'agent-usage-dialog';
  card.setAttribute('role', 'dialog');
  card.setAttribute('aria-modal', 'true');
  card.setAttribute('aria-label', '上下文用量');
  const header = document.createElement('div');
  header.className = 'agent-usage-header';
  const title = document.createElement('div');
  title.className = 'agent-usage-title';
  title.append(iconSvg('target', 16), document.createTextNode('上下文用量'));
  const close = settingsActionButton('close', '关闭上下文用量', closeUsageModal);
  header.append(title, close);
  const body = document.createElement('div');
  body.className = 'agent-usage-body';
  card.append(header, body);
  overlay.append(card);
  document.body.append(overlay);
  overlay.addEventListener('click', (event) => {
    if (event.target === overlay) closeUsageModal();
  });
  document.addEventListener('keydown', (event) => {
    if (
      event.key === 'Escape' &&
      !overlay.hidden &&
      !document.querySelector('.agent-dialog-overlay')
    ) {
      closeUsageModal();
    }
  });
  usageDom = { overlay, card, body };
  return usageDom;
}

function renderUsageModal() {
  if (!usageDom || usageDom.overlay.hidden) return;
  const body = usageDom.body;
  body.replaceChildren();
  const windowSize = Number(view.contextWindow) || 0;
  const tokens = Math.max(0, Number(view.contextTokens) || 0);
  if (!windowSize) {
    const empty = document.createElement('div');
    empty.className = 'agent-usage-empty';
    empty.textContent = '上下文占用数据加载中…';
    body.append(empty);
    return;
  }
  const percent = Math.round((tokens / windowSize) * 100);
  const threshold = Math.max(0, Number(view.compactionThreshold) || 0);
  const thresholdPercent = threshold > 0 ? Math.round((threshold / windowSize) * 100) : 0;
  const usage = view.usage;
  const cache = cacheHitSummary(usage);
  const hero = document.createElement('div');
  hero.className = 'agent-usage-hero';
  const headline = document.createElement('div');
  headline.className = 'agent-usage-headline';
  const percentNode = document.createElement('span');
  percentNode.className = 'agent-usage-percent';
  percentNode.textContent = `${percent}%`;
  const figures = document.createElement('span');
  figures.className = 'agent-usage-figures';
  figures.textContent = `${formatTokenCount(tokens)} / ${formatTokenCount(windowSize)} tokens`;
  headline.append(percentNode, figures);
  const bar = document.createElement('div');
  bar.className = 'agent-usage-bar';
  const fill = document.createElement('span');
  fill.style.width = `${Math.min(100, Math.max(0, percent))}%`;
  bar.append(fill);
  hero.append(headline, bar);
  body.append(hero);
  const rows = document.createElement('div');
  rows.className = 'agent-usage-rows';
  rows.append(
    usageRow(
      '自动压缩阈值',
      threshold > 0 ? `${thresholdPercent}%` : '未配置',
      threshold > 0 ? formatTokenCount(threshold) : '',
    ),
    usageRow(
      '累计用量',
      usage ? formatTokenUnit(consumedTokenCount(usage)) : '0',
      usage ? tokenUsageBreakdown(usage) : '',
    ),
    usageRow(
      '缓存命中',
      cache ? `${cache.percent}%` : '—',
      cache ? `${formatTokenCount(cache.hit)} / ${formatTokenCount(cache.total)}` : '',
    ),
  );
  body.append(rows);
  const foot = document.createElement('div');
  foot.className = 'agent-usage-foot';
  const lastMaintenance = view.contextMaintenance?.length
    ? view.contextMaintenance[view.contextMaintenance.length - 1]
    : null;
  const maintenanceText = lastMaintenance
    ? `最近维护：${contextMaintenanceLabel(lastMaintenance.kind)}`
    : '最近维护：暂无';
  const savings = view.contextSavings;
  const savingsText =
    savings && Number(savings.events) > 0
      ? `累计节省 ${formatTokenCount(Math.max(0, Number(savings.saved_tokens) || 0))} tokens`
      : '';
  foot.textContent = savingsText ? `${maintenanceText} · ${savingsText}` : maintenanceText;
  if (lastMaintenance) {
    foot.title = contextMaintenanceLine(lastMaintenance);
  }
  body.append(foot);
}

function openUsageModal() {
  const dom = ensureUsageModal();
  dom.overlay.hidden = false;
  renderUsageModal();
}

function closeUsageModal() {
  if (usageDom) usageDom.overlay.hidden = true;
}

function updateSidebarUsage() {
  const node = view.composerUi?.usage;
  if (!node) return;
  const windowSize = Number(view.contextWindow) || 0;
  const tokens = Math.max(0, Number(view.contextTokens) || 0);
  const threshold = Math.max(0, Number(view.compactionThreshold) || 0);
  node.hidden = view.activeTab !== 'main';
  node.disabled = false;
  node.removeAttribute('title');
  node.setAttribute('aria-label', '查看上下文用量');
  if (!windowSize) {
    node.textContent = '—';
    node.classList.remove('warn', 'danger');
    renderUsageModal();
    return;
  }
  const percent = Math.round((tokens / windowSize) * 100);
  node.textContent = `上下文 ${percent}% · ${formatTokenCount(tokens)}/${formatTokenCount(windowSize)}`;
  node.classList.toggle('warn', threshold > 0 && tokens >= threshold * 0.85 && tokens < threshold);
  node.classList.toggle('danger', threshold > 0 && tokens >= threshold);
  renderUsageModal();
}

const MOBILE_LAYOUT_QUERY = '(max-width: 760px)';

function isMobileLayout() {
  return (
    typeof window.matchMedia === 'function' &&
    window.matchMedia(MOBILE_LAYOUT_QUERY).matches
  );
}

function applyMobileLayout() {
  const mobile = isMobileLayout();
  const sidebarOpen = mobile && Boolean(view.mobileSidebarOpen);
  const composerOpen = !mobile || Boolean(view.mobileComposerOpen);
  document.body.classList.toggle('agent-mobile-sidebar-open', sidebarOpen);
  document.body.classList.toggle('agent-mobile-composer-open', composerOpen);
  const toggle = view.mobileUi?.toggle;
  if (toggle) {
    const title = sidebarOpen ? '隐藏工作区' : '显示工作区';
    toggle.replaceChildren(iconSvg(sidebarOpen ? 'close' : 'sidebar', 18));
    toggle.title = title;
    toggle.setAttribute('aria-label', title);
    toggle.setAttribute('aria-expanded', String(sidebarOpen));
  }
  if (view.mobileUi?.start) {
    view.mobileUi.start.disabled =
      view.activeTab !== 'main' || showsCreateSessionView();
  }
}

function ensureMobileUi() {
  if (view.mobileUi?.toggle?.isConnected) return view.mobileUi;
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'agent-mobile-sidebar-toggle';
  toggle.addEventListener('click', () => {
    view.mobileSidebarOpen = !view.mobileSidebarOpen;
    applyMobileLayout();
  });
  document.body.append(toggle);
  const main = byId('main');
  const bar = document.createElement('div');
  bar.className = 'agent-mobile-composer-bar';
  const start = document.createElement('button');
  start.type = 'button';
  start.className = 'agent-mobile-composer-trigger';
  start.append(iconSvg('edit', 15), document.createTextNode('开始输入'));
  start.addEventListener('click', () => {
    view.mobileComposerOpen = true;
    applyMobileLayout();
    const input = promptInput();
    if (input) {
      input.focus();
      autoSize(input);
    }
    if (view.followBottom !== false) scrollToBottom();
    updateScrollBottomButton();
    scheduleVirtualUpdate();
  });
  bar.append(start);
  if (main) main.append(bar);
  view.mobileUi = { toggle, bar, start };
  applyMobileLayout();
  return view.mobileUi;
}

function closeMobileSidebar() {
  if (!view.mobileSidebarOpen) return;
  view.mobileSidebarOpen = false;
  applyMobileLayout();
}

function collapseMobileComposer() {
  if (!view.mobileComposerOpen) return;
  view.mobileComposerOpen = false;
  hideSlashMenu();
  const input = promptInput();
  if (input && document.activeElement === input) input.blur();
  applyMobileLayout();
  updateScrollBottomButton();
  scheduleVirtualUpdate();
}

function showsCreateSessionView() {
  if (!view.selectedProject) return false;
  const current = view.sessions.find(
    (session) => session.id === view.sessionId || session.active,
  );
  return !current || current.project !== view.selectedProject;
}

function paintCreateSessionView() {
  destroyVirtualList();
  const container = messagesEl();
  if (!container) return;
  container.replaceChildren();
  container.classList.remove('agent-virtualized');
  const panel = document.createElement('div');
  panel.className = 'agent-create-session';
  const title = document.createElement('div');
  title.className = 'agent-create-session-title';
  title.textContent = '创建会话';
  const hint = document.createElement('div');
  hint.className = 'agent-create-session-hint';
  hint.textContent = `在项目“${view.selectedProject}”下创建新会话。`;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'agent-create-session-button';
  button.textContent = '创建会话';
  button.addEventListener('click', () => newSession());
  panel.append(title, hint, button);
  container.append(panel);
  resetTurnRailState();
}

function renderSelectedProjectContent() {
  if (showsCreateSessionView()) {
    paintCreateSessionView();
  } else if (view.activeTab === 'main') {
    paintMessages(view.mainMessages ?? []);
    resetTurnRailState();
  } else {
    renderActiveChat();
  }
  updateChrome();
}

let projectSelectSeq = 0;
function selectProject(name) {
  const previous = view.selectedProject;
  const seq = ++projectSelectSeq;
  view.selectedProject = name;
  revealSelectedProjectSession();
  renderSelectedProjectContent();
  ui.invoke('project_select', { name }, { timeoutMs: 15000 }).catch((error) => {
    if (seq === projectSelectSeq) {
      view.selectedProject = previous;
      renderSelectedProjectContent();
    }
    showError(`选择项目失败：${error.message ?? error}`);
  });
}

function updateChrome() {
  const active = view.sessions.find((session) => session.id === view.sessionId);
  const fileActive = activeFileTab();
  const childActive = view.activeTab !== 'main' && !fileActive;
  const readonlyActive = view.activeTab !== 'main';
  const createSessionView = showsCreateSessionView();
  document.body.classList.toggle('agent-file-tab-active', Boolean(fileActive));
  document.body.classList.toggle('agent-create-session-active', createSessionView);
  const childTitle = childActive
    ? view.childTitles.get(view.activeTab) ||
      view.childTabs.find((tab) => tab.id === view.activeTab)?.title ||
      '子会话'
    : '';
  setText('workspace_value', view.workspace || '（未配置）');
  const providerLabel = view.modelSelection?.provider;
  const effortLabel = view.modelSelection?.reasoning_effort;
  const modelLine = view.model
    ? `${providerLabel ? `${providerLabel} / ` : ''}${view.model}${effortLabel ? ` · ${effortLabel}` : ''}${view.apiKeySource === 'missing' ? ' · 未配置 Key' : ''}`
    : '';
  setText('model_value', modelLine);
  if (view.usage) {
    const cache = cacheHitSummary(view.usage);
    setText(
      'usage_value',
      `tokens ${consumedTokenCount(view.usage)} · 未命中入 ${uncachedInputTokens(view.usage)} / 出 ${view.usage.output_tokens ?? 0}${cache ? ` · 缓存命中 ${cache.percent}%` : ''}`,
    );
  } else {
    setText('usage_value', '');
  }
  setText(
    'session_title',
    createSessionView
      ? '创建会话'
      : fileActive
        ? fileActive.name || baseName(fileActive.path)
        : childActive
          ? childTitle
          : active?.title || (view.sessionId ? '会话' : '新会话'),
  );
  setText(
    'status_text',
    createSessionView
      ? `项目：${view.selectedProject}`
      : fileActive
        ? '文件预览'
        : childActive
          ? '子会话 · 只读'
          : view.running
            ? view.cancelling
              ? '停止中…'
              : view.queuedPrompts?.length
                ? `运行中… · 已排队 ${view.queuedPrompts.length}`
                : '运行中…'
            : view.apiKeySource === 'missing'
              ? '就绪 · 未配置 API Key'
              : '就绪',
  );
  const compact = byId('compact_button');
  const newSession = byId('new_session');
  const input = promptInput();
  if (input) {
    input.disabled = readonlyActive || createSessionView;
    input.placeholder = createSessionView
      ? '请先创建或选择会话'
      : fileActive
        ? '文件预览标签页，切回主会话后可继续输入'
        : childActive
          ? '子会话为只读视图，切回主会话后可继续输入'
          : view.running
            ? '运行中：发送会进入待发送队列，可在队列中点击插话'
            : '输入指令，Enter 发送，Shift+Enter 换行';
  }
  if (readonlyActive || createSessionView) hideSlashMenu();
  if (compact) compact.disabled = view.running || readonlyActive || createSessionView;
  if (newSession) newSession.disabled = false;
  updateHeaderControls();
  panelHost.setRegions(ensurePanelRegions());
  updateSidebarUsage();
  applyMobileLayout();
  renderChatTabs();
  renderSessions();
  renderComposerToolbar();
  syncRunningStatus();
}

function makeActionButton(icon, title, handler, disabled = false) {
  const button = setIconButton(document.createElement('button'), icon, title);
  button.classList.add('agent-session-action');
  button.disabled = disabled;
  button.addEventListener('click', (event) => {
    event.stopPropagation();
    handler();
  });
  return button;
}

async function rewindTurn(turn) {
  if (view.running) throw new Error('当前会话正在运行，请先停止或等待完成');
  await ui.invoke(
    'session_rewind',
    { session_id: view.sessionId, turn },
    { timeoutMs: 30000 },
  );
  view.stream = null;
  await refresh();
}

function togglePinSession(session) {
  if (view.running) return;
  ui.invoke(
    'session_pin',
    { session_id: session.id, pinned: !session.pinned },
    { timeoutMs: 15000 },
  )
    .then(() => refresh())
    .catch((error) => showError(`置顶会话失败：${error.message ?? error}`));
}

async function forkSession(session) {
  if (view.running) return;
  try {
    await ui.invoke('session_fork', { session_id: session.id }, { timeoutMs: 60000 });
    view.stream = null;
    await refresh();
  } catch (error) {
    showError(`分叉会话失败：${error.message ?? error}`);
  }
}

async function copySessionId(session, button) {
  try {
    await navigator.clipboard.writeText(session.id);
    if (button) {
      button.replaceChildren(iconSvg('check', 14));
      button.title = '已复制会话 ID';
      button.setAttribute('aria-label', '已复制会话 ID');
      window.setTimeout(() => {
        if (!button.isConnected) return;
        button.replaceChildren(iconSvg('copy', 14));
        button.title = '复制会话 ID';
        button.setAttribute('aria-label', '复制会话 ID');
      }, 1200);
    }
  } catch {
    showError('复制会话 ID 失败');
  }
}

function closeSessionMenu() {
  if (view.sessionMenu) {
    view.sessionMenu.remove();
    view.sessionMenu = null;
  }
  if (view.sessionMenuCleanup) {
    view.sessionMenuCleanup();
    view.sessionMenuCleanup = null;
  }
}

function openSessionMenu(anchor, session) {
  closeSessionMenu();
  const menu = document.createElement('div');
  menu.className = 'agent-session-menu';
  menu.setAttribute('role', 'menu');
  const item = (icon, label, handler, { active = false, disabled = false } = {}) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-session-menu-item${active ? ' active' : ''}`;
    button.setAttribute('role', 'menuitem');
    button.disabled = disabled;
    const text = document.createElement('span');
    text.textContent = label;
    button.append(iconSvg(icon, 13), text);
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      closeSessionMenu();
      handler();
    });
    return button;
  };
  menu.append(
    item(
      'pin',
      session.pinned ? '取消置顶会话' : '置顶会话',
      () => togglePinSession(session),
      { active: session.pinned, disabled: view.running },
    ),
    item('fork', '分叉会话', () => forkSession(session), { disabled: view.running }),
    item('copy', '复制会话 ID', () => copySessionId(session)),
  );
  document.body.append(menu);
  const rect = anchor.getBoundingClientRect();
  const width = menu.offsetWidth || 140;
  const height = menu.offsetHeight || 104;
  let left = rect.right - width;
  let top = rect.bottom + 4;
  if (left < 8) left = 8;
  if (left + width > window.innerWidth - 8) left = window.innerWidth - width - 8;
  if (top + height > window.innerHeight - 8) top = rect.top - height - 4;
  menu.style.left = `${Math.max(8, left)}px`;
  menu.style.top = `${Math.max(8, top)}px`;
  view.sessionMenu = menu;
  const onDocumentClick = () => closeSessionMenu();
  const onKeydown = (event) => {
    if (event.key === 'Escape') closeSessionMenu();
  };
  document.addEventListener('click', onDocumentClick);
  document.addEventListener('keydown', onKeydown);
  view.sessionMenuCleanup = () => {
    document.removeEventListener('click', onDocumentClick);
    document.removeEventListener('keydown', onKeydown);
  };
}

function destroyAtMenu() {
  if (view.atMenu) {
    view.atMenu.remove();
    view.atMenu = null;
  }
  if (view.atMenuCleanup) {
    view.atMenuCleanup();
    view.atMenuCleanup = null;
  }
  view.atMenuFiles = [];
  view.atMenuIndex = 0;
}

function closeAtMenu() {
  if (view.atMenuTimer !== null && view.atMenuTimer !== undefined) {
    window.clearTimeout(view.atMenuTimer);
    view.atMenuTimer = null;
  }
  view.atMenuRequest = (view.atMenuRequest ?? 0) + 1;
  view.atMenuToken = null;
  destroyAtMenu();
}

function currentAtToken(input) {
  if (!input) return null;
  const value = input.value ?? '';
  const cursor = input.selectionStart ?? value.length;
  const before = value.slice(0, cursor);
  const match = /(?:^|\s)@([^\s@]*)$/.exec(before);
  if (!match) return null;
  const query = match[1];
  return {
    start: cursor - query.length - 1,
    end: cursor,
    query,
  };
}

function updateAtSelection() {
  const menu = view.atMenu;
  if (!menu) return;
  const buttons = [...menu.querySelectorAll('button')];
  buttons.forEach((button, index) => {
    button.classList.toggle('selected', index === view.atMenuIndex);
  });
  const current = buttons[view.atMenuIndex];
  if (current?.scrollIntoView) {
    current.scrollIntoView({ block: 'nearest' });
  }
}

function insertAtReference(file) {
  const input = promptInput();
  if (!input) return;
  const insert = `@${file} `;
  const value = input.value;
  let start = input.selectionStart ?? value.length;
  let end = input.selectionEnd ?? value.length;
  const token = view.atMenuToken;
  if (
    token &&
    token.start >= 0 &&
    token.end <= value.length &&
    value.slice(token.start, token.end).startsWith('@')
  ) {
    start = token.start;
    end = token.end;
  }
  input.value = `${value.slice(0, start)}${insert}${value.slice(end)}`;
  const position = start + insert.length;
  input.focus();
  input.setSelectionRange(position, position);
  autoSize(input);
  input.dispatchEvent(new Event('input', { bubbles: true }));
}

async function openAtMenu(anchor, query = '') {
  const request = (view.atMenuRequest = (view.atMenuRequest ?? 0) + 1);
  destroyAtMenu();
  try {
    const raw = await ui.invoke(
      'file_suggest',
      { query },
      { timeoutMs: 15000 },
    );
    if (view.atMenuRequest !== request) return;
    const data = JSON.parse(raw);
    const files = Array.isArray(data.files) ? data.files : [];
    const menu = document.createElement('div');
    menu.className = 'agent-at-menu';
    if (files.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-at-empty';
      empty.textContent = query ? '没有匹配的文件' : '工作区暂无可引用文件';
      menu.append(empty);
    } else {
      files.forEach((file, index) => {
        const button = document.createElement('button');
        button.type = 'button';
        button.textContent = `@${file}`;
        button.addEventListener('click', (event) => {
          event.stopPropagation();
          view.atMenuIndex = index;
          insertAtReference(file);
          closeAtMenu();
        });
        menu.append(button);
      });
    }
    document.body.append(menu);
    const rect = anchor.getBoundingClientRect();
    const width = menu.offsetWidth || 280;
    const height = menu.offsetHeight || 220;
    let left = rect.left;
    if (left + width > window.innerWidth - 8) left = window.innerWidth - width - 8;
    let top = rect.top - height - 6;
    if (top < 8) top = rect.bottom + 6;
    menu.style.left = `${Math.max(8, left)}px`;
    menu.style.top = `${Math.max(8, top)}px`;
    view.atMenu = menu;
    view.atMenuFiles = files;
    view.atMenuIndex = 0;
    updateAtSelection();
    const onDocumentClick = () => closeAtMenu();
    const onKeydown = (event) => {
      if (event.key === 'Escape') closeAtMenu();
    };
    document.addEventListener('click', onDocumentClick);
    document.addEventListener('keydown', onKeydown);
    view.atMenuCleanup = () => {
      document.removeEventListener('click', onDocumentClick);
      document.removeEventListener('keydown', onKeydown);
    };
  } catch (error) {
    if (view.atMenuRequest === request) {
      showError(`读取工作区文件失败：${error.message ?? error}`);
    }
  }
}

function updateAtMenu() {
  const input = promptInput();
  if (!input || input.disabled || view.activeTab !== 'main') {
    closeAtMenu();
    return;
  }
  const token = currentAtToken(input);
  if (!token) {
    closeAtMenu();
    return;
  }
  view.atMenuToken = token;
  const anchor = view.composerUi?.at || input;
  if (view.atMenuTimer !== null && view.atMenuTimer !== undefined) {
    window.clearTimeout(view.atMenuTimer);
  }
  const scheduled = { start: token.start, end: token.end, query: token.query };
  view.atMenuTimer = window.setTimeout(() => {
    view.atMenuTimer = null;
    const current = currentAtToken(promptInput());
    if (
      !current ||
      current.start !== scheduled.start ||
      current.end !== scheduled.end ||
      current.query !== scheduled.query
    ) {
      return;
    }
    view.atMenuToken = current;
    openAtMenu(anchor, current.query);
  }, 120);
}

function handleAtKeydown(event) {
  if (!view.atMenu) return false;
  if (event.key === 'Escape') {
    event.preventDefault();
    closeAtMenu();
    return true;
  }
  if (!view.atMenuToken) return false;
  const files = view.atMenuFiles ?? [];
  if (files.length === 0) return false;
  if (event.key === 'ArrowDown') {
    event.preventDefault();
    view.atMenuIndex = (view.atMenuIndex + 1) % files.length;
    updateAtSelection();
    return true;
  }
  if (event.key === 'ArrowUp') {
    event.preventDefault();
    view.atMenuIndex = (view.atMenuIndex - 1 + files.length) % files.length;
    updateAtSelection();
    return true;
  }
  if (event.key === 'Enter' || event.key === 'Tab') {
    event.preventDefault();
    const file = files[view.atMenuIndex] ?? files[0];
    if (file) {
      insertAtReference(file);
      closeAtMenu();
    }
    return true;
  }
  return false;
}

function appendSearchHighlight(parent, text, query) {
  const value = String(text ?? '');
  const needle = String(query ?? '').trim();
  if (!needle) {
    parent.append(document.createTextNode(value));
    return;
  }
  const lower = value.toLowerCase();
  const lowerNeedle = needle.toLowerCase();
  let index = 0;
  while (index < value.length) {
    const found = lower.indexOf(lowerNeedle, index);
    if (found < 0) {
      parent.append(document.createTextNode(value.slice(index)));
      break;
    }
    if (found > index) {
      parent.append(document.createTextNode(value.slice(index, found)));
    }
    const mark = document.createElement('mark');
    mark.className = 'agent-search-match';
    mark.textContent = value.slice(found, found + needle.length);
    parent.append(mark);
    index = found + needle.length;
  }
}

function renderSearchResults(container, results, query = '') {
  container.replaceChildren();
  if (!results || results.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'agent-session-empty';
    empty.textContent = '没有匹配的会话';
    container.append(empty);
    return;
  }
  for (const result of results) {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'agent-search-row';
    row.title = result.workspace || '';
    const title = document.createElement('span');
    title.className = 'agent-search-title';
    appendSearchHighlight(title, result.title || '新会话', query);
    const snippet = document.createElement('span');
    snippet.className = 'agent-search-snippet';
    appendSearchHighlight(snippet, result.snippet || '', query);
    const meta = document.createElement('span');
    meta.className = 'agent-search-meta';
    meta.textContent = [
      result.project || '未分组',
      result.archived ? '已归档' : '',
      result.pinned ? '已置顶' : '',
      result.matched_in === 'title' ? '标题匹配' : '内容匹配',
    ]
      .filter(Boolean)
      .join(' · ');
    row.append(title, snippet, meta);
    row.addEventListener('click', () => {
      const query = (view.sessionQuery || '').trim();
      const turn = Number(result.turn) > 0 ? Number(result.turn) : null;
      if (result.id === view.sessionId && !showsCreateSessionView()) {
        closeMobileSidebar();
        locateSearchMatch(turn, query);
        return;
      }
      switchSession(result.id, { turn, query });
    });
    container.append(row);
  }
}

function renderSessions() {
  const list = sessionList();
  if (!list) return;
  list.replaceChildren();
  const workspaceHeader = document.createElement('div');
  workspaceHeader.className = 'agent-workspace-header';
  const workspaceTitle = document.createElement('span');
  workspaceTitle.className = 'agent-workspace-title';
  workspaceTitle.textContent = '工作区';
  const workspaceActions = document.createElement('span');
  workspaceActions.className = 'agent-workspace-actions';
  const searchButton = setIconButton(document.createElement('button'), 'search', '搜索会话');
  searchButton.classList.add('agent-workspace-action');
  searchButton.addEventListener('click', () => {
    view.searchOpen = !view.searchOpen;
    if (!view.searchOpen) {
      window.clearTimeout(view.sessionSearchTimer);
      view.sessionQuery = '';
      view.sessionSearchResults = null;
    }
    renderSessions();
    if (view.searchOpen) {
      sessionList()?.querySelector('.agent-session-search-input')?.focus();
    }
  });
  const openProjectButton = setIconButton(document.createElement('button'), 'folderOpen', '打开项目');
  openProjectButton.classList.add('agent-workspace-action');
  openProjectButton.addEventListener('click', projectController.openProject);
  const newProjectButton = setIconButton(document.createElement('button'), 'folderPlus', '新建项目');
  newProjectButton.classList.add('agent-workspace-action');
  newProjectButton.addEventListener('click', projectController.createProject);
  workspaceActions.append(searchButton, openProjectButton, newProjectButton);
  workspaceHeader.append(workspaceTitle, workspaceActions);
  list.append(workspaceHeader);

  let searchWrap = null;
  if (view.searchOpen) {
    searchWrap = document.createElement('div');
    searchWrap.className = 'agent-session-search';
    const searchInput = document.createElement('input');
    searchInput.type = 'text';
    searchInput.inputMode = 'search';
    searchInput.className = 'agent-session-search-input';
    searchInput.placeholder = '搜索会话标题或内容';
    searchInput.setAttribute('aria-label', '搜索会话标题或内容');
    searchInput.value = view.sessionQuery || '';
    const searchClear = setIconButton(document.createElement('button'), 'close', '清除搜索');
    searchClear.classList.add('agent-session-search-clear');
    searchClear.hidden = !searchInput.value.trim();
    searchWrap.append(searchInput, searchClear);
    list.append(searchWrap);
  }
  const groupsBox = document.createElement('div');
  groupsBox.className = 'agent-session-groups';
  const resultsBox = document.createElement('div');
  resultsBox.className = 'agent-search-results';
  resultsBox.hidden = true;
  list.append(groupsBox, resultsBox);
  if (view.searchOpen) {
    const initialQuery = (view.sessionQuery || '').trim();
    if (initialQuery) {
      groupsBox.hidden = true;
      resultsBox.hidden = false;
      if (Array.isArray(view.sessionSearchResults)) {
        renderSearchResults(resultsBox, view.sessionSearchResults, initialQuery);
      } else {
        const loading = document.createElement('div');
        loading.className = 'agent-session-empty';
        loading.textContent = '搜索中…';
        resultsBox.append(loading);
        runSearch(initialQuery);
      }
    }
  }

  const searchInput = searchWrap?.querySelector('.agent-session-search-input');
  const searchClear = searchWrap?.querySelector('.agent-session-search-clear');
  const runSearch = async (query) => {
    try {
      const raw = await ui.invoke('session_search', { query }, { timeoutMs: 30000 });
      const data = JSON.parse(raw);
      if ((view.sessionQuery || '').trim() !== query) return;
      view.sessionSearchResults = data.sessions ?? [];
      renderSearchResults(
        resultsBox,
        view.sessionSearchResults,
        (view.sessionQuery || '').trim(),
      );
    } catch (error) {
      resultsBox.replaceChildren();
      const node = document.createElement('div');
      node.className = 'agent-session-empty';
      node.textContent = `搜索失败：${error.message ?? error}`;
      resultsBox.append(node);
    }
  };

  searchInput?.addEventListener('input', () => {
    view.sessionQuery = searchInput.value;
    const query = searchInput.value.trim();
    searchClear.hidden = !query;
    window.clearTimeout(view.sessionSearchTimer);
    if (!query) {
      view.sessionSearchResults = null;
      resultsBox.hidden = true;
      resultsBox.replaceChildren();
      groupsBox.hidden = false;
      return;
    }
    groupsBox.hidden = true;
    resultsBox.hidden = false;
    resultsBox.replaceChildren();
    const loading = document.createElement('div');
    loading.className = 'agent-session-empty';
    loading.textContent = '搜索中…';
    resultsBox.append(loading);
    view.sessionSearchTimer = window.setTimeout(() => runSearch(query), 250);
  });
  searchClear?.addEventListener('click', () => {
    window.clearTimeout(view.sessionSearchTimer);
    view.sessionQuery = '';
    view.sessionSearchResults = null;
    searchInput.value = '';
    searchClear.hidden = true;
    resultsBox.hidden = true;
    resultsBox.replaceChildren();
    groupsBox.hidden = false;
    searchInput.focus();
  });

  const visible = view.sessions.filter((session) => view.showArchived || !session.archived);
  const knownProjects = new Set(view.projects.map((project) => project.name));
  const groups = view.projects.map((project) => ({
    name: project.name,
    path: project.path,
    count: project.session_count ?? 0,
    legacy: false,
    archivedCount: view.sessions.filter(
      (session) => session.archived && session.project === project.name,
    ).length,
    sessions: visible.filter((session) => session.project === project.name),
  }));
  const ungrouped = visible.filter(
    (session) => !session.project || !knownProjects.has(session.project),
  );
  if (ungrouped.length > 0) {
    groups.push({
      name: null,
      path: '根目录遗留会话',
      count: ungrouped.length,
      legacy: true,
      archivedCount: view.sessions.filter((session) => session.archived && !knownProjects.has(session.project)).length,
      sessions: ungrouped,
    });
  }
  if (groups.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'agent-session-empty';
    empty.textContent = view.sessions.length === 0 ? '暂无项目与会话' : '没有未归档会话';
    groupsBox.append(empty);
  }
  for (const group of groups) {
    const header = document.createElement('div');
    header.className = [
      'agent-project-row',
      !group.legacy && view.selectedProject === group.name ? 'active' : '',
      group.legacy ? 'legacy' : '',
    ]
      .filter(Boolean)
      .join(' ');
    const collapseKey = group.name ?? '\u0000ungrouped';
    const collapsed = view.collapsedProjects.has(collapseKey);
    const toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.className = 'agent-project-toggle';
    toggle.title = collapsed ? '展开分组' : '折叠分组';
    toggle.setAttribute('aria-expanded', String(!collapsed));
    toggle.setAttribute(
      'aria-label',
      collapsed ? `展开 ${group.name || '未分组'}` : `折叠 ${group.name || '未分组'}`,
    );
    toggle.replaceChildren(iconSvg('folder', 14));
    const toggleGroup = () => {
      if (view.collapsedProjects.has(collapseKey)) view.collapsedProjects.delete(collapseKey);
      else view.collapsedProjects.add(collapseKey);
      saveCollapsedProjects();
      renderSessions();
    };
    toggle.addEventListener('click', (event) => {
      event.stopPropagation();
      toggleGroup();
    });
    const name = document.createElement('span');
    name.className = 'agent-project-title';
    name.textContent = group.name || '未分组';
    name.title = `${group.path || '未分组'} · ${group.count} 个会话（单击展开/折叠会话列表）`;
    header.append(toggle, name);
    if (!group.legacy && group.archivedCount > 0) {
      const archiveTitle = view.showArchived
        ? `隐藏已归档 (${group.archivedCount})`
        : `显示已归档 (${group.archivedCount})`;
      const archiveButton = setIconButton(
        document.createElement('button'),
        'archive',
        archiveTitle,
      );
      archiveButton.classList.add('agent-project-archive');
      archiveButton.classList.toggle('active', view.showArchived);
      archiveButton.addEventListener('click', (event) => {
        event.stopPropagation();
        view.showArchived = !view.showArchived;
        renderSessions();
      });
      header.append(archiveButton);
    }
    if (!group.legacy) {
      const actions = document.createElement('span');
      actions.className = 'agent-project-actions';
      actions.append(
        makeActionButton(
          'folder',
          '打开项目文件夹',
          () => projectController.revealProject(group),
          !view.revealSupported,
        ),
        makeActionButton('edit', '重命名项目', () => projectController.renameProject(group), view.running),
        makeActionButton('handoff', '迁移工作空间', () => projectController.migrateProject(group), view.running),
        makeActionButton('trash', '删除项目', () => projectController.deleteProject(group), view.running),
      );
      header.append(actions);
    } else {
      const actions = document.createElement('span');
      actions.className = 'agent-project-actions';
      actions.append(
        makeActionButton(
          'handoff',
          '迁移工作空间',
          () => projectController.migrateUngrouped(group),
          view.running,
        ),
      );
      header.append(actions);
    }
    header.addEventListener('click', () => {
      if (group.legacy) {
        toggleGroup();
        return;
      }
      if (view.selectedProject !== group.name) {
        if (view.collapsedProjects.has(collapseKey)) {
          view.collapsedProjects.delete(collapseKey);
          saveCollapsedProjects();
        }
        selectProject(group.name);
        return;
      }
      if (showsCreateSessionView()) renderSelectedProjectContent();
      toggleGroup();
    });
    groupsBox.append(header);
    if (collapsed) continue;

    const rows = document.createElement('div');
    rows.className = 'agent-project-sessions';
    const groupKey = group.name ?? '\u0000ungrouped';
    const expanded = view.expandedProjects.has(groupKey);
    const shownSessions = expanded
      ? group.sessions
      : group.sessions.slice(0, SESSION_GROUP_LIMIT);
    for (const session of shownSessions) {
      const current = session.id === view.sessionId || session.active;
      const active =
        current &&
        (!view.selectedProject || session.project === view.selectedProject);
      const row = document.createElement('div');
      row.className = [
        'agent-session-row',
        active ? 'active' : '',
        session.archived ? 'archived' : '',
        session.pinned ? 'pinned' : '',
      ]
        .filter(Boolean)
        .join(' ');
      const top = document.createElement('div');
      top.className = 'agent-session-top';
      const running =
        Boolean(session.running) ||
        Number(session.running_subagents ?? 0) > 0 ||
        (current && view.running);
      let statusDot;
      if (running) {
        statusDot = document.createElement('span');
        statusDot.className = 'agent-session-waiting';
        statusDot.title = session.running ? '会话运行中' : '子会话运行中';
        const spinner = document.createElement('span');
        spinner.className = 'agent-session-spinner';
        statusDot.append(spinner);
      } else if (!current && view.unreadFailedSessions.has(String(session.id))) {
        statusDot = document.createElement('span');
        statusDot.className = 'agent-session-dot failed';
        statusDot.title = '运行失败，尚未查看';
      } else if (!current && view.unreadInterruptedSessions.has(String(session.id))) {
        statusDot = document.createElement('span');
        statusDot.className = 'agent-session-dot interrupted';
        statusDot.title = '运行已中止，尚未查看';
      } else if (!current && view.unreadDoneSessions.has(String(session.id))) {
        statusDot = document.createElement('span');
        statusDot.className = 'agent-session-dot done';
        statusDot.title = '运行已结束，尚未查看';
      } else {
        statusDot = document.createElement('span');
        statusDot.className = 'agent-session-dot idle';
      }
      const title = document.createElement('span');
      title.className = 'agent-session-title';
      title.textContent = session.title || '新会话';
      title.title = session.title || '新会话';
      const actions = document.createElement('span');
      actions.className = 'agent-session-actions';
      const moreButton = makeActionButton('more', '更多操作', () => {}, false);
      moreButton.setAttribute('aria-haspopup', 'menu');
      moreButton.addEventListener('click', (event) => {
        event.stopPropagation();
        openSessionMenu(moreButton, session);
      });
      actions.append(
        makeActionButton('edit', '重命名会话', () => renameSession(session), view.running),
        makeActionButton(
          'archive',
          session.archived ? '取消归档会话' : '归档会话',
          () => toggleArchive(session),
          view.running || current,
        ),
        makeActionButton('trash', '删除会话', () => deleteSession(session), view.running),
        moreButton,
      );
      top.append(statusDot, title, actions);
      const meta = document.createElement('span');
      meta.className = 'agent-session-meta';
      const metaParts = [];
      if (session.running) metaParts.push('运行中…');
      else if (Number(session.running_subagents ?? 0) > 0) metaParts.push('子会话运行中…');
      if (session.archived) metaParts.push('已归档');
      if (session.pinned) metaParts.push('已置顶');
      if (Number(session.subagent_count ?? 0) > 0) {
        metaParts.push(`子会话 ${session.subagent_count}`);
      }
      metaParts.push(formatSessionTime(session.last_user_at));
      meta.textContent = metaParts.join(' · ');
      row.append(top, meta);
      row.addEventListener('click', () => {
        if (session.id !== view.sessionId || !active) switchSession(session.id);
      });
      rows.append(row);
    }
    if (group.sessions.length === 0) {
      const emptyRow = document.createElement('div');
      emptyRow.className = 'agent-project-empty';
      emptyRow.textContent = '暂无会话';
      rows.append(emptyRow);
    }
    const hiddenCount = group.sessions.length - SESSION_GROUP_LIMIT;
    if (hiddenCount > 0) {
      const expandButton = document.createElement('button');
      expandButton.type = 'button';
      expandButton.className = 'agent-expand-toggle';
      expandButton.textContent = expanded
        ? '收起会话'
        : `展开其余 ${hiddenCount} 个会话`;
      expandButton.addEventListener('click', (event) => {
        event.stopPropagation();
        if (view.expandedProjects.has(groupKey)) {
          view.expandedProjects.delete(groupKey);
        } else {
          view.expandedProjects.add(groupKey);
        }
        saveExpandedProjects();
        renderSessions();
      });
      rows.append(expandButton);
    }
    groupsBox.append(rows);
  }
}

const TURN_RAIL_DEFAULT_LIMIT = 20;
const TURN_RAIL_MORE_LIMIT = 10;
let turnRailDom = null;

function ensureTurnRail() {
  if (turnRailDom?.nav?.isConnected) return turnRailDom;
  const main = byId('main');
  if (!main) return null;
  const nav = document.createElement('nav');
  nav.className = 'agent-turn-rail';
  nav.setAttribute('aria-label', '对话历史导航');
  nav.hidden = true;
  const inner = document.createElement('div');
  inner.className = 'agent-turn-rail-inner';
  const preview = document.createElement('div');
  preview.className = 'agent-turn-preview';
  preview.setAttribute('role', 'tooltip');
  preview.hidden = true;
  nav.append(inner, preview);
  main.append(nav);
  turnRailDom = { nav, inner, preview };
  nav.addEventListener('pointerenter', () => {
    view.turnRail.pointerInside = true;
  });
  nav.addEventListener('pointerleave', () => {
    view.turnRail.pointerInside = false;
    hideTurnPreview();
  });
  inner.addEventListener('pointerover', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) showTurnPreview(Number(mark.dataset.turn));
  });
  inner.addEventListener('pointerleave', hideTurnPreview);
  inner.addEventListener('focusin', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) showTurnPreview(Number(mark.dataset.turn));
  });
  inner.addEventListener('focusout', hideTurnPreview);
  inner.addEventListener('click', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) handleTurnMarkClick(mark);
  });
  inner.addEventListener('scroll', updateTurnRailFades, { passive: true });
  positionTurnRail();
  return turnRailDom;
}

function positionTurnRail() {
  const dom = turnRailDom;
  if (!dom) return;
  const scroll = byId('messages_scroll');
  const main = byId('main');
  if (!scroll || !main) return;
  const mainRect = main.getBoundingClientRect();
  const scrollRect = scroll.getBoundingClientRect();
  dom.nav.style.top = `${Math.max(0, scrollRect.top - mainRect.top + 32)}px`;
  dom.nav.style.height = `${Math.max(0, scrollRect.height - 64)}px`;
}

function hideTurnPreview() {
  const dom = turnRailDom;
  view.turnRail.previewTurn = null;
  if (!dom?.preview) return;
  dom.preview.hidden = true;
  dom.preview.replaceChildren();
}

function showTurnPreview(turnNumber) {
  const dom = turnRailDom;
  const turn = view.turnRail.turns.find((item) => item.turn === turnNumber);
  if (!dom || !turn) return;
  const { preview, inner, nav } = dom;
  view.turnRail.previewTurn = turnNumber;
  preview.replaceChildren();
  const prompt = document.createElement('div');
  prompt.className = 'agent-turn-preview-prompt';
  prompt.textContent = turn.prompt || `第 ${turn.turn} 轮`;
  preview.append(prompt);
  if (turn.response) {
    const response = document.createElement('div');
    response.className = 'agent-turn-preview-response';
    response.textContent = turn.response;
    preview.append(response);
  }
  preview.hidden = false;
  const mark = inner.querySelector(`.agent-turn-mark[data-turn="${turnNumber}"]`);
  if (!mark) return;
  const navRect = nav.getBoundingClientRect();
  const markRect = mark.getBoundingClientRect();
  const previewHeight = preview.offsetHeight || 100;
  const center = markRect.top + markRect.height / 2 - navRect.top;
  preview.style.top = `${Math.max(0, Math.min(center - previewHeight / 2, Math.max(0, navRect.height - previewHeight)))}px`;
}

function updateTurnRailFades() {
  const dom = turnRailDom;
  if (!dom) return;
  const { inner } = dom;
  inner.classList.toggle('fade-top', inner.scrollTop > 1);
  inner.classList.toggle(
    'fade-bottom',
    inner.scrollTop + inner.clientHeight < inner.scrollHeight - 1,
  );
}

function ensureTurnMarkVisible(turnNumber) {
  const dom = turnRailDom;
  if (!dom) return;
  const mark = dom.inner.querySelector(
    `.agent-turn-mark[data-turn="${turnNumber}"]`,
  );
  if (!mark) return;
  const top = mark.offsetTop;
  const bottom = top + mark.offsetHeight;
  const viewTop = dom.inner.scrollTop;
  const viewBottom = viewTop + dom.inner.clientHeight;
  if (top < viewTop) dom.inner.scrollTop = Math.max(0, top - 6);
  else if (bottom > viewBottom) dom.inner.scrollTop = bottom - dom.inner.clientHeight + 6;
  updateTurnRailFades();
}

function ensureActiveTurnMarkVisible() {
  const rail = view.turnRail;
  if (rail.activeTurn === null || rail.pointerInside) return;
  ensureTurnMarkVisible(rail.activeTurn);
}

function renderTurnRail() {
  const dom = ensureTurnRail();
  if (!dom) return;
  const { nav, inner } = dom;
  const rail = view.turnRail;
  positionTurnRail();
  const turns = rail.turns;
  const visible = turns.length >= 2;
  nav.hidden = !visible;
  if (!visible) {
    hideTurnPreview();
    inner.replaceChildren();
    return;
  }
  inner.replaceChildren();
  for (const turn of turns) {
    const mark = document.createElement('button');
    mark.type = 'button';
    mark.className = 'agent-turn-mark';
    mark.dataset.turn = String(turn.turn);
    const isOldest = turn.turn === turns[0].turn;
    if (turn.turn === rail.activeTurn) {
      mark.classList.add('is-active');
      mark.setAttribute('aria-current', 'true');
    }
    if (turn.turn === rail.busyTurn) {
      mark.classList.add('is-busy');
      mark.setAttribute('aria-busy', 'true');
    }
    if (rail.hasMore && isOldest) mark.classList.add('has-more');
    mark.setAttribute(
      'aria-label',
      rail.hasMore && isOldest
        ? `跳到第 ${turn.turn} 轮并加载更早的 ${TURN_RAIL_MORE_LIMIT} 轮`
        : `跳到第 ${turn.turn} 轮`,
    );
    inner.append(mark);
  }
  updateTurnRailFades();
  ensureActiveTurnMarkVisible();
  if (
    !rail.previewTurn ||
    !turns.some((turn) => turn.turn === rail.previewTurn)
  ) {
    hideTurnPreview();
  }
}

function updateActiveTurn() {
  const scroll = byId('messages_scroll');
  const container = messagesEl();
  if (!scroll || !container) return;
  let active = null;
  const vl = view.virtualList;
  if (vl && Array.isArray(vl.blocks) && vl.blocks.length > 0) {
    // 虚拟列表只挂载视口附近的块，快速滚动时旧挂载块的 DOM 位置会整体落在
    // 视口外，若按已挂载锚点计算会把当前轮次误判成旧视口末尾。这里直接按
    // 虚拟块偏移（与滚动容器同一坐标系）计算，挂载/卸载不影响结果。
    const nearBottom =
      scroll.scrollTop + scroll.clientHeight >= scroll.scrollHeight - 24;
    const validBlocks = [];
    for (let index = 0; index < vl.blocks.length; index += 1) {
      const block = vl.blocks[index];
      if (block && block.turnNumber != null) {
        validBlocks.push({
          turn: Number(block.turnNumber),
          top: Number(vl.offsets[index] ?? 0),
        });
      }
    }
    if (validBlocks.length > 0) {
      if (nearBottom) {
        active = validBlocks[validBlocks.length - 1].turn;
      } else {
        const threshold = scroll.scrollTop + Math.min(96, scroll.clientHeight * 0.3);
        active = validBlocks[0].turn;
        for (const block of validBlocks) {
          if (block.top <= threshold) active = block.turn;
          else break;
        }
      }
    }
  } else {
    const anchors = [...container.querySelectorAll('[data-agent-turn]')].sort(
      (left, right) =>
        Number(left.dataset.agentTurn) - Number(right.dataset.agentTurn),
    );
    if (anchors.length > 0) {
      const nearBottom =
        scroll.scrollTop + scroll.clientHeight >= scroll.scrollHeight - 24;
      if (nearBottom) {
        active = Number(anchors[anchors.length - 1].dataset.agentTurn);
      } else {
        const rect = scroll.getBoundingClientRect();
        const threshold = rect.top + Math.min(96, rect.height * 0.3);
        active = Number(anchors[0].dataset.agentTurn);
        for (const anchor of anchors) {
          if (anchor.getBoundingClientRect().top <= threshold) {
            active = Number(anchor.dataset.agentTurn);
          } else {
            break;
          }
        }
      }
    }
  }
  if (view.turnRail.activeTurn === active) return;
  view.turnRail.activeTurn = active;
  const dom = turnRailDom;
  if (dom) {
    dom.inner.querySelectorAll('.agent-turn-mark').forEach((mark) => {
      const current = Number(mark.dataset.turn) === active;
      mark.classList.toggle('is-active', current);
      if (current) mark.setAttribute('aria-current', 'true');
      else mark.removeAttribute('aria-current');
    });
  }
  ensureActiveTurnMarkVisible();
}

function scrollToTurn(turnNumber) {
  const scroll = byId('messages_scroll');
  const container = messagesEl();
  if (!scroll || !container) return false;
  const vl = view.virtualList;
  let anchor = null;
  if (vl) {
    const index = vl.blocks.findIndex((block) => block.userTurn === turnNumber);
    if (index < 0) return false;
    if (!vl.mounted.has(index)) mountVirtualBlock(vl, index);
    const el = vl.mounted.get(index);
    if (!el) return false;
    anchor = el.querySelector(`[data-agent-turn="${turnNumber}"]`);
    if (!anchor) return false;
    vl.stickToBottom = false;
  } else {
    anchor = container.querySelector(
      `[data-agent-turn="${turnNumber}"]`,
    );
    if (!anchor) return false;
  }
  view.followBottom = false;
  updateScrollBottomButton();
  const align = () => {
    if (!anchor?.isConnected) return false;
    if (view.virtualList !== vl) return false;
    const top =
      anchor.getBoundingClientRect().top -
      scroll.getBoundingClientRect().top;
    const delta = top - 16;
    if (Math.abs(delta) >= 0.5) {
      scroll.scrollTop = Math.max(0, scroll.scrollTop + delta);
    }
    return true;
  };
  align();
  scheduleVirtualUpdate();
  updateActiveTurn();
  // 虚拟列表在跳转后会异步挂载/测量目标附近的消息块，尺寸变化可能让目标位置漂移；
  // 连续几帧按真实几何位置重新对齐到用户消息开头（容器顶部 16px 内边距处）。
  const schedule =
    typeof requestAnimationFrame === 'function'
      ? requestAnimationFrame
      : (callback) => setTimeout(callback, 16);
  let frames = 0;
  const realign = () => {
    if (!align()) return;
    updateActiveTurn();
    frames += 1;
    if (frames < 4) schedule(realign);
  };
  schedule(realign);
  return true;
}

let historyEnsureInFlight = null;

function hasLoadedTurnUserMessage(turnNumber) {
  const vl = view.virtualList;
  if (vl) return vl.blocks.some((block) => block.userTurn === turnNumber);
  return Boolean(messagesEl()?.querySelector(`[data-agent-turn="${turnNumber}"]`));
}

async function ensureHistoryForTurn(turnNumber) {
  const sessionId = view.sessionId;
  const generation = view.historyGeneration;
  while (true) {
    if (view.sessionId !== sessionId || view.historyGeneration !== generation) {
      return;
    }
    if (hasLoadedTurnUserMessage(turnNumber)) return;
    if (view.mainMessagesOffset <= 0 || turnNumber > view.mainUserTurnsBefore) {
      return;
    }
    if (
      historyEnsureInFlight &&
      historyEnsureInFlight.sessionId === sessionId &&
      historyEnsureInFlight.generation === generation
    ) {
      await historyEnsureInFlight.promise.catch(() => {});
      continue;
    }
    if (historyEnsureInFlight) historyEnsureInFlight = null;
    if (view.historyLoading) {
      await new Promise((resolve) => setTimeout(resolve, 16));
      continue;
    }
    break;
  }
  const task = (async () => {
    let guard = 0;
    let previousQuestionOrdinals = null;
    while (
      view.mainMessagesOffset > 0 &&
      turnNumber <= view.mainUserTurnsBefore &&
      guard < 40
    ) {
      if (
        view.sessionId !== sessionId ||
        view.historyGeneration !== generation
      ) {
        return;
      }
      guard += 1;
      const start = Math.max(0, view.mainMessagesOffset - 80);
      const raw = await ui.invoke(
        'session_view',
        {
          session_id: sessionId,
          offset: start,
          limit: view.mainMessagesOffset - start,
        },
        { timeoutMs: 30000 },
      );
      if (
        view.sessionId !== sessionId ||
        view.historyGeneration !== generation
      ) {
        return;
      }
      const data = JSON.parse(raw);
      const older = Array.isArray(data.messages) ? data.messages : [];
      if (older.length === 0) break;
      previousQuestionOrdinals = data.question_ordinals ?? previousQuestionOrdinals;
      const previousOffset = view.mainMessagesOffset;
      view.mainMessages = [...older, ...view.mainMessages];
      view.mainMessagesOffset = Number(data.messages_offset ?? start);
      view.mainMessagesTotal = Number(
        data.messages_total ?? view.mainMessages.length,
      );
      view.mainUserTurnsBefore = Number(data.user_turns_before ?? 0);
      if (view.mainMessagesOffset >= previousOffset) break;
    }
    if (view.sessionId !== sessionId || view.historyGeneration !== generation) {
      return;
    }
    interactionSystem.applyMessages(
      sessionId,
      view.mainMessages,
      view.mainMessagesOffset,
      previousQuestionOrdinals,
    );
    paintMessages(view.mainMessages, null, { autoScroll: false });
  })();
  const inFlight = { sessionId, generation, promise: task };
  historyEnsureInFlight = inFlight;
  view.historyLoading = true;
  try {
    await task;
  } finally {
    if (historyEnsureInFlight === inFlight) historyEnsureInFlight = null;
    if (view.sessionId === sessionId && view.historyGeneration === generation) {
      view.historyLoading = false;
    }
  }
}

async function loadOlderMessages() {
  if (
    view.historyLoading ||
    view.activeTab !== 'main' ||
    view.mainMessagesOffset <= 0
  ) {
    return false;
  }
  const sessionId = view.sessionId;
  if (!sessionId) return false;
  const generation = view.historyGeneration;
  const currentOffset = view.mainMessagesOffset;
  view.historyLoading = true;
  try {
    const start = Math.max(0, currentOffset - 80);
    const raw = await ui.invoke(
      'session_view',
      {
        session_id: sessionId,
        offset: start,
        limit: currentOffset - start,
      },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    if (
      view.sessionId !== sessionId ||
      view.historyGeneration !== generation ||
      view.activeTab !== 'main' ||
      view.mainMessagesOffset !== currentOffset
    ) {
      return false;
    }
    const older = Array.isArray(data.messages) ? data.messages : [];
    if (older.length === 0) return false;
    const scroller = byId('messages_scroll');
    const previousScrollTop = scroller ? scroller.scrollTop : 0;
    const anchor = virtualAnchorFor(view.virtualList, previousScrollTop);
    view.mainMessages = [...older, ...view.mainMessages];
    view.mainMessagesOffset = Number(data.messages_offset ?? start);
    view.mainMessagesTotal = Number(
      data.messages_total ?? view.mainMessages.length,
    );
    view.mainUserTurnsBefore = Number(data.user_turns_before ?? 0);
    interactionSystem.applyMessages(
      view.sessionId,
      view.mainMessages,
      view.mainMessagesOffset,
      data.question_ordinals,
    );
    paintMessages(view.mainMessages, null, { autoScroll: false });
    if (scroller) {
      const vl = view.virtualList;
      const index = virtualAnchorIndex(vl, anchor);
      const top =
        index >= 0 && anchor
          ? Math.max(0, (vl.offsets[index] ?? 0) + anchor.offset)
          : previousScrollTop;
      scroller.scrollTop = top;
      view.followBottom = false;
      updateScrollBottomButton();
      if (vl) updateVirtualBlocks(vl);
      scheduleVirtualUpdate();
    }
    updateActiveTurn();
    const rail = view.turnRail;
    const oldestLoadedTurn = view.mainUserTurnsBefore + 1;
    let railGuard = 0;
    while (
      rail.hasMore &&
      rail.turns[0] &&
      oldestLoadedTurn < rail.turns[0].turn &&
      railGuard < 5
    ) {
      railGuard += 1;
      const before = rail.turns[0].turn;
      await loadOlderTurns(before);
      if (rail.turns[0]?.turn === before) break;
    }
    return true;
  } catch (error) {
    if (view.sessionId === sessionId) {
      showError(`加载更早对话失败：${error.message ?? error}`);
    }
    return false;
  } finally {
    if (view.historyGeneration === generation) view.historyLoading = false;
  }
}

function maybeLoadOlderMessages() {
  if (
    view.historyLoading ||
    view.activeTab !== 'main' ||
    view.mainMessagesOffset <= 0
  ) {
    return;
  }
  const scroller = byId('messages_scroll');
  if (!scroller) return;
  // 提前一段距离预取，快速向上滚动时下一段历史已在路上；内容不足一屏
  // （滚动条不存在、scrollTop 恒为 0）时同样可以继续加载更早消息。
  const prefetch = Math.min(320, Math.max(64, scroller.clientHeight * 0.35));
  if (scroller.scrollTop > prefetch) return;
  loadOlderMessages();
}

async function handleTurnMarkClick(mark) {
  const turnNumber = Number(mark.dataset.turn);
  if (!Number.isFinite(turnNumber)) return;
  const rail = view.turnRail;
  const oldest = rail.turns[0]?.turn;
  if (turnNumber === oldest && rail.hasMore) {
    loadOlderTurns(turnNumber);
  }
  if (!hasLoadedTurnUserMessage(turnNumber)) {
    try {
      await ensureHistoryForTurn(turnNumber);
    } catch (error) {
      showError(`加载历史消息失败：${error.message ?? error}`);
      return;
    }
  }
  scrollToTurn(turnNumber);
}

async function loadOlderTurns(topTurn) {
  const rail = view.turnRail;
  if (rail.loading || !rail.hasMore) return;
  const sessionId = view.sessionId;
  if (!sessionId) return;
  const generation = rail.generation;
  rail.loading = true;
  rail.busyTurn = topTurn;
  renderTurnRail();
  try {
    const raw = await ui.invoke(
      'history_turns',
      {
        session_id: sessionId,
        before_turn: topTurn,
        limit: TURN_RAIL_MORE_LIMIT,
      },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    if (view.sessionId !== sessionId || rail.generation !== generation) return;
    const older = Array.isArray(data.turns) ? data.turns : [];
    const byTurn = new Map(rail.turns.map((turn) => [turn.turn, turn]));
    for (const turn of older) byTurn.set(turn.turn, turn);
    rail.turns = [...byTurn.values()].sort((left, right) => left.turn - right.turn);
    rail.hasMore = Boolean(data.has_more);
    if (older.length > 0) rail.extended = true;
    rail.loading = false;
    rail.busyTurn = null;
    renderTurnRail();
    ensureTurnMarkVisible(topTurn);
  } catch (error) {
    if (view.sessionId === sessionId && rail.generation === generation) {
      rail.loading = false;
      rail.busyTurn = null;
      renderTurnRail();
      showError(`加载更早对话失败：${error.message ?? error}`);
    }
  }
}

function applyTurnRailData(sessionId, generation, data, reset) {
  const rail = view.turnRail;
  if (view.sessionId !== sessionId || rail.generation !== generation) return;
  const incoming = Array.isArray(data?.turns) ? data.turns : [];
  if (reset || !rail.extended) {
    rail.turns = incoming;
    rail.hasMore = Boolean(data?.has_more);
  } else {
    const previousOldest = rail.turns[0]?.turn;
    const incomingOldest = incoming[0]?.turn;
    const byTurn = new Map(rail.turns.map((turn) => [turn.turn, turn]));
    for (const turn of incoming) byTurn.set(turn.turn, turn);
    rail.turns = [...byTurn.values()].sort((left, right) => left.turn - right.turn);
    if (
      previousOldest === undefined ||
      incomingOldest === undefined ||
      previousOldest >= incomingOldest
    ) {
      rail.hasMore = Boolean(data?.has_more);
    }
  }
  renderTurnRail();
  updateActiveTurn();
}

function applyTurnRailFromState(data) {
  const sessionId = view.sessionId;
  const rail = view.turnRail;
  if (!sessionId) {
    resetTurnRailState();
    return;
  }
  rail.generation += 1;
  rail.loading = false;
  rail.busyTurn = null;
  rail.previewTurn = null;
  rail.extended = false;
  rail.sessionId = sessionId;
  applyTurnRailData(sessionId, rail.generation, data, true);
}

async function loadTurnRail({ reset = true } = {}) {
  const sessionId = view.sessionId;
  const rail = view.turnRail;
  if (!sessionId) {
    resetTurnRailState();
    return;
  }
  if (rail.sessionId !== sessionId) reset = true;
  if (reset) {
    rail.generation += 1;
    rail.loading = false;
    rail.busyTurn = null;
    rail.previewTurn = null;
    rail.extended = false;
  }
  rail.sessionId = sessionId;
  const generation = rail.generation;
  try {
    const raw = await ui.invoke(
      'history_turns',
      { session_id: sessionId, limit: TURN_RAIL_DEFAULT_LIMIT },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    applyTurnRailData(sessionId, generation, data, reset);
  } catch (error) {
    if (view.sessionId === sessionId && rail.generation === generation) {
      if (reset) {
        rail.turns = [];
        rail.hasMore = false;
      }
      renderTurnRail();
      showError(`加载历史导航失败：${error.message ?? error}`);
    }
  }
}

function resetTurnRailState() {
  const rail = view.turnRail;
  rail.turns = [];
  rail.hasMore = false;
  rail.loading = false;
  rail.busyTurn = null;
  rail.activeTurn = null;
  rail.previewTurn = null;
  rail.pointerInside = false;
  rail.extended = false;
  rail.generation += 1;
  rail.sessionId = null;
  hideTurnPreview();
  renderTurnRail();
}

function clearMessages() {
  destroyVirtualList();
  const container = messagesEl();
  if (container) {
    container.replaceChildren();
    container.classList.remove('agent-virtualized');
  }
}

function appendEmpty(target = null) {
  const container = target ?? transientContainer();
  if (!container) return;
  const empty = document.createElement('div');
  empty.className = 'agent-empty';
  empty.textContent = '在下方输入任务，开始与 agent 对话。';
  container.append(empty);
}

function formatMessageTime(value) {
  const ms = Number(value);
  if (!Number.isFinite(ms) || ms <= 0) return '';
  const date = new Date(ms);
  const now = new Date();
  const pad = (number) => String(number).padStart(2, '0');
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) return time;
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${time}`;
}

function isImageAttachment(attachment) {
  return (
    attachment?.kind === 'image' ||
    String(attachment?.mime ?? '').startsWith('image/')
  );
}

async function fetchFileBlob(filePath, options = {}) {
  const result = await ui.invokeResult(
    'file_blob',
    {
      session_id: view.sessionId,
      path: filePath,
      ...(options?.workspace ? { workspace: options.workspace } : {}),
    },
    { timeoutMs: 120000 },
  );
  if (result.isError) throw new Error(result.text || '读取文件失败');
  const id = result.structuredContent?.$blob;
  if (typeof id !== 'string' || !id.startsWith('sha256:')) {
    throw new Error(result.text || '没有返回文件 blob');
  }
  const response = await fetch(`/api/v1/blobs/${id}`, { credentials: 'same-origin' });
  if (!response.ok) throw new Error(`读取文件失败：HTTP ${response.status}`);
  return response.blob();
}

function rememberImageObjectUrl(url) {
  view.imageObjectUrls.push(url);
  return url;
}

function ensureImagePreview(path, mimeHint = '') {
  if (!path) return Promise.resolve(null);
  if (view.imagePreviews.has(path)) return Promise.resolve(view.imagePreviews.get(path));
  const hint = String(mimeHint || '');
  const promise = fetchFileBlob(path)
    .then((blob) => {
      const declared = String(blob.type || '');
      if (
        !declared.startsWith('image/') &&
        !hint.startsWith('image/') &&
        !isImagePath(path)
      ) {
        throw new Error('返回内容不是图片');
      }
      const mime = declared.startsWith('image/')
        ? declared
        : hint.startsWith('image/')
          ? hint
          : imageMimeForPath(path);
      const imageBlob = declared.startsWith('image/') ? blob : new Blob([blob], { type: mime });
      const url = rememberImageObjectUrl(URL.createObjectURL(imageBlob));
      view.imagePreviews.set(path, url);
      return url;
    })
    .catch((error) => {
      view.imagePreviews.set(path, null);
      view.imagePreviewErrors.set(path, error?.message || String(error) || '图片预览失败');
      return null;
    });
  view.imagePreviews.set(path, promise);
  return promise;
}

function ensureImageLightbox() {
  if (view.imageLightbox?.overlay?.isConnected) return view.imageLightbox;
  const overlay = document.createElement('div');
  overlay.className = 'agent-image-lightbox';
  overlay.hidden = true;
  const image = document.createElement('img');
  image.className = 'agent-image-lightbox-img';
  image.alt = '';
  const close = setIconButton(document.createElement('button'), 'close', '关闭图片预览');
  close.classList.add('agent-image-lightbox-close');
  overlay.append(image, close);
  document.body.append(overlay);
  const closeLightbox = () => {
    overlay.hidden = true;
    image.removeAttribute('src');
  };
  overlay.addEventListener('click', (event) => {
    if (event.target === overlay) closeLightbox();
  });
  close.addEventListener('click', closeLightbox);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && !overlay.hidden) closeLightbox();
  });
  view.imageLightbox = { overlay, image, closeLightbox };
  return view.imageLightbox;
}

function openImageLightbox(url, name) {
  if (!url) return;
  const lightbox = ensureImageLightbox();
  lightbox.image.src = url;
  lightbox.image.alt = name || '图片附件';
  lightbox.overlay.hidden = false;
}

async function openImageAttachment(attachment) {
  const url = await ensureImagePreview(attachment.path, attachment.mime);
  if (url) openImageLightbox(url, attachment.name);
  else {
    const reason = view.imagePreviewErrors.get(attachment.path);
    showToast(
      reason
        ? `图片无法预览：${reason}`
        : `图片文件不存在或已被清理：${attachment.name || attachment.path}`,
      5000,
    );
  }
}

function createImageThumb(attachment, extraClass = '') {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `agent-image-thumb ${extraClass}`.trim();
  button.title = `点击放大：${attachment.name || '图片'}`;
  button.setAttribute('aria-label', `放大图片 ${attachment.name || ''}`);
  const placeholder = document.createElement('span');
  placeholder.className = 'agent-image-placeholder';
  placeholder.textContent = '图片';
  button.append(placeholder);
  button.addEventListener('click', (event) => {
    event.stopPropagation();
    openImageAttachment(attachment);
  });
  ensureImagePreview(attachment.path, attachment.mime).then((url) => {
    if (!button.isConnected) return;
    if (!url) {
      const reason = view.imagePreviewErrors.get(attachment.path) || '图片预览失败';
      button.classList.add('failed');
      button.title = reason;
      button.setAttribute('aria-label', reason);
      placeholder.textContent = '图片无法预览';
      return;
    }
    const image = document.createElement('img');
    image.src = url;
    image.alt = attachment.name || '图片附件';
    button.replaceChildren(image);
  });
  return button;
}

function appendUserAttachments(container, attachments) {
  for (const attachment of attachments) {
    if (!attachment?.path) continue;
    if (isImageAttachment(attachment)) {
      const wrap = document.createElement('div');
      wrap.className = 'agent-user-image';
      wrap.append(createImageThumb(attachment));
      container.append(wrap);
    } else {
      container.append(createFileChip(attachment.path, attachment.name || baseName(attachment.path)));
    }
  }
}

function buildUserMessageNode(content, turnNumber, time, attachments = [], interactionSummaries = null) {
  const wrap = document.createElement('div');
  wrap.className = 'agent-msg agent-user-wrap';
  if (Number.isFinite(turnNumber)) wrap.dataset.agentTurn = String(turnNumber);
  const node = document.createElement('div');
  node.className = 'agent-user';
  const command = parseCommand(content);
  if (command) {
    node.classList.add('agent-command');
    const chip = document.createElement('span');
    chip.className = 'agent-skill-chip';
    chip.textContent = command.token;
    chip.title = command.isSkill ? `技能 ${command.name}` : '命令';
    node.append(chip);
    if (command.rest) node.append(document.createTextNode(command.rest));
    if (command.isSkill) {
      const note = document.createElement('div');
      note.className = 'agent-skill-note';
      note.textContent = `已加载技能 ${command.name}`;
      node.append(note);
    }
  } else if (content) {
    node.textContent = escapeText(content);
  }
  const summaries = Array.isArray(interactionSummaries) ? interactionSummaries : [];
  if (summaries.length) {
    const box = document.createElement('div');
    box.className = 'agent-user-interactions';
    const line = document.createElement('div');
    line.className = 'agent-user-interaction-summary';
    line.textContent = summaries
      .map((item) => String(item.summary || (item.selected ?? []).join('、')).trim())
      .filter(Boolean)
      .join(';');
    line.title = summaries.map((item) => `${item.kind}/${item.interactionId}`).join(' · ');
    box.append(line);
    node.append(box);
  }
  const meta = document.createElement('div');
  meta.className = 'agent-user-meta';
  const timeText = formatMessageTime(time);
  if (timeText) {
    const timeEl = document.createElement('span');
    timeEl.className = 'agent-user-time';
    timeEl.textContent = timeText;
    timeEl.title = new Date(Number(time)).toLocaleString();
    meta.append(timeEl);
  }
  const copyButton = setIconButton(document.createElement('button'), 'copy', '复制用户输入');
  copyButton.classList.add('agent-user-copy');
  copyButton.addEventListener('click', async (event) => {
    event.stopPropagation();
    try {
      await navigator.clipboard.writeText(
        [
          escapeText(content),
          ...summaries.map(
            (item) => `已选择：${item.summary || (item.selected ?? []).join('、')}`,
          ),
        ]
          .filter(Boolean)
          .join('\n'),
      );
      copyButton.replaceChildren(iconSvg('check', 13));
      copyButton.title = '已复制';
      copyButton.setAttribute('aria-label', '已复制');
      setTimeout(() => {
        copyButton.replaceChildren(iconSvg('copy', 13));
        copyButton.title = '复制用户输入';
        copyButton.setAttribute('aria-label', '复制用户输入');
      }, 1200);
    } catch {
      showError('复制失败');
    }
  });
  meta.append(copyButton);
  if (Array.isArray(attachments) && attachments.length > 0) {
    const attachmentsRow = document.createElement('div');
    attachmentsRow.className = 'agent-user-attachments';
    appendUserAttachments(attachmentsRow, attachments);
    wrap.append(node, attachmentsRow, meta);
  } else {
    wrap.append(node, meta);
  }
  return wrap;
}

function appendUser(content, turnNumber, time, attachments = [], target = null, { scroll = true, interactionSummaries = null } = {}) {
  const wrap = buildUserMessageNode(content, turnNumber, time, attachments, interactionSummaries);
  if (target) {
    target.append(wrap);
  } else if (view.virtualList) {
    appendVirtualOptimisticUser(wrap);
  } else {
    const container = messagesEl();
    if (!container) return;
    container.append(wrap);
  }
  if (scroll) scrollToBottom();
}

function parseToolArguments(call) {
  try {
    return typeof call?.arguments === 'string'
      ? JSON.parse(call.arguments)
      : call?.arguments ?? {};
  } catch {
    return {};
  }
}

function filePathFromCall(call) {
  if (call?.name !== 'write_file' && call?.name !== 'edit_file') return '';
  const args = parseToolArguments(call);
  return typeof args.path === 'string' ? args.path.trim() : '';
}

function baseName(filePath) {
  const parts = String(filePath ?? '').split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : String(filePath ?? '');
}

function createFileChip(filePath, label) {
  const wrap = document.createElement('span');
  wrap.className = 'agent-file-chip';
  const name = document.createElement('button');
  name.type = 'button';
  name.className = 'agent-file-name';
  name.dataset.filePath = filePath;
  name.textContent = label || baseName(filePath);
  name.title = filePath;
  wrap.append(name);
  if (view.revealSupported) {
    const reveal = document.createElement('button');
    reveal.type = 'button';
    reveal.className = 'agent-file-reveal';
    reveal.dataset.filePath = filePath;
    reveal.title = '在资源管理器中定位';
    reveal.setAttribute('aria-label', `在资源管理器中定位 ${filePath}`);
    reveal.replaceChildren(iconSvg('locate', 12));
    wrap.append(reveal);
  }
  return wrap;
}

function enhanceAssistantContent(
  content,
  filePaths,
  signal = null,
  sourceMessageIndex = null,
  readOnly = false,
) {
  void (async () => {
    await extensionRuntime.sync();
    if (signal?.aborted || !content.isConnected) return;
    await enhanceContent(content, {
      filePaths,
      signal,
      sourceMessageIndex,
      readOnly,
      theme: extensionHost.theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
      renderFileChip: (filePath, label) => createFileChip(filePath, label),
      actions: {
        openFile: (filePath) => openFilePath(filePath),
        revealFile: (filePath) => revealFilePath(filePath),
      },
    });
  })();
}

function toolCallsByTurn(messages, turnOffset = 0) {
  const result = new Map();
  let turn = Number(turnOffset) || 0;
  for (const message of messages ?? []) {
    if (message.role === 'user') {
      turn += 1;
      continue;
    }
    if (message.role !== 'assistant') continue;
    const calls = result.get(turn) ?? [];
    calls.push(...(message.tool_calls ?? []));
    result.set(turn, calls);
  }
  return result;
}

function enhanceTurnFiles(container, toolCalls, turn, signal = null, turnCompleted = true) {
  void (async () => {
    await extensionRuntime.sync();
    if (signal?.aborted || !container.isConnected) return;
    await enhanceTurn(container, {
      signal,
      turn,
      turnCompleted,
      toolCalls,
      theme: extensionHost.theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
      revealSupported: view.revealSupported,
      renderIcon: (name, size = 14) =>
        iconSvg(ICON_PATHS[name] ? name : 'layers', size),
      actions: {
        openFile: (filePath) => openFilePath(filePath),
        revealFile: (filePath) => revealFilePath(filePath),
      },
    });
  })();
}

function processSkillName(message) {
  const match = String(message.content ?? '').match(/<skill_content\s+name="([^"]+)"/);
  return match ? match[1] : '';
}

function contextStepLabel(message) {
  const skill = processSkillName(message);
  return skill ? `加载技能 · ${skill}` : '上下文注入';
}

function singleLineText(value) {
  return String(value ?? '').replace(/\s+/g, ' ').trim();
}

function truncateStepText(text, max = 88) {
  const value = singleLineText(text);
  if (value.length <= max) return value;
  return `${value.slice(0, max - 1)}…`;
}

function execCommandSummary(argv) {
  const tokens = argv.map((item) => singleLineText(String(item ?? ''))).filter(Boolean);
  if (!tokens.length) return '';
  const flagIndex = tokens.findIndex((token) =>
    ['-command', '-c', '/c', '-lc', '-enc'].includes(token.toLowerCase()),
  );
  if (flagIndex >= 0 && tokens.length > flagIndex + 1) {
    return truncateStepText(tokens.slice(flagIndex + 1).join(' '), 44);
  }
  return truncateStepText(tokens.join(' '), 44);
}

function execFullCommand(argv) {
  const tokens = Array.isArray(argv)
    ? argv.map((item) => singleLineText(String(item ?? ''))).filter(Boolean)
    : [];
  if (!tokens.length) return '';
  const flagIndex = tokens.findIndex((token) =>
    ['-command', '-c', '/c', '-lc', '-enc'].includes(token.toLowerCase()),
  );
  if (flagIndex >= 0 && tokens.length > flagIndex + 1) {
    return tokens.slice(flagIndex + 1).join(' ');
  }
  return tokens.join(' ');
}

function execCommandTargets(command) {
  const targets = [];
  const seen = new Set();
  for (const match of String(command ?? '').matchAll(/['"]([^'"]+)['"]/g)) {
    const raw = match[1].trim();
    if (!raw || raw.length > 260) continue;
    if (!/[\\/]/.test(raw) && !/\.(?:md|markdown|json|jsonl|toml|txt|rs|ts|tsx|js|mjs|css|html|svg|ps1|log)$/i.test(raw)) {
      continue;
    }
    if (/^[a-z]+:\/\//i.test(raw)) continue;
    const name = baseName(raw.replace(/[\\/]+$/, ''));
    if (!name || seen.has(name)) continue;
    seen.add(name);
    targets.push(name);
  }
  return targets;
}

/** exec 缺少 description 时，从命令内容推断动作与目标，避免直接把原始命令当步骤标题。 */
function execPurposeSummary(argv) {
  const command = execFullCommand(argv);
  if (!command) return '';
  const lower = command.toLowerCase();
  const targets = execCommandTargets(command);
  const target = targets.length ? ` · ${targets.slice(0, 2).join('、')}` : '';
  if (/\b(remove-item|rm|del|erase)\b/i.test(command)) {
    return `清理临时文件${target}`;
  }
  if (/writealltext|set-content|out-file|add-content|copy-item|move-item/i.test(command)) {
    return `修改文件${target}`;
  }
  if (/readalltext|get-content|\btype\b|\bcat\b|\bhead\b|\btail\b/i.test(command)) {
    return `读取文件${target}`;
  }
  if (/select-string|findstr|\brg\b|\bgrep\b/i.test(command)) {
    return `搜索内容${target}`;
  }
  if (/get-childitem|\bdir\b|\bls\b/i.test(command)) {
    return `查看目录${target}`;
  }
  if (/\bgit(?:\.exe)?\b/i.test(command)) {
    if (/\bstatus\b/i.test(command)) return '查看 git 状态';
    if (/\bdiff\b/i.test(command)) return '查看 git 差异';
    if (/\blog\b/i.test(command)) return '查看 git 日志';
    return '查看 git 信息';
  }
  if (/\bcargo(?:\.exe)?\b[^;|&]*\btest\b/i.test(command)) return '运行测试';
  if (/\bcargo(?:\.exe)?\b[^;|&]*\bcheck\b/i.test(command)) return '检查编译';
  if (/\bcargo(?:\.exe)?\b[^;|&]*\bbuild\b/i.test(command)) return '构建项目';
  if (/test-path/i.test(command)) return `检查路径${target}`;
  if (/\bnode(?:\.exe)?\b|\bpython3?\b/i.test(lower)) return '运行脚本';
  if (targets.length) return `执行命令${target}`;
  return '执行命令';
}

function toolCallDetail(call, args = parseToolArguments(call)) {
  const name = call?.name || '';
  const object = args && typeof args === 'object' && !Array.isArray(args) ? args : {};
  const text = (value) => (typeof value === 'string' ? singleLineText(value) : '');
  if (name === 'Skill') return text(object.name);
  if (name === 'read_file' || name === 'write_file' || name === 'edit_file') {
    return text(object.path);
  }
  if (name === 'grep' || name === 'glob') {
    const pattern = text(object.pattern);
    const path = text(object.path);
    return path ? `${pattern} · ${path}` : pattern;
  }
  if (name === 'exec') {
    const description = text(object.description);
    if (description) return description;
    if (Array.isArray(object.argv)) return execCommandSummary(object.argv);
    return truncateStepText(text(object.command), 44);
  }
  if (name === 'jobs') {
    const action = text(object.action);
    const argv = Array.isArray(object.argv)
      ? singleLineText(object.argv.map((item) => String(item ?? '')).join(' '))
      : '';
    const target = argv || text(object.id);
    return [action, target].filter(Boolean).join(' · ');
  }
  if (name === 'subagent') {
    const access = text(object.access);
    const prompt = text(object.prompt);
    return [access, prompt].filter(Boolean).join(' · ');
  }
  if (name === 'web_fetch') return text(object.url);
  if (name === 'web_search') {
    if (Array.isArray(object.queries)) {
      return singleLineText(object.queries.map((item) => String(item ?? '')).join(' / '));
    }
    return text(object.query);
  }
  for (const key of ['description', 'query', 'url', 'path', 'prompt', 'name']) {
    const value = text(object[key]);
    if (value) return value;
  }
  return '';
}

function backgroundJobLabel(job) {
  const command = (job.command ?? []).join(' ').trim();
  if (command) return command;
  const tool = String(job.tool ?? '').trim();
  if (!tool) return job.id;
  const labels = {
    exec: '执行命令',
    subagent: '子代理',
    read_file: '读取文件',
    write_file: '写入文件',
    edit_file: '编辑文件',
    grep: '搜索',
    glob: '匹配文件',
    jobs: '后台任务',
    web_fetch: '抓取网页',
    web_search: '搜索网页',
  };
  const label = labels[tool] ?? (tool.startsWith('mcp__') ? 'MCP 工具' : '调用工具');
  return label === tool ? tool : `${label} · ${tool}`;
}

function toolCallStepLabel(call) {
  const name = call?.name || '未知';
  const args = parseToolArguments(call);
  const detail = truncateStepText(toolCallDetail(call, args));
  if (name === 'Skill') return detail ? `加载技能 · ${detail}` : '加载技能';
  if (name === 'write_file' || name === 'edit_file') {
    const filePath = filePathFromCall(call);
    if (filePath) {
      return `${name === 'write_file' ? '写入文件' : '编辑文件'} · ${baseName(filePath)}`;
    }
  }
  if (name === 'exec') {
    const description = singleLineText(args.description);
    if (description) return `执行命令 · ${truncateStepText(description)}`;
    const purpose = execPurposeSummary(args.argv);
    return purpose || '执行命令';
  }
  const labels = {
    read_file: '读取文件',
    write_file: '写入文件',
    edit_file: '编辑文件',
    grep: '搜索',
    glob: '匹配文件',
    subagent: '子代理',
    jobs: '后台任务',
    web_fetch: '抓取网页',
    web_search: '搜索网页',
  };
  const label = labels[name];
  if (label) return detail ? `${label} · ${detail}` : label;
  return detail ? `调用工具 · ${name} · ${detail}` : `调用工具 · ${name}`;
}

const SUGGESTION_MAX_ITEMS = 4;
const SUGGESTION_INTRO_MAX_WIDTH = 30;
const SUGGESTION_PROMPT_MAX_CHARS = 500;
const SUGGESTION_TEXT_MAX_CHARS = 30;

function suggestionClipWidth(value, maxWidth) {
  let output = '';
  let width = 0;
  for (const character of String(value ?? '')) {
    const next = character.codePointAt(0) >= 0x2e80 ? 2 : 1;
    if (width + next > maxWidth) return `${output}…`;
    output += character;
    width += next;
  }
  return output;
}

function suggestionClipText(value, maxChars) {
  const chars = [...String(value ?? '')];
  return chars.length > maxChars ? `${chars.slice(0, maxChars).join('')}…` : chars.join('');
}

function suggestionText(value) {
  return typeof value === 'string' ? value.trim() : '';
}

function suggestionPriority(value) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  return Math.round(Math.min(10, Math.max(0, value)) * 10) / 10;
}

function suggestionItemsFromArguments(raw) {
  let args = raw;
  if (typeof raw === 'string') {
    try {
      args = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  if (!args || typeof args !== 'object' || Array.isArray(args)) return null;
  const rawItems = args.items;
  if (!Array.isArray(rawItems) || rawItems.length < 2) return null;
  const items = [];
  for (const entry of rawItems) {
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) return null;
    const intro = suggestionText(entry.intro);
    const prompt = suggestionText(entry.prompt);
    const reason = suggestionText(entry.reason);
    const gain = suggestionText(entry.gain);
    const cost = suggestionText(entry.cost);
    const priority = suggestionPriority(entry.priority);
    if (!intro || !prompt || !reason || !gain || !cost || priority === null) return null;
    items.push({
      intro: suggestionClipWidth(intro, SUGGESTION_INTRO_MAX_WIDTH),
      prompt: suggestionClipText(prompt, SUGGESTION_PROMPT_MAX_CHARS),
      reason: suggestionClipText(reason, SUGGESTION_TEXT_MAX_CHARS),
      gain: suggestionClipText(gain, SUGGESTION_TEXT_MAX_CHARS),
      cost: suggestionClipText(cost, SUGGESTION_TEXT_MAX_CHARS),
      priority,
    });
  }
  items.sort((left, right) => right.priority - left.priority);
  return items.slice(0, SUGGESTION_MAX_ITEMS);
}

function latestSuggestionCall(messages) {
  const list = Array.isArray(messages) ? messages : [];
  let lastUser = -1;
  for (let index = list.length - 1; index >= 0; index -= 1) {
    if (list[index]?.role === 'user') {
      lastUser = index;
      break;
    }
  }
  if (lastUser < 0) return null;
  for (let index = list.length - 1; index > lastUser; index -= 1) {
    const message = list[index];
    if (message?.role !== 'assistant' || !Array.isArray(message.tool_calls)) continue;
    for (let callIndex = message.tool_calls.length - 1; callIndex >= 0; callIndex -= 1) {
      const call = message.tool_calls[callIndex];
      if (call?.name !== 'suggest_next_steps') continue;
      const items = suggestionItemsFromArguments(call.arguments);
      if (!items) return null;
      return {
        callId: String(call.id || `${index}-${callIndex}`),
        items,
      };
    }
  }
  return null;
}

function renderSuggestions() {
  const composer = byId('composer');
  if (!composer) return;
  let host = composer.querySelector('.agent-suggestions');
  const group = view.suggestionGroup;
  const sessionId = String(view.sessionId ?? '');
  const dismissed = group && view.dismissedSuggestionCalls.get(sessionId) === group.callId;
  if (!group || dismissed || !view.suggestionsEnabled || view.activeTab !== 'main') {
    if (host) {
      host.replaceChildren();
      host.hidden = true;
    }
    return;
  }
  if (!host) {
    host = document.createElement('div');
    host.className = 'agent-suggestions';
  }
  const capsule = composer.querySelector('.agent-panel-entries-composer');
  const box = composer.querySelector('.agent-composer-box');
  const inputRow = byId('input_row');
  composer.insertBefore(host, capsule || box || inputRow || null);
  const wrapper = document.createElement('div');
  wrapper.className = 'agent-suggestion-group';
  wrapper.setAttribute('role', 'group');
  wrapper.setAttribute('aria-label', '下一步建议');
  for (const item of group.items) {
    const wrap = document.createElement('div');
    wrap.className = 'agent-suggestion-pill-wrap';
    const pill = document.createElement('button');
    pill.type = 'button';
    pill.className = 'agent-suggestion-pill';
    pill.textContent = item.intro || item.prompt;
    pill.title = item.prompt;
    pill.addEventListener('click', () => {
      view.dismissedSuggestionCalls.set(sessionId, group.callId);
      panelInsertPrompt(item.prompt);
      renderSuggestions();
    });
    const pop = document.createElement('div');
    pop.className = 'agent-suggestion-pop';
    pop.setAttribute('role', 'tooltip');
    for (const [label, value] of [
      ['推荐分', String(item.priority)],
      ['理由', item.reason],
      ['优点', item.gain],
      ['缺点', item.cost],
    ]) {
      const row = document.createElement('div');
      row.className = 'agent-suggestion-pop-row';
      const key = document.createElement('span');
      key.className = 'agent-suggestion-pop-label';
      key.textContent = label;
      const text = document.createElement('span');
      text.className = 'agent-suggestion-pop-value';
      text.textContent = value;
      row.append(key, text);
      pop.append(row);
    }
    wrap.append(pill, pop);
    wrapper.append(wrap);
  }
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'agent-suggestion-close';
  close.textContent = '×';
  close.title = '关闭下一步建议';
  close.setAttribute('aria-label', '关闭下一步建议');
  close.addEventListener('click', () => {
    view.dismissedSuggestionCalls.set(sessionId, group.callId);
    renderSuggestions();
  });
  wrapper.append(close);
  host.replaceChildren(wrapper);
  host.hidden = false;
}

function updateSuggestionsFromMessages(messages) {
  view.suggestionGroup = latestSuggestionCall(messages);
  renderSuggestions();
}

function toolResultStepLabel(message, toolName) {
  if (toolName === 'Skill') return '技能正文';
  if (toolName === 'exec') return '命令结果';
  return `工具结果 · ${toolName || message.tool_call_id || ''}`;
}

function processStepCategory(label) {
  const prefix = String(label ?? '').split(' · ')[0].trim();
  const categories = {
    执行命令: '执行命令',
    读取文件: '读取文件',
    写入文件: '修改文件',
    编辑文件: '修改文件',
    修改文件: '修改文件',
    清理临时文件: '修改文件',
    查看目录: '查看目录',
    搜索内容: '搜索代码',
    '查看 git 状态': '执行命令',
    '查看 git 差异': '执行命令',
    '查看 git 日志': '执行命令',
    '查看 git 信息': '执行命令',
    运行测试: '执行命令',
    检查编译: '执行命令',
    构建项目: '执行命令',
    运行脚本: '执行命令',
    搜索: '搜索代码',
    匹配文件: '搜索代码',
    加载技能: '加载上下文',
    上下文注入: '加载上下文',
    子代理: '调用子代理',
    后台任务: '后台任务',
    抓取网页: '访问网页',
    搜索网页: '访问网页',
    工具结果: '工具',
    调用工具: '工具',
  };
  return categories[prefix] || '';
}

function processSummaryText(group, fallbackLabel) {
  if (group.live) return fallbackLabel || '步骤';
  const entries = [...group.categories.entries()].sort((left, right) => right[1] - left[1]);
  if (entries.length > 0) {
    const top = entries.slice(0, 3).map(([name]) => name);
    return `${top.join('、')}${entries.length > 3 ? ' 等' : ''}`;
  }
  return fallbackLabel || '思考过程';
}

function createProcessGroup(live = false) {
  const details = document.createElement('details');
  details.className = 'agent-process';
  const summary = document.createElement('summary');
  summary.className = 'agent-process-summary';
  const title = document.createElement('span');
  title.className = 'agent-process-title';
  title.textContent = '思考过程';
  const latest = document.createElement('span');
  latest.className = 'agent-process-latest';
  const chevron = document.createElement('span');
  chevron.className = 'agent-process-chevron';
  chevron.append(iconSvg('chevronRight', 14));
  summary.append(chevron, title, latest);
  const body = document.createElement('div');
  body.className = 'agent-process-body';
  details.append(summary, body);
  return { details, body, latest, count: 0, live, categories: new Map() };
}

function addProcessStep(group, label, node) {
  group.count += 1;
  const category = processStepCategory(label);
  if (category) {
    group.categories.set(category, (group.categories.get(category) || 0) + 1);
  }
  const latestText = processSummaryText(group, label);
  group.latest.textContent = latestText;
  group.latest.title = `${label || '步骤'} · ${group.count} 项`;
  node.dataset.processLabel = label || '';
  node.classList.add('agent-process-item');
  group.body.append(node);
  return node;
}

function createReasoningNode(text) {
  const wrapper = document.createElement('div');
  const details = document.createElement('details');
  details.className = 'agent-reasoning';
  const summary = document.createElement('summary');
  summary.append(iconSvg('sparkles', 14), document.createTextNode('思考'));
  const body = document.createElement('div');
  body.className = 'agent-reasoning-body';
  body.textContent = text ?? '';
  details.append(summary, body);
  wrapper.append(details);
  return wrapper;
}

function ensureLiveProcessGroup() {
  const container = liveBlockElement();
  if (!container) return null;
  if (
    view.liveProcess?.details?.isConnected &&
    view.liveProcess.details.parentElement === container
  ) {
    return view.liveProcess;
  }
  const group = createProcessGroup(true);
  const streamNode = view.stream?.node;
  if (streamNode && streamNode.parentElement === container) {
    container.insertBefore(group.details, streamNode);
  } else {
    container.append(group.details);
  }
  view.liveProcess = group;
  return group;
}

function addLiveProcessStep(label, node) {
  const group = ensureLiveProcessGroup();
  if (!group) return;
  addProcessStep(group, label, node);
  refreshVirtualLiveBlock();
  followBottom();
}

// 运行中刷新/切回主会话会按已落盘消息重绘；若最后一个可见节点仍是过程分组，
// 让它继续作为 live 分组，后续思考/工具步骤并入同一组，避免被切成多个“思考过程”。
function adoptLiveProcessFromDom() {
  if (!view.running || view.activeTab !== 'main' || view.virtualList?.context?.readOnly) return;
  const container = liveBlockElement();
  if (!container) return;
  const last = container.lastElementChild;
  if (!last?.classList?.contains('agent-process')) return;
  const body = last.querySelector(':scope > .agent-process-body');
  const latest = last.querySelector(':scope > .agent-process-summary .agent-process-latest');
  if (!body || !latest) return;
  const categories = new Map();
  for (const item of body.children) {
    const label = item.dataset?.processLabel || '';
    const category = processStepCategory(label);
    if (category) categories.set(category, (categories.get(category) || 0) + 1);
  }
  view.liveProcess = {
    details: last,
    body,
    latest,
    count: body.children.length,
    live: true,
    categories,
  };
}

function renderSystemContext(message) {
  const text = String(message.content ?? '');
  const match = text.match(/<skill_content\s+name="([^"]+)"/);
  const details = document.createElement('details');
  details.className = 'agent-context-row';
  const summary = document.createElement('summary');
  summary.textContent = match ? `已注入技能 · ${match[1]}` : '上下文注入';
  const body = document.createElement('pre');
  body.className = 'agent-context-body';
  body.textContent = text;
  details.append(summary, body);
  return details;
}

function toolIconForCall(call) {
  const name = call?.name || '';
  if (name === 'Skill') return 'sparkles';
  if (filePathFromCall(call)) return 'edit';
  return 'tool';
}

function appendToolCard(container, call) {
  const details = document.createElement('details');
  details.className = 'agent-tool-card';
  const summary = document.createElement('summary');
  const chevron = document.createElement('span');
  chevron.className = 'agent-tool-chevron';
  chevron.append(iconSvg('chevronRight', 13));
  const icon = document.createElement('span');
  icon.className = 'agent-tool-icon';
  icon.append(iconSvg(toolIconForCall(call), 14));
  const label = document.createElement('span');
  label.className = 'agent-tool-label';
  const name = call.name || '未知';
  const args = parseToolArguments(call);
  const filePath = filePathFromCall(call);
  if (name === 'Skill') {
    const skillName = args.name || '';
    label.textContent = skillName ? `加载技能 · ${skillName}` : '加载技能';
    if (skillName) label.title = skillName;
  } else if (filePath) {
    label.textContent = `${name === 'write_file' ? '写入文件' : '编辑文件'} · ${baseName(filePath)}`;
    label.title = filePath;
  } else {
    label.textContent = toolCallStepLabel(call);
    const detail = singleLineText(toolCallDetail(call, args));
    if (detail) label.title = detail;
  }
  summary.append(chevron, icon, label);
  details._pendingOutputs = [];
  details._bodyBuilt = false;
  details._buildBody = () => {
    if (details._bodyBuilt) return;
    details._bodyBuilt = true;
    const body = document.createElement('div');
    body.className = 'agent-tool-body';
    details._body = body;
    if (filePath) {
      const files = document.createElement('div');
      files.className = 'agent-tool-files';
      files.append(createFileChip(filePath));
      body.append(files);
    }
    const inputLabel = document.createElement('div');
    inputLabel.className = 'agent-tool-io-label';
    inputLabel.textContent = '输入';
    body.append(inputLabel);
    if (name === 'edit_file' && typeof args.old === 'string' && typeof args.new === 'string') {
      const diff = document.createElement('pre');
      diff.className = 'agent-diff';
      const oldLines = args.old.split('\n').slice(0, 120);
      const newLines = args.new.split('\n').slice(0, 120);
      for (const line of oldLines) {
        const row = document.createElement('div');
        row.className = 'agent-diff-del';
        row.textContent = `- ${line}`;
        diff.append(row);
      }
      for (const line of newLines) {
        const row = document.createElement('div');
        row.className = 'agent-diff-add';
        row.textContent = `+ ${line}`;
        diff.append(row);
      }
      body.append(diff);
    } else {
      const pre = document.createElement('pre');
      pre.textContent =
        typeof call.arguments === 'string'
          ? call.arguments
          : JSON.stringify(call.arguments ?? {}, null, 2);
      body.append(pre);
    }
    details.append(body);
    for (const pending of details._pendingOutputs.splice(0)) {
      appendToolOutputSection(body, pending.message, pending.toolName);
    }
  };
  details.addEventListener('toggle', () => {
    if (details.open) details._buildBody();
  });
  details.append(summary);
  container.append(details);
  return details;
}

function appendToolOutput(details, message, toolName) {
  if (!details) return;
  if (!details._pendingOutputs) details._pendingOutputs = [];
  if (!details._bodyBuilt || !details._body) {
    details._pendingOutputs.push({ message, toolName });
    return;
  }
  appendToolOutputSection(details._body, message, toolName);
}

function appendToolResult(container, message, toolName) {
  const details = document.createElement('details');
  details.className = 'agent-tool-result';
  const summary = document.createElement('summary');
  const chevron = document.createElement('span');
  chevron.className = 'agent-tool-chevron';
  chevron.append(iconSvg('chevronRight', 13));
  const icon = document.createElement('span');
  icon.className = 'agent-tool-icon';
  icon.append(iconSvg('tool', 14));
  const label = document.createElement('span');
  label.className = 'agent-tool-label';
  label.textContent = `输出 · ${toolName || '工具'}`;
  summary.append(chevron, icon, label);
  const body = document.createElement('div');
  body.className = 'agent-tool-body';
  const outputLabel = document.createElement('div');
  outputLabel.className = 'agent-tool-io-label';
  outputLabel.textContent = '输出';
  const content = document.createElement('div');
  content.className = 'agent-tool-content';
  content.innerHTML = renderMarkdown(message.content);
  body.append(outputLabel, content);
  details.append(summary, body);
  container.append(details);
  return details;
}

function appendAssistantMessage(
  container,
  message,
  filePaths = [],
  signal = null,
  sourceMessageIndex = null,
  readOnly = false,
) {
  const node = document.createElement('div');
  node.className = 'agent-msg agent-assistant';
  if (message.content) {
    const content = document.createElement('div');
    content.className = 'agent-content';
    content.innerHTML = renderMarkdown(message.content);
    enhanceAssistantContent(content, filePaths, signal, sourceMessageIndex, readOnly);
    node.append(content);
  }
  for (const call of message.tool_calls ?? []) appendToolCard(node, call);
  container.append(node);
}

function captureMessageViewState() {
  const container = messagesEl();
  const scroller = byId('messages_scroll');
  if (!container) return null;
  return {
    details: [...container.querySelectorAll('details')].map((node) => node.open),
    scrollTop: scroller?.scrollTop ?? 0,
  };
}

function restoreMessageViewState(state) {
  if (!state) return;
  const container = messagesEl();
  const scroller = byId('messages_scroll');
  if (container) {
    const details = [...container.querySelectorAll('details')];
    details.forEach((node, index) => {
      if (state.details[index]) node.open = true;
    });
  }
  if (scroller) scroller.scrollTop = state.scrollTop ?? 0;
}

function paintMessages(messages, childId = null, renderOptions = {}) {
  const userTimes = childId
    ? view.childUserTimes.get(childId) ?? []
    : view.userTimes ?? [];
  const lastUserAt = childId
    ? view.childLastUserAt.get(childId) ?? null
    : view.lastUserAt ?? null;
  renderMessages(messages, {
    userTimes,
    lastUserAt,
    userTurnOffset: childId ? 0 : view.mainUserTurnsBefore,
    userPrompts: childId ? [] : view.userPrompts ?? [],
    userAttachments: childId ? [] : view.userAttachments ?? [],
    messageOffset: childId ? 0 : view.mainMessagesOffset ?? 0,
    turnStats: childId ? [] : view.turnStats ?? [],
    readOnly: Boolean(childId),
    ...renderOptions,
  });
}

function groupMessagesIntoBlocks(messages, turnOffset) {
  const blocks = [];
  let pendingSystem = [];
  let current = null;
  let turn = turnOffset;
  for (const message of messages ?? []) {
    if (message.role === 'system') {
      pendingSystem.push(message);
      continue;
    }
    if (message.role === 'user') {
      turn += 1;
      current = {
        turnNumber: turn,
        userTurn: turn,
        messages: [message, ...pendingSystem],
      };
      pendingSystem = [];
      blocks.push(current);
      continue;
    }
    if (!current) {
      current = {
        turnNumber: turn,
        userTurn: null,
        messages: [...pendingSystem],
      };
      pendingSystem = [];
      blocks.push(current);
    } else if (pendingSystem.length > 0) {
      current.messages.push(...pendingSystem);
      pendingSystem = [];
    }
    current.messages.push(message);
  }
  if (pendingSystem.length > 0) {
    if (!current) {
      current = { turnNumber: turn, userTurn: null, messages: [] };
      blocks.push(current);
    }
    current.messages.push(...pendingSystem);
  }
  return blocks.flatMap(splitLargeTurnBlock);
}

const MAX_MESSAGES_PER_BLOCK = 50;

function splitLargeTurnBlock(block) {
  const messages = block.messages ?? [];
  if (block.userTurn == null || messages.length <= MAX_MESSAGES_PER_BLOCK) {
    return [block];
  }
  const chunks = [];
  let current = [];
  let openCalls = new Set();
  let first = true;
  const flush = () => {
    if (current.length === 0) return;
    chunks.push({
      turnNumber: block.turnNumber,
      userTurn: first ? block.userTurn : null,
      messages: current,
    });
    first = false;
    current = [];
  };
  for (const message of messages) {
    if (
      !first &&
      current.length >= MAX_MESSAGES_PER_BLOCK &&
      openCalls.size === 0 &&
      message.role === 'assistant'
    ) {
      flush();
    }
    current.push(message);
    if (message.role === 'assistant' && message.tool_calls?.length) {
      for (const call of message.tool_calls) {
        if (call.id) openCalls.add(call.id);
      }
    } else if (message.role === 'tool' && message.tool_call_id) {
      openCalls.delete(message.tool_call_id);
    }
  }
  flush();
  return chunks.length > 0 ? chunks : [block];
}

function estimateVirtualBlockHeight(block) {
  const count = block.messages?.length ?? 0;
  return Math.min(420, Math.max(80, 70 + count * 28));
}

function destroyVirtualList() {
  const vl = view.virtualList;
  if (!vl) return;
  for (const el of vl.mounted.values()) el._contentController?.abort();
  if (vl.observer) vl.observer.disconnect();
  if (vl.raf !== null && vl.raf !== undefined) {
    if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(vl.raf);
    else clearTimeout(vl.raf);
  }
  view.virtualList = null;
}

function recomputeVirtualOffsets(vl) {
  const offsets = new Array(vl.blocks.length + 1);
  offsets[0] = 0;
  for (let i = 0; i < vl.blocks.length; i += 1) {
    offsets[i + 1] = offsets[i] + Math.max(1, vl.heights[i] || 0);
  }
  vl.offsets = offsets;
}

function updateVirtualPositions(vl) {
  if (!vl?.canvas?.isConnected) return;
  vl.canvas.style.height = `${vl.offsets[vl.offsets.length - 1] || 0}px`;
  for (const [index, el] of vl.mounted) {
    el.style.top = `${vl.offsets[index]}px`;
  }
}

function measureVirtualBlock(vl, index, height, initial = false) {
  if (!vl || index < 0 || index >= vl.blocks.length) return;
  const nextHeight = Math.max(1, Math.ceil(height));
  const oldHeight = vl.heights[index] || 80;
  if (vl.measured[index] && Math.abs(nextHeight - oldHeight) < 1) return;
  const scroll = vl.scroll;
  const above = scroll && vl.offsets[index] + oldHeight <= scroll.scrollTop + 1;
  vl.heights[index] = nextHeight;
  vl.measured[index] = true;
  recomputeVirtualOffsets(vl);
  updateVirtualPositions(vl);
  if (scroll && !initial) {
    if (vl.stickToBottom) {
      scroll.scrollTop = scroll.scrollHeight;
    } else if (above) {
      scroll.scrollTop += nextHeight - oldHeight;
    }
  }
}

function mountVirtualBlock(vl, index) {
  if (vl.mounted.has(index)) return vl.mounted.get(index);
  const block = vl.blocks[index];
  let el;
  if (block.prebuiltEl) {
    el = document.createElement('div');
    el.className = 'agent-virtual-block';
    el.append(block.prebuiltEl);
  } else {
    el = renderBlockElement(block, vl.context);
  }
  el.dataset.virtualIndex = String(index);
  el.style.position = 'absolute';
  el.style.left = '0';
  el.style.right = '0';
  el.style.top = `${vl.offsets[index]}px`;
  vl.canvas.append(el);
  vl.mounted.set(index, el);
  if (vl.observer) vl.observer.observe(el);
  measureVirtualBlock(vl, index, el.getBoundingClientRect().height);
  return el;
}

function unmountVirtualBlock(vl, index) {
  const el = vl.mounted.get(index);
  if (!el) return;
  el._contentController?.abort();
  if (vl.observer) vl.observer.unobserve(el);
  el.remove();
  vl.mounted.delete(index);
}

function updateVirtualBlocks(vl = view.virtualList) {
  if (!vl?.canvas?.isConnected) return;
  const scroll = vl.scroll;
  const scrollTop = scroll ? scroll.scrollTop : 0;
  const viewport = scroll ? scroll.clientHeight || window.innerHeight : window.innerHeight;
  const top = scrollTop - 600;
  const bottom = scrollTop + viewport + 600;
  const offsets = vl.offsets;
  const lastIndex = vl.blocks.length - 1;
  const keep = new Set();
  if (lastIndex >= 0) keep.add(lastIndex);
  for (let i = 0; i < vl.blocks.length; i += 1) {
    if (offsets[i + 1] >= top && offsets[i] <= bottom) keep.add(i);
  }
  for (const index of [...vl.mounted.keys()]) {
    if (!keep.has(index)) unmountVirtualBlock(vl, index);
  }
  let mountedAny = false;
  for (const index of keep) {
    if (!vl.mounted.has(index)) {
      mountVirtualBlock(vl, index);
      mountedAny = true;
    }
  }
  updateVirtualPositions(vl);
  if (mountedAny) scheduleVirtualUpdate();
}

function scheduleVirtualUpdate() {
  const vl = view.virtualList;
  if (!vl || vl.raf !== null) return;
  const run = () => {
    vl.raf = null;
    if (view.virtualList === vl) updateVirtualBlocks(vl);
  };
  if (typeof requestAnimationFrame === 'function') vl.raf = requestAnimationFrame(run);
  else vl.raf = setTimeout(run, 16);
}

function refreshVirtualLiveBlock() {
  const vl = view.virtualList;
  if (!vl) return;
  const last = vl.blocks.length - 1;
  if (last < 0) return;
  const el = vl.mounted.get(last) ?? mountVirtualBlock(vl, last);
  if (el) measureVirtualBlock(vl, last, el.getBoundingClientRect().height);
  scheduleVirtualUpdate();
}

function liveBlockElement() {
  if (view.activeTab !== 'main') return null;
  const vl = view.virtualList;
  if (!vl) return messagesEl();
  let last = vl.blocks.length - 1;
  if (last < 0) {
    vl.blocks.push({ turnNumber: null, userTurn: null, messages: [] });
    vl.heights.push(80);
    vl.measured.push(false);
    recomputeVirtualOffsets(vl);
    last = 0;
  }
  if (!vl.mounted.has(last)) mountVirtualBlock(vl, last);
  return vl.mounted.get(last) ?? messagesEl();
}

function transientContainer() {
  const vl = view.virtualList;
  if (vl?.tail?.isConnected) return vl.tail;
  return messagesEl();
}

function appendVirtualOptimisticUser(wrap) {
  const vl = view.virtualList;
  if (!vl) {
    messagesEl()?.append(wrap);
    return;
  }
  vl.tail?.querySelector('.agent-empty')?.remove();
  const block = { turnNumber: null, userTurn: null, messages: [], prebuiltEl: wrap };
  const index = vl.blocks.length;
  vl.blocks.push(block);
  vl.heights.push(Math.max(60, Math.ceil(wrap.offsetHeight || 60) + 16));
  vl.measured.push(false);
  recomputeVirtualOffsets(vl);
  const el = document.createElement('div');
  el.className = 'agent-virtual-block';
  el.append(wrap);
  el.dataset.virtualIndex = String(index);
  el.style.position = 'absolute';
  el.style.left = '0';
  el.style.right = '0';
  el.style.top = `${vl.offsets[index]}px`;
  vl.canvas.append(el);
  vl.mounted.set(index, el);
  if (vl.observer) vl.observer.observe(el);
  updateVirtualPositions(vl);
  measureVirtualBlock(vl, index, el.getBoundingClientRect().height);
  scheduleVirtualUpdate();
  scrollToBottom();
}

// suggest_next_steps 是 Agent 的 UI 建议元数据工具，不是 DSH 风格的工作过程步骤；
// 它的调用和结果不进入“思考过程”展示，建议胶囊仍从消息记录中解析。
const HIDDEN_PROCESS_TOOLS = new Set(['suggest_next_steps']);

function renderBlockElement(block, context) {
  const el = document.createElement('div');
  el.className = 'agent-virtual-block';
  if (block.userTurn != null) el.classList.add('agent-turn-block');
  const contentController = new AbortController();
  el._contentController = contentController;
  const contentSignal = contentController.signal;
  const pendingContexts = [];
  const toolNames = new Map();
  const toolCards = new Map();
  let currentProcess = null;
  let rendered = 0;
  const turnNumber = block.turnNumber ?? context.turnOffset;
  const ensureProcess = () => {
    if (!currentProcess) {
      currentProcess = createProcessGroup();
      el.append(currentProcess.details);
      rendered += 1;
    }
    return currentProcess;
  };
  const addStep = (label, node) => {
    addProcessStep(ensureProcess(), label, node);
  };
  // 与 DSH 一致：可见 assistant 回复结束当前过程分组并输出独立正文；
  // 回复之后的新工具步骤会开启新的过程分组。
  const endProcess = () => {
    currentProcess = null;
  };
  const flushContexts = () => {
    for (const message of pendingContexts.splice(0)) {
      const wrapper = document.createElement('div');
      wrapper.append(renderSystemContext(message));
      addStep(contextStepLabel(message), wrapper);
    }
  };
  for (const message of block.messages ?? []) {
    const sourceMessageIndex = context.messageIndexes?.get(message) ?? null;
    if (message.role === 'system') {
      pendingContexts.push(message);
      continue;
    }
    if (message.role === 'user') {
      endProcess();
      const turn = block.userTurn ?? turnNumber;
      let time = context.userTimes[turn - 1];
      if (time === undefined && turn === context.totalUsers) time = context.lastUserAt;
      const displayContent = context.userPrompts[turn - 1] ?? message.content;
      const attachments = context.userAttachments[turn - 1] ?? [];
      const summaries =
        sourceMessageIndex != null
          ? context.interactionSummaries?.get(sourceMessageIndex) ?? null
          : null;
      el.append(buildUserMessageNode(displayContent, turn, time, attachments, summaries));
      flushContexts();
      rendered += 1;
      continue;
    }
    if (message.role === 'assistant' && (message.tool_calls?.length ?? 0) > 0) {
      flushContexts();
      for (const call of message.tool_calls ?? []) {
        toolNames.set(call.id, call.name);
      }
      const reasoningText = String(message.reasoning_content ?? '').trim();
      if (reasoningText) addStep('思考', createReasoningNode(message.reasoning_content));
      if (String(message.content ?? '').trim()) {
        // 带工具调用的 assistant 正文是用户可见的阶段回复（例如 grilling 的问题清单），
        // 不塞进默认折叠的「思考过程」：阶段回复结束前面的组，随后工具调用开启新组。
        const wrapper = document.createElement('div');
        wrapper.className = 'agent-msg';
        appendAssistantMessage(
          wrapper,
          { ...message, tool_calls: [] },
          [],
          contentSignal,
          sourceMessageIndex,
          context.readOnly,
        );
        el.append(wrapper);
        endProcess();
        rendered += 1;
      }
      for (const call of message.tool_calls ?? []) {
        if (HIDDEN_PROCESS_TOOLS.has(call.name)) continue;
        const wrapper = document.createElement('div');
        const card = appendToolCard(wrapper, call);
        toolCards.set(call.id, card);
        addStep(toolCallStepLabel(call), wrapper);
      }
      continue;
    }
    if (message.role === 'tool') {
      flushContexts();
      const toolName = toolNames.get(message.tool_call_id);
      if (HIDDEN_PROCESS_TOOLS.has(toolName)) continue;
      const card = toolCards.get(message.tool_call_id);
      if (card) {
        appendToolOutput(card, message, toolName);
        continue;
      }
      const wrapper = document.createElement('div');
      appendToolResult(wrapper, message, toolName);
      addStep(toolResultStepLabel(message, toolName), wrapper);
      continue;
    }
    flushContexts();
    if (message.role === 'assistant') {
      const reasoningText = String(message.reasoning_content ?? '').trim();
      if (reasoningText) addStep('思考', createReasoningNode(message.reasoning_content));
      if (!String(message.content ?? '').trim()) {
        // 只有思考、没有可见正文的 assistant 步骤属于过程组，不单独占一个正文节点、也不结束过程组。
        continue;
      }
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      appendAssistantMessage(
        wrapper,
        message,
        [],
        contentSignal,
        sourceMessageIndex,
        context.readOnly,
      );
      el.append(wrapper);
      endProcess();
      rendered += 1;
    } else {
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      const content = document.createElement('div');
      content.className = 'agent-content';
      content.innerHTML = renderMarkdown(message.content);
      wrapper.append(content);
      el.append(wrapper);
      endProcess();
      rendered += 1;
    }
  }
  flushContexts();
  if (context.turnEndBlocks?.has(block)) {
    const turnCalls = context.turnToolCalls?.get(turnNumber) ?? [];
    if (turnCalls.length > 0) {
      const fileHost = document.createElement('div');
      fileHost.className = 'agent-turn-files-host';
      el.append(fileHost);
      const turnCompleted = !(context.running && turnNumber === context.activeTurn);
      enhanceTurnFiles(fileHost, turnCalls, turnNumber, contentSignal, turnCompleted);
    }
    const stats = context.turnStatsByTurn?.get(turnNumber);
    if (stats) {
      const node = renderTurnStatsNode(stats);
      if (node) el.append(node);
    }
  }
  return el;
}

function renderTurnStatsNode(stats) {
  const durationMs = Number(stats?.duration_ms ?? 0);
  const usage = stats?.usage ?? {};
  const subagentUsage = stats?.subagent_usage ?? {};
  const total = consumedTokenCount(usage);
  const subagent = consumedTokenCount(subagentUsage);
  if (!(durationMs > 0) && !(total > 0)) return null;
  const node = document.createElement('div');
  node.className = 'agent-turn-stats';
  const parts = [];
  if (durationMs > 0) parts.push(`用时 ${formatElapsedDuration(durationMs)}`);
  if (total > 0) {
    parts.push(`消耗 ${formatTokenUnit(total)} tokens`);
    parts.push(tokenUsageBreakdown(usage));
  }
  if (subagent > 0) parts.push(`含子会话 ${formatTokenUnit(subagent)} tokens`);
  node.textContent = parts.join(' · ');
  return node;
}

function renderMessages(messages, options = {}) {
  const scroller = byId('messages_scroll');
  const previousScrollTop = scroller ? scroller.scrollTop : 0;
  const follow = options.autoScroll === false ? false : view.followBottom !== false;
  clearMessages();
  view.liveProcess = view.liveReasoning = null;
  view.stream = null;
  view.liveToolCards.clear();
  const container = messagesEl();
  if (!container) return;
  const userTimes = Array.isArray(options.userTimes) ? options.userTimes : [];
  const userPrompts = Array.isArray(options.userPrompts) ? options.userPrompts : [];
  const userAttachments = Array.isArray(options.userAttachments) ? options.userAttachments : [];
  const lastUserAt = options.lastUserAt ?? null;
  const turnOffset = Number(options.userTurnOffset ?? 0);
  const messageOffset = Number(options.messageOffset ?? 0);
  const messageIndexes = new Map();
  const interactionSummaries = new Map();
  (messages ?? []).forEach((message, index) => {
    const sourceIndex = messageOffset + index;
    messageIndexes.set(message, sourceIndex);
    if (
      message.role === 'user' &&
      Array.isArray(message.interaction_responses) &&
      message.interaction_responses.length > 0
    ) {
      interactionSummaries.set(
        sourceIndex,
        interactionSystem.describeResponses(message.interaction_responses, messages ?? [], messageOffset),
      );
    }
  });
  const totalUsers =
    (messages ?? []).filter((message) => message.role === 'user').length + turnOffset;
  const blocks = groupMessagesIntoBlocks(messages ?? [], turnOffset);
  const turnToolCalls = toolCallsByTurn(messages ?? [], turnOffset);
  const turnStats = Array.isArray(options.turnStats) ? options.turnStats : [];
  const turnStatsByTurn = new Map(
    turnStats
      .filter((item) => item && Number.isFinite(Number(item.turn)))
      .map((item) => [Number(item.turn), item]),
  );
  const lastBlockByTurn = new Map();
  blocks.forEach((block, index) => {
    if (block.turnNumber != null) lastBlockByTurn.set(block.turnNumber, index);
  });
  const turnEndBlocks = new Set(
    [...lastBlockByTurn.values()].map((index) => blocks[index]).filter(Boolean),
  );
  const runningTurn = !options.readOnly && Boolean(view.running);
  let activeTurn = null;
  if (runningTurn) {
    for (let index = blocks.length - 1; index >= 0; index -= 1) {
      if (blocks[index].turnNumber != null) {
        activeTurn = blocks[index].turnNumber;
        break;
      }
    }
  }
  container.classList.add('agent-virtualized');
  const canvas = document.createElement('div');
  canvas.className = 'agent-virtual-canvas';
  const tail = document.createElement('div');
  tail.className = 'agent-virtual-tail';
  container.append(canvas, tail);
  const cachedLayout =
    options.blockLayout &&
    layoutMatchesBlocks(options.blockLayout, blocks) &&
    Array.isArray(options.blockLayout.heights) &&
    options.blockLayout.heights.length === blocks.length
      ? options.blockLayout
      : null;
  const vl = {
    blocks,
    heights: cachedLayout
      ? cachedLayout.heights.map((height) => Math.max(1, Number(height) || 1))
      : blocks.map(estimateVirtualBlockHeight),
    measured: cachedLayout
      ? blocks.map((_, index) => Boolean(cachedLayout.measured?.[index]))
      : blocks.map(() => false),
    offsets: [],
    mounted: new Map(),
    canvas,
    tail,
    scroll: byId('messages_scroll'),
    observer: null,
    raf: null,
    adjusting: false,
    stickToBottom: follow,
    turnOffset,
    context: {
      userTimes,
      lastUserAt,
      userPrompts,
      userAttachments,
      turnToolCalls,
      turnStatsByTurn,
      turnEndBlocks,
      running: runningTurn,
      activeTurn,
      totalUsers,
      turnOffset,
      messageOffset,
      messageIndexes,
      interactionSummaries,
      readOnly: Boolean(options.readOnly),
    },
  };
  recomputeVirtualOffsets(vl);
  updateVirtualPositions(vl);
  view.virtualList = vl;
  if (typeof ResizeObserver === 'function') {
    vl.observer = new ResizeObserver((entries) => {
      if (view.virtualList !== vl) return;
      let changed = false;
      for (const entry of entries) {
        const target = entry.target;
        const index = Number(target.dataset.virtualIndex);
        if (!Number.isFinite(index)) continue;
        const before = vl.heights[index];
        const height =
          entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height;
        measureVirtualBlock(vl, index, height);
        if (vl.heights[index] !== before) changed = true;
      }
      if (changed) scheduleVirtualUpdate();
    });
  }
  renderPendingApprovals(tail);
  if (view.lastTurnError) appendErrorNode(tail, view.lastTurnError);
  if (blocks.length === 0) appendEmpty(tail);
  if (!follow && scroller) scroller.scrollTop = previousScrollTop;
  updateVirtualBlocks(vl);
  for (const [index, el] of [...vl.mounted]) {
    measureVirtualBlock(vl, index, el.getBoundingClientRect().height, true);
  }
  recomputeVirtualOffsets(vl);
  updateVirtualPositions(vl);
  if (blocks.length > 0 && follow) {
    scrollToBottom();
  } else if (scroller) {
    scroller.scrollTop = previousScrollTop;
    updateScrollBottomButton();
  }
  updateActiveTurn();
  positionTurnRail();
  if (!options.readOnly && view.running) adoptLiveProcessFromDom();
  syncRunningStatus();
}

function ensureStreamingAssistant() {
  if (
    view.stream?.node &&
    view.stream.node.isConnected &&
    view.stream.node.closest('.agent-virtual-block')
  ) {
    return view.stream;
  }
  const container = liveBlockElement();
  if (!container) return null;
  const node = document.createElement('div');
  node.className = 'agent-msg agent-assistant';
  const content = document.createElement('div');
  content.className = 'agent-content';
  node.append(content);
  container.append(node);
  view.stream = {
    node,
    content,
    text: '',
    renderController: null,
  };
  refreshVirtualLiveBlock();
  followBottom();
  return view.stream;
}

const streamingMermaidCache = new Map();
const streamingMermaidPending = new Map();
const streamingMathCache = new Map();
const streamingMathPending = new Map();

function createStreamingMathNode(entry) {
  const node = document.createElement(entry.display ? 'div' : 'span');
  node.className = `agent-math-rendered${entry.display ? ' agent-math-rendered-display' : ''}`;
  node.dataset.mathDisplay = entry.display ? 'block' : 'inline';
  node.innerHTML = entry.html;
  return node;
}

async function renderStreamingMathEntry(raw, display, theme) {
  await extensionRuntime.sync();
  const temp = document.createElement('div');
  temp.hidden = true;
  temp.setAttribute('aria-hidden', 'true');
  temp.innerHTML = renderMarkdown(raw);
  document.body.append(temp);
  const controller = new AbortController();
  try {
    await enhanceContent(temp, {
      signal: controller.signal,
      readOnly: true,
      theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
    });
    const rendered = temp.querySelector('.agent-math-rendered');
    if (!rendered?.querySelector('.katex')) return null;
    return { theme, display, raw, html: rendered.innerHTML };
  } finally {
    temp.remove();
  }
}

function renderStreamingMathPreviews(stream) {
  const nodes = [...stream.content.querySelectorAll('.agent-math-inline, .agent-math-block')];
  if (nodes.length === 0) return;
  const theme = extensionHost.theme === 'dark' ? 'dark' : 'light';
  for (const node of nodes) {
    const raw = node.textContent ?? '';
    const display =
      node.classList.contains('agent-math-block') ||
      node.classList.contains('agent-math-display') ||
      node.dataset.mathKind === 'block';
    const key = `${theme}\u0000${display ? 'block' : 'inline'}\u0000${raw}`;
    if (streamingMathCache.has(key)) {
      const entry = streamingMathCache.get(key);
      if (entry) node.replaceWith(createStreamingMathNode(entry));
      continue;
    }
    if (streamingMathPending.has(key)) continue;
    const promise = renderStreamingMathEntry(raw, display, theme)
      .then((entry) => {
        streamingMathCache.set(key, entry);
        if (!entry) return;
        if (view.stream !== stream || !stream.content?.isConnected) return;
        const current = [
          ...stream.content.querySelectorAll('.agent-math-inline, .agent-math-block'),
        ].find((candidate) => {
          const candidateDisplay =
            candidate.classList.contains('agent-math-block') ||
            candidate.classList.contains('agent-math-display') ||
            candidate.dataset.mathKind === 'block';
          return candidateDisplay === display && (candidate.textContent ?? '') === raw;
        });
        if (current) current.replaceWith(createStreamingMathNode(entry));
      })
      .catch((error) => {
        console.warn('流式公式渲染失败', error);
      })
      .finally(() => {
        streamingMathPending.delete(key);
      });
    streamingMathPending.set(key, promise);
  }
}

function completedMermaidFenceCodes(text) {
  const lines = String(text ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n');
  const blocks = [];
  let index = 0;
  while (index < lines.length) {
    const fence = lines[index].match(/^\s*(```|~~~)\s*([^\s`]*)\s*$/);
    if (!fence) {
      index += 1;
      continue;
    }
    const marker = fence[1];
    const language = (fence[2] || '').replace(/[^A-Za-z0-9_+#.-]/g, '').toLowerCase();
    index += 1;
    const code = [];
    let closed = false;
    const closePattern = new RegExp(`^\\s*${marker}\\s*$`);
    while (index < lines.length && !closePattern.test(lines[index])) {
      code.push(lines[index]);
      index += 1;
    }
    if (index < lines.length) {
      closed = true;
      index += 1;
    }
    if (closed && language === 'mermaid') blocks.push(code.join('\n'));
  }
  return blocks;
}

function createStreamingMermaidNode(entry) {
  const node = document.createElement('div');
  node.className = 'agent-mermaid-rendered';
  node.dataset.mermaidTheme = entry.theme;
  node._mermaidSource = entry.source;
  node.title = 'Mermaid 图表';
  node.innerHTML = entry.svg;
  // 全屏查看器属于 Mermaid 扩展；只有确实渲染了 Mermaid 才加载，扩展停用时
  // 这条路径不会走到，也就不会请求该模块。
  import('./agent-mermaid-viewer.js')
    .then(({ decorateMermaidNode }) => {
      if (node.isConnected) decorateMermaidNode(node, entry.source);
    })
    .catch((error) => console.warn('加载 Mermaid 查看器失败', error));
  return node;
}

async function renderStreamingMermaidEntry(code, theme) {
  await extensionRuntime.sync();
  // enhanceContent 会跳过已从文档卸载的节点，这里挂一个不可见的临时容器完成渲染。
  const temp = document.createElement('div');
  temp.hidden = true;
  temp.setAttribute('aria-hidden', 'true');
  temp.innerHTML = renderMarkdown(`\`\`\`mermaid\n${code}\n\`\`\``);
  document.body.append(temp);
  const controller = new AbortController();
  try {
    await enhanceContent(temp, {
      signal: controller.signal,
      readOnly: true,
      theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
    });
    const rendered = temp.querySelector('.agent-mermaid-rendered');
    if (!rendered?.querySelector('svg')) return null;
    // 临时渲染节点里的全屏按钮和事件监听无法序列化；缓存只保留 SVG 与文本，
    // 贴回流式节点时再按需加载查看器并绑定事件。
    const clone = rendered.cloneNode(true);
    for (const button of clone.querySelectorAll(':scope > .agent-mermaid-fullscreen')) {
      button.remove();
    }
    return { theme, source: code, svg: clone.innerHTML };
  } finally {
    temp.remove();
  }
}

// 流式阶段：已闭合的 question 围栏渲染只读选项预览，完整闭合的 mermaid 围栏直接渲染 SVG。
// 后续文本增量会重绘 Markdown，因此渲染结果按 (主题, 源码) 缓存，重绘后同步贴回。
function renderStreamingMermaidPreviews(stream) {
  const completed = completedMermaidFenceCodes(stream.text);
  if (completed.length === 0) return;
  const completedSet = new Set(completed);
  const theme = extensionHost.theme === 'dark' ? 'dark' : 'light';
  for (const block of stream.content.querySelectorAll('.md-code-block')) {
    const lang = (block.querySelector('.md-code-lang')?.textContent ?? '')
      .trim()
      .toLowerCase();
    if (lang !== 'mermaid') continue;
    const code = block.querySelector('pre code')?.textContent ?? '';
    if (!completedSet.has(code)) continue;
    const key = `${theme}\u0000${code}`;
    if (streamingMermaidCache.has(key)) {
      const entry = streamingMermaidCache.get(key);
      if (entry) block.replaceWith(createStreamingMermaidNode(entry));
      continue;
    }
    if (streamingMermaidPending.has(key)) continue;
    const promise = renderStreamingMermaidEntry(code, theme)
      .then((entry) => {
        streamingMermaidCache.set(key, entry);
        if (!entry) return;
        if (view.stream !== stream || !stream.content?.isConnected) return;
        const current = [...stream.content.querySelectorAll('.md-code-block')].find(
          (candidate) =>
            (candidate.querySelector('.md-code-lang')?.textContent ?? '')
              .trim()
              .toLowerCase() === 'mermaid' &&
            (candidate.querySelector('pre code')?.textContent ?? '') === code,
        );
        if (current) current.replaceWith(createStreamingMermaidNode(entry));
      })
      .catch((error) => {
        console.warn('流式 Mermaid 渲染失败', error);
      })
      .finally(() => {
        streamingMermaidPending.delete(key);
      });
    streamingMermaidPending.set(key, promise);
  }
}

function renderStreamingFencePreviews(stream) {
  if (!stream?.content || !stream.node?.isConnected) return;
  const text = String(stream.text ?? '');
  if (text.includes('```question') || text.includes('~~~question')) {
    stream.renderController?.abort();
    const controller = new AbortController();
    stream.renderController = controller;
    interactionSystem.renderFences(stream.content, {
      signal: controller.signal,
      sourceMessageIndex: -1,
      readOnly: false,
      ordinalBase: interactionSystem.currentTurnOrdinal('question'),
      theme: extensionHost.theme,
      locale: extensionHost.locale,
      sessionId: extensionHost.sessionId,
      workspace: extensionHost.workspace,
    });
  }
  renderStreamingMermaidPreviews(stream);
  renderStreamingMathPreviews(stream);
}

function appendStreamingTool(call) {
  const wrapper = document.createElement('div');
  const card = appendToolCard(wrapper, call);
  if (call?.id) view.liveToolCards.set(call.id, card);
  const replyNode = view.stream?.node;
  const hasReply = Boolean(replyNode && String(view.stream?.text ?? '').trim());
  view.stream = null;
  if (HIDDEN_PROCESS_TOOLS.has(call?.name)) {
    if (hasReply) {
      view.liveProcess = null;
      view.liveReasoning = null;
    } else if (replyNode?.isConnected) {
      replyNode.remove();
    }
    return;
  }
  if (hasReply) {
    // 与 DSH 一致：阶段回复结束前面的过程组，随后工具调用开启新组。
    view.liveProcess = null;
    view.liveReasoning = null;
  } else if (replyNode?.isConnected) {
    replyNode.remove();
  }
  addLiveProcessStep(toolCallStepLabel(call), wrapper);
}

function appendStreamingContent(text, className) {
  if (view.activeTab !== 'main') return;
  const container = transientContainer();
  if (!container) return;
  const node = document.createElement('div');
  node.className = className;
  node.textContent = escapeText(text);
  container.append(node);
  followBottom();
}

function createApprovalCard(request) {
  const node = document.createElement('div');
  node.className = 'agent-approval';
  node.dataset.approvalId = request.tool_call_id || '';
  const title = document.createElement('div');
  title.className = 'agent-approval-title';
  title.textContent = `工具审批 · ${request.tool_name ?? '未知工具'}`;
  const meta = document.createElement('div');
  meta.className = 'agent-approval-meta';
  const permission =
    request.permission ?? (request.requires_write ? 'write' : 'read_only');
  meta.textContent =
    permission === 'execute'
      ? '该调用会执行命令'
      : permission === 'write'
        ? '该调用会写入工作区'
        : '该调用只读';
  const pre = document.createElement('pre');
  try {
    pre.textContent = JSON.stringify(request.arguments ?? {}, null, 2);
  } catch {
    pre.textContent = escapeText(request.arguments);
  }
  const actions = document.createElement('div');
  actions.className = 'agent-approval-actions';
  const approve = setIconButton(document.createElement('button'), 'check', '批准');
  approve.classList.add('approve');
  const remember = setIconButton(
    document.createElement('button'),
    'unlock',
    '本会话始终允许此工具',
  );
  remember.classList.add('approve');
  const deny = setIconButton(document.createElement('button'), 'close', '拒绝');
  deny.classList.add('deny');
  const finish = (error) => {
    if (error) {
      meta.textContent = `审批失败：${error.message ?? error}`;
      approve.disabled = false;
      remember.disabled = false;
      deny.disabled = false;
      return;
    }
    view.pendingApprovals = view.pendingApprovals.filter(
      (item) => item.tool_call_id !== request.tool_call_id,
    );
    node.remove();
  };
  const decide = async (decision, rememberFlag = false) => {
    approve.disabled = true;
    remember.disabled = true;
    deny.disabled = true;
    try {
      const payload = {
        tool_call_id: request.tool_call_id,
        session_id: request.session_id || view.sessionId,
        decision,
      };
      if (rememberFlag) payload.remember = true;
      await ui.invoke('approve', payload);
      finish();
    } catch (error) {
      finish(error);
    }
  };
  approve.addEventListener('click', () => decide('approve'));
  remember.addEventListener('click', () => decide('approve', true));
  deny.addEventListener('click', () => decide('deny'));
  actions.append(approve, remember, deny);
  node.append(title, meta, pre, actions);
  return node;
}

function appendApproval(request) {
  if (view.activeTab !== 'main') return;
  const container = transientContainer();
  if (!container) return;
  if (
    request?.tool_call_id &&
    container.querySelector(`[data-approval-id="${CSS.escape(request.tool_call_id)}"]`)
  ) {
    return;
  }
  container.append(createApprovalCard(request));
  followBottom();
}

function renderPendingApprovals(container) {
  for (const request of view.pendingApprovals ?? []) {
    if (!request?.tool_call_id) continue;
    if (container.querySelector(`[data-approval-id="${CSS.escape(request.tool_call_id)}"]`)) {
      continue;
    }
    container.append(createApprovalCard(request));
  }
}

function formatFileSize(size) {
  const value = Number(size);
  if (!Number.isFinite(value) || value < 0) return '';
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / (1024 * 1024)).toFixed(1)} MB`;
}

function isImagePath(path) {
  return /\.(png|jpe?g|gif|webp|bmp|svg|avif)$/i.test(String(path || ''));
}

function imageMimeForPath(path) {
  const extension = String(path || '').toLowerCase().split('.').pop();
  return (
    {
      png: 'image/png',
      jpg: 'image/jpeg',
      jpeg: 'image/jpeg',
      gif: 'image/gif',
      webp: 'image/webp',
      bmp: 'image/bmp',
      svg: 'image/svg+xml',
      avif: 'image/avif',
    }[extension] || 'application/octet-stream'
  );
}

function isTextPath(path) {
  return /\.(txt|md|markdown|json|jsonc|toml|yaml|yml|xml|html|htm|css|js|mjs|cjs|ts|tsx|jsx|rs|py|go|java|c|cpp|h|hpp|sh|sql|log|csv)$/i.test(
    String(path || ''),
  );
}

function saveDownloadBlob(blob, filename) {
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = filename;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

async function openFilePath(filePath, options = {}) {
  if (!filePath) return;
  try {
    const blob = await fetchFileBlob(filePath, options);
    const declared = String(blob.type || '');
    const image = declared.startsWith('image/') || isImagePath(filePath);
    const text =
      !image &&
      (declared.startsWith('text/') || declared === 'application/json' || isTextPath(filePath));
    const name = baseName(filePath);
    if (!image && !text) {
      saveDownloadBlob(blob, name);
      return;
    }
    const mime = image
      ? declared.startsWith('image/')
        ? declared
        : imageMimeForPath(filePath)
      : declared.startsWith('text/') || declared === 'application/json'
        ? declared
        : 'text/plain';
    const data = image
      ? {
          kind: 'image',
          data_url: rememberImageObjectUrl(URL.createObjectURL(blob)),
          name,
          size: blob.size,
          mime,
        }
      : { kind: 'text', text: await blob.text(), name, size: blob.size, mime };
    const path = filePath;
    const workspace = typeof options?.workspace === 'string' ? options.workspace : '';
    const key = workspace ? `file:${workspace}:${path}` : `file:${path}`;
    let tab = view.fileTabs.find((item) => item.key === key);
    if (tab) {
      releaseFileTabUrls(tab);
      tab.data = data;
      tab.name = data.name || baseName(path);
      tab.workspace = workspace;
    } else {
      tab = { key, path, name: data.name || baseName(path), data, workspace };
      view.fileTabs.push(tab);
    }
    saveActiveTabScroll();
    view.childPaintedId = null;
    closeHeaderPopover();
    view.activeTab = key;
    hideTurnRail();
    renderChatTabs();
    renderActiveChat();
  } catch (error) {
    showToast(`打开文件失败：${error.message ?? error}`, 6000);
  }
}

async function downloadFilePath(filePath, options = {}) {
  try {
    const blob = await fetchFileBlob(filePath, options);
    saveDownloadBlob(blob, baseName(filePath));
  } catch (error) {
    showToast(`下载文件失败：${error.message ?? error}`, 6000);
  }
}

async function revealFilePath(filePath, options = {}) {
  if (!view.revealSupported) return;
  try {
    await ui.invoke(
      'reveal_path',
      {
        session_id: view.sessionId,
        path: filePath,
        ...(options?.workspace ? { workspace: options.workspace } : {}),
      },
      { timeoutMs: 15000 },
    );
  } catch (error) {
    showToast(`定位文件失败：${error.message ?? error}`, 6000);
  }
}

const settingsState = {
  tab: 'presets',
  presets: null,
  mcp: null,
  projects: null,
  extensions: null,
  preferences: null,
  generalBusy: false,
  extensionsLoading: false,
  extensionsError: '',
  extensionBusyId: null,
  editing: null,
  error: '',
};

let settingsDom = null;

function settingsActionButton(icon, title, handler, extraClass = '') {
  const button = setIconButton(document.createElement('button'), icon, title);
  button.classList.add('agent-settings-action');
  if (extraClass) button.classList.add(extraClass);
  button.addEventListener('click', (event) => {
    event.stopPropagation();
    handler();
  });
  return button;
}

function settingsHeader(title, subtitle, actions = []) {
  const wrap = document.createElement('div');
  wrap.className = 'agent-settings-tab-head';
  const text = document.createElement('div');
  const heading = document.createElement('h3');
  heading.textContent = title;
  text.append(heading);
  if (subtitle) {
    const sub = document.createElement('p');
    sub.textContent = subtitle;
    text.append(sub);
  }
  const actionWrap = document.createElement('div');
  actionWrap.className = 'agent-settings-actions';
  for (const action of actions) actionWrap.append(action);
  wrap.append(text, actionWrap);
  return wrap;
}

function settingsField(label, control, hint) {
  const field = document.createElement('label');
  field.className =
    control.type === 'checkbox'
      ? 'agent-settings-field agent-settings-field-inline'
      : 'agent-settings-field';
  const labelEl = document.createElement('span');
  labelEl.className = 'agent-settings-label';
  labelEl.textContent = label;
  field.append(labelEl, control);
  if (hint) {
    const hintEl = document.createElement('span');
    hintEl.className = 'agent-settings-hint';
    hintEl.textContent = hint;
    field.append(hintEl);
  }
  return field;
}

function settingsInput(value, placeholder = '', type = 'text') {
  const input = document.createElement('input');
  input.type = type;
  input.className = 'agent-settings-input';
  input.value = value ?? '';
  input.placeholder = placeholder;
  return input;
}

function settingsTextarea(value, placeholder = '') {
  const area = document.createElement('textarea');
  area.className = 'agent-settings-input agent-settings-textarea';
  area.value = value ?? '';
  area.placeholder = placeholder;
  return area;
}

function settingsSelect(options, value) {
  const select = document.createElement('select');
  select.className = 'agent-settings-input';
  for (const option of options) {
    const node = document.createElement('option');
    node.value = option.value;
    node.textContent = option.label;
    select.append(node);
  }
  select.value = value ?? '';
  return select;
}

function ensureSettingsModal() {
  if (settingsDom?.overlay?.isConnected) return settingsDom;
  const overlay = document.createElement('div');
  overlay.className = 'agent-settings-overlay';
  overlay.hidden = true;
  const card = document.createElement('div');
  card.className = 'agent-settings-dialog';
  card.setAttribute('role', 'dialog');
  card.setAttribute('aria-modal', 'true');
  card.setAttribute('aria-label', '设置');
  const header = document.createElement('div');
  header.className = 'agent-settings-header';
  const title = document.createElement('div');
  title.className = 'agent-settings-title';
  title.append(iconSvg('settings', 16), document.createTextNode('设置'));
  const close = settingsActionButton('close', '关闭设置', closeSettings);
  close.classList.add('agent-settings-close');
  header.append(title, close);
  const body = document.createElement('div');
  body.className = 'agent-settings-body';
  const nav = document.createElement('nav');
  nav.className = 'agent-settings-nav';
  const content = document.createElement('div');
  content.className = 'agent-settings-content';
  body.append(nav, content);
  card.append(header, body);
  overlay.append(card);
  document.body.append(overlay);
  overlay.addEventListener('click', (event) => {
    if (event.target === overlay) closeSettings();
  });
  document.addEventListener('keydown', (event) => {
    if (
      event.key === 'Escape' &&
      !overlay.hidden &&
      !document.querySelector('.agent-dialog-overlay')
    ) {
      closeSettings();
    }
  });
  settingsDom = { overlay, nav, content };
  return settingsDom;
}

async function loadSettingsData() {
  try {
    const [presetsRaw, mcpRaw, projectsRaw, preferencesRaw] = await Promise.all([
      ui.invoke('presets_list', {}, { timeoutMs: 15000 }),
      ui.invoke('mcp_list', {}, { timeoutMs: 15000 }),
      ui.invoke('projects_list', {}, { timeoutMs: 15000 }),
      ui.invoke('preferences_get', {}, { timeoutMs: 15000 }),
    ]);
    settingsState.presets = JSON.parse(presetsRaw);
    settingsState.mcp = JSON.parse(mcpRaw);
    settingsState.projects = JSON.parse(projectsRaw);
    settingsState.preferences = JSON.parse(preferencesRaw);
    view.suggestionsEnabled = settingsState.preferences?.suggestionsEnabled !== false;
    view.preferencesLoaded = true;
    renderSuggestions();
    settingsState.error = '';
  } catch (error) {
    settingsState.error = `读取设置失败：${error.message ?? error}`;
  }
  try {
    await extensionClient.load();
    settingsState.extensions = extensionClient.state;
    settingsState.extensionsError = '';
  } catch (error) {
    settingsState.extensions = extensionClient.state;
    settingsState.extensionsError = `读取扩展失败：${error.message ?? error}`;
  }
  renderSettings();
}

async function openSettings() {
  const dom = ensureSettingsModal();
  dom.overlay.hidden = false;
  settingsState.error = '';
  settingsState.editing = null;
  await loadSettingsData();
}

function closeSettings() {
  if (!settingsDom) return;
  settingsDom.overlay.hidden = true;
  settingsState.editing = null;
}

function renderSettingsNav() {
  const { nav } = ensureSettingsModal();
  nav.replaceChildren();
  const entries = [
    { id: 'general', icon: 'settings', label: '通用' },
    { id: 'presets', icon: 'settings', label: 'Agent 预设' },
    { id: 'mcp', icon: 'layers', label: 'MCP 管理' },
    { id: 'extensions', icon: 'layers', label: '扩展' },
    { id: 'projects', icon: 'folder', label: '项目管理' },
  ];
  for (const entry of entries) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-settings-nav-item${
      settingsState.tab === entry.id && !settingsState.editing ? ' active' : ''
    }`;
    button.append(iconSvg(entry.icon, 14), document.createTextNode(entry.label));
    button.addEventListener('click', () => {
      settingsState.tab = entry.id;
      settingsState.editing = null;
      renderSettings();
    });
    nav.append(button);
  }
}

function renderPresetForm(dom, editing) {
  const preset = editing.preset ?? {};
  const defaults = settingsState.presets?.defaults ?? {};
  const form = document.createElement('div');
  form.className = 'agent-settings-form';
  form.append(
    settingsHeader(editing.isNew ? '新建 Agent 预设' : '编辑 Agent 预设', '', [
      settingsActionButton('close', '取消编辑', () => {
        settingsState.editing = null;
        renderSettings();
      }),
    ]),
  );
  const name = settingsInput(preset.name, '预设名称');
  const description = settingsInput(preset.description, '说明这个预设的用途');
  const systemPrompt = settingsTextarea(
    preset.system_prompt,
    '可选：附加到系统提示词的 Agent 人格/行为指令',
  );
  const skillsRoot = settingsInput(
    preset.skills_root,
    defaults.skills_root ? `继承：${defaults.skills_root}` : '继承插件配置（留空）',
  );
  const autoApprove = settingsSelect(
    [
      { value: '', label: '继承插件配置' },
      { value: 'true', label: '自动审批' },
      { value: 'false', label: '需要人工审批' },
    ],
    preset.auto_approve === true ? 'true' : preset.auto_approve === false ? 'false' : '',
  );
  const timeout = settingsInput(
    preset.approval_timeout_secs ?? '',
    `继承：${defaults.approval_timeout_secs ?? ''} 秒`,
    'number',
  );
  const presetListDisplay = (value) =>
    Array.isArray(value) ? (value.length ? value.join(', ') : '（空）') : '';
  const presetListArg = (value) => {
    const text = value.trim();
    if (!text) return null;
    if (text === '（空）') return [];
    return text.split(/[,，]/).map((item) => item.trim()).filter(Boolean);
  };
  const toolGroups = settingsInput(
    presetListDisplay(preset.tool_groups),
    '继承插件配置（留空）；逗号分隔，如 core, web, host_read, svcd, flow；输入（空）表示全部',
  );
  const hostTools = settingsInput(
    presetListDisplay(preset.host_tools),
    '留空不限制；逗号分隔 canonical 名或可读名；输入（空）表示禁用全部宿主工具',
  );
  const residentHostTools = settingsInput(
    presetListDisplay(preset.resident_host_tools),
    '留空继承插件配置；逗号分隔 canonical 名或可读名，如 deck_context；输入（空）表示不注册顶层宿主工具',
  );
  const residentBuiltinTools = settingsInput(
    presetListDisplay(preset.resident_builtin_tools),
    '留空继承全局策略；逗号分隔内置工具名，如 read_file, grep, exec；输入（空）表示不额外常驻',
  );
  form.append(
    settingsField('名称', name),
    settingsField('描述', description),
    settingsField('附加系统提示词', systemPrompt, '只影响该预设组装的 Agent；模型在输入框工具栏按会话选择'),
    settingsField('技能目录', skillsRoot),
    settingsField('审批策略', autoApprove),
    settingsField('审批超时（秒）', timeout, '10–3600，留空继承插件配置'),
    settingsField('工具组', toolGroups, '留空继承插件配置；空列表表示全部工具组；控制内置工具与宿主工具，不影响外部 MCP 工具'),
    settingsField('宿主工具白名单', hostTools, '留空不限制；空列表表示禁用全部宿主工具'),
    settingsField('顶层宿主工具', residentHostTools, '直接注册到模型顶层工具列表；留空继承插件配置，最多 16 个'),
    settingsField('顶层内置工具', residentBuiltinTools, '即使处于按需加载模式也常驻顶层；留空继承全局策略，输入（空）表示不额外常驻'),
  );
  const save = document.createElement('button');
  save.type = 'button';
  save.className = 'agent-settings-primary';
  save.append(iconSvg('check', 14), document.createTextNode('保存预设'));
  save.title = '保存预设';
  save.setAttribute('aria-label', '保存预设');
  save.addEventListener('click', async () => {
    const args = {
      name: name.value.trim(),
      description: description.value.trim(),
      system_prompt: systemPrompt.value.trim() || null,
      skills_root: skillsRoot.value.trim() || null,
      auto_approve: autoApprove.value === '' ? null : autoApprove.value === 'true',
      approval_timeout_secs: timeout.value.trim() ? Number(timeout.value.trim()) : null,
      tool_groups: presetListArg(toolGroups.value),
      host_tools: presetListArg(hostTools.value),
      resident_host_tools: presetListArg(residentHostTools.value),
      resident_builtin_tools: presetListArg(residentBuiltinTools.value),
    };
    if (!editing.isNew && preset.id) args.id = preset.id;
    try {
      await ui.invoke('preset_save', args, { timeoutMs: 15000 });
      settingsState.editing = null;
      await refresh();
      await loadSettingsData();
    } catch (error) {
      showError(`保存预设失败：${error.message ?? error}`);
    }
  });
  form.append(save);
  dom.content.append(form);
}

function renderPresetsTab(dom) {
  const data = settingsState.presets;
  if (!data) return;
  dom.content.append(
    settingsHeader(
      'Agent 预设',
      '预设定义 Agent 的组合（技能目录、附加系统提示词、审批行为与宿主工具）；切换预设只改变 Agent 能力，不改变会话模型选择。',
      [
        settingsActionButton('plus', '新建预设', () => {
          settingsState.editing = { isNew: true, preset: {} };
          renderSettings();
        }),
      ],
    ),
  );
  const list = document.createElement('div');
  list.className = 'agent-settings-list';
  for (const preset of data.presets ?? []) {
    const card = document.createElement('div');
    card.className = `agent-settings-card${preset.active ? ' active' : ''}`;
    const info = document.createElement('div');
    info.className = 'agent-settings-card-info';
    const name = document.createElement('div');
    name.className = 'agent-settings-card-title';
    name.textContent = preset.name;
    const id = document.createElement('code');
    id.textContent = preset.id;
    name.append(' ', id);
    const desc = document.createElement('div');
    desc.className = 'agent-settings-card-desc';
    desc.textContent = preset.description || '（无描述）';
    const meta = document.createElement('div');
    meta.className = 'agent-settings-card-meta';
    const tags = [preset.builtin ? '内置' : '自定义', preset.active ? '使用中' : ''];
    if (preset.customized) tags.push('已修改');
    if (preset.system_prompt) tags.push('附加提示词');
    if (preset.skills_root) tags.push('自定义技能');
    if (preset.auto_approve === true) tags.push('自动审批');
    if (preset.auto_approve === false) tags.push('人工审批');
    if (Array.isArray(preset.tool_groups)) {
      tags.push(preset.tool_groups.length ? `工具组 ${preset.tool_groups.join('、')}` : '工具组（空）');
    }
    if (Array.isArray(preset.host_tools)) {
      tags.push(preset.host_tools.length ? '宿主工具白名单' : '宿主工具（空）');
    }
    if (Array.isArray(preset.resident_host_tools)) {
      tags.push(
        preset.resident_host_tools.length
          ? `顶层宿主工具 ${preset.resident_host_tools.length} 个`
          : '顶层宿主工具（空）',
      );
    }
    meta.textContent = tags.filter(Boolean).join(' · ');
    info.append(name, desc, meta);
    const actions = document.createElement('div');
    actions.className = 'agent-settings-actions';
    if (!preset.active) {
      actions.append(
        settingsActionButton('check', '设为默认预设', async () => {
          try {
            await ui.invoke('preset_activate', { id: preset.id }, { timeoutMs: 15000 });
            await refresh();
            await loadSettingsData();
          } catch (error) {
            showError(`切换预设失败：${error.message ?? error}`);
          }
        }),
      );
    }
    actions.append(
      settingsActionButton('edit', '编辑预设', () => {
        settingsState.editing = { isNew: false, preset };
        renderSettings();
      }),
    );
    if (!preset.builtin) {
      actions.append(
        settingsActionButton(
          'trash',
          preset.active ? '当前预设不能删除' : '删除预设',
          async () => {
            const result = await openAgentDialog({
              title: '删除预设',
              message: `删除预设“${preset.name}”？`,
              confirmIcon: 'trash',
              confirmTitle: '删除',
              danger: true,
            });
            if (!result.confirmed) return;
            try {
              await ui.invoke('preset_delete', { id: preset.id }, { timeoutMs: 15000 });
              await loadSettingsData();
            } catch (error) {
              showError(`删除预设失败：${error.message ?? error}`);
            }
          },
          preset.active ? 'disabled' : '',
        ),
      );
    } else if (preset.customized) {
      actions.append(
        settingsActionButton('refresh', '恢复初始预设', async () => {
          try {
            await ui.invoke('preset_reset', { id: preset.id }, { timeoutMs: 15000 });
            await refresh();
            await loadSettingsData();
          } catch (error) {
            showError(`恢复初始预设失败：${error.message ?? error}`);
          }
        }),
      );
    }
    actions.querySelectorAll('.disabled').forEach((button) => {
      button.disabled = true;
    });
    card.append(info, actions);
    list.append(card);
  }
  dom.content.append(list);
}

function renderMcpForm(dom, editing) {
  const server = editing.server ?? {};
  const projects = settingsState.mcp?.projects ?? [];
  const coreServers = settingsState.mcp?.core_servers ?? [];
  const form = document.createElement('div');
  form.className = 'agent-settings-form';
  form.append(
    settingsHeader(editing.isNew ? '分配 MCP 服务器到项目' : '编辑 MCP 项目分配', '', [
      settingsActionButton('close', '取消编辑', () => {
        settingsState.editing = null;
        renderSettings();
      }),
    ]),
  );
  const name =
    editing.isNew && coreServers.length > 0
      ? settingsSelect(
          coreServers.map((item) => ({
            value: item.name,
            label: `${item.name}（${item.transport}）`,
          })),
          server.name || coreServers[0].name,
        )
      : settingsInput(server.name, '服务器名称');
  if (!editing.isNew) name.readOnly = true;
  const description = settingsInput(server.description, '用途说明');
  const allProjects = document.createElement('input');
  allProjects.type = 'checkbox';
  allProjects.checked = Boolean(server.all_projects);
  const enabled = document.createElement('input');
  enabled.type = 'checkbox';
  enabled.checked = server.enabled !== false;
  const topLevel = document.createElement('input');
  topLevel.type = 'checkbox';
  topLevel.checked = Boolean(server.top_level);
  const allowTools = settingsInput(
    (server.allow_tools ?? []).join(', '),
    '允许的工具，逗号分隔；留空=全部（保留能力除外），支持 prefix*',
  );
  const denyTools = settingsInput(
    (server.deny_tools ?? []).join(', '),
    '禁止的工具，逗号分隔，支持 prefix*',
  );
  const projectBoxes = [];
  const projectList = document.createElement('div');
  projectList.className = 'agent-settings-projects';
  for (const project of projects) {
    const label = document.createElement('label');
    label.className = 'agent-settings-check';
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.value = project;
    box.checked = (server.projects ?? []).includes(project);
    projectBoxes.push(box);
    label.append(box, document.createTextNode(project));
    projectList.append(label);
  }
  form.append(
    settingsField('核心 server', name, '来自系统组件 MCP 出站客户端的 servers 配置'),
    settingsField('描述', description),
    settingsField('启用', enabled),
    settingsField('作为顶层工具', topLevel, '勾选后把该记录经允许/禁止过滤后的全部工具直接置顶；不勾选仍可从工具目录搜索调用'),
    settingsField('允许工具', allowTools, '留空=全部；逗号分隔；支持 prefix*'),
    settingsField('禁止工具', denyTools, '优先于允许列表；逗号分隔；支持 prefix*'),
    settingsField('所有项目使用', allProjects),
    settingsField('指定项目使用', projectList),
  );
  const save = document.createElement('button');
  save.type = 'button';
  save.className = 'agent-settings-primary';
  save.append(iconSvg('check', 14), document.createTextNode('保存分配'));
  save.title = '保存 MCP 项目分配';
  save.setAttribute('aria-label', '保存 MCP 项目分配');
  save.addEventListener('click', async () => {
    const payload = {
      name: name.value.trim(),
      description: description.value.trim(),
      projects: projectBoxes.filter((box) => box.checked).map((box) => box.value),
      all_projects: allProjects.checked,
      enabled: enabled.checked,
      top_level: topLevel.checked,
      allow_tools: allowTools.value
        .split(',')
        .map((item) => item.trim())
        .filter(Boolean),
      deny_tools: denyTools.value
        .split(',')
        .map((item) => item.trim())
        .filter(Boolean),
    };
    if (!editing.isNew && server.id) payload.id = server.id;
    try {
      await ui.invoke('mcp_save', payload, { timeoutMs: 15000 });
      settingsState.editing = null;
      await loadSettingsData();
    } catch (error) {
      showError(`保存 MCP 配置失败：${error.message ?? error}`);
    }
  });
  form.append(save);
  dom.content.append(form);
}

function renderMcpTab(dom) {
  const data = settingsState.mcp;
  if (!data) return;
  const coreServers = Array.isArray(data.core_servers) ? data.core_servers : [];
  const assignments = new Map((data.servers ?? []).map((server) => [server.name, server]));
  dom.content.append(
    settingsHeader(
      'MCP 管理',
      '复用系统组件 MCP 出站客户端的 server；这里只配置哪些项目可以使用，具体传输/凭据在系统组件配置中维护。',
      [
        settingsActionButton('search', 'MCP 诊断', async () => {
          try {
            const raw = await ui.invoke('mcp_diagnostics', {}, { timeoutMs: 30000 });
            settingsState.mcpDiagnostics = JSON.parse(raw);
            renderSettings();
          } catch (error) {
            showError(`MCP 诊断失败：${error.message ?? error}`);
          }
        }),
        settingsActionButton('plus', '新增 MCP 项目分配', () => {
          settingsState.editing = { isNew: true, server: { name: '' } };
          renderSettings();
        }),
      ],
    ),
  );
  if (data.core_error) {
    const warning = document.createElement('div');
    warning.className = 'agent-settings-empty';
    warning.textContent = `读取宿主 MCP 核心失败：${data.core_error}`;
    dom.content.append(warning);
  }
  const list = document.createElement('div');
  list.className = 'agent-settings-list';
  for (const core of coreServers) {
    const server = assignments.get(core.name);
    const card = document.createElement('div');
    card.className = 'agent-settings-card';
    const info = document.createElement('div');
    info.className = 'agent-settings-card-info';
    const title = document.createElement('div');
    title.className = 'agent-settings-card-title';
    title.textContent = core.name;
    const desc = document.createElement('div');
    desc.className = 'agent-settings-card-desc';
    desc.textContent = `${core.transport || '未知传输'}${server?.description ? ` · ${server.description}` : ''}`;
    const meta = document.createElement('div');
    meta.className = 'agent-settings-card-meta';
    const scope = !server
      ? '未分配给项目'
      : server.all_projects
        ? '所有项目'
        : (server.projects ?? []).length > 0
          ? (server.projects ?? []).join('、')
          : '未指定项目';
    const policy = server
      ? [
          (server.allow_tools ?? []).length > 0
            ? `允许 ${(server.allow_tools ?? []).join('、')}`
            : '',
          (server.deny_tools ?? []).length > 0
            ? `禁止 ${(server.deny_tools ?? []).join('、')}`
            : '',
        ]
          .filter(Boolean)
          .join(' · ')
      : '';
    meta.textContent = `${scope} · ${server?.enabled === false ? '已停用' : '已启用'}${server?.top_level ? ' · 作为顶层工具' : ''}${policy ? ` · ${policy}` : ''}`;
    info.append(title, desc, meta);
    const actions = document.createElement('div');
    actions.className = 'agent-settings-actions';
    actions.append(
      settingsActionButton('edit', '编辑 MCP 项目分配', () => {
        settingsState.editing = {
          isNew: !server,
          server: server ?? { name: core.name, description: core.transport || '' },
        };
        renderSettings();
      }),
    );
    if (server) {
      actions.append(
        settingsActionButton('trash', '移除 MCP 项目分配', async () => {
          const result = await openAgentDialog({
            title: '移除 MCP 项目分配',
            message: `移除“${core.name}”的项目分配？不会修改宿主 MCP 核心配置。`,
            confirmIcon: 'trash',
            confirmTitle: '移除',
            danger: true,
          });
          if (!result.confirmed) return;
          try {
            await ui.invoke('mcp_delete', { id: server.id }, { timeoutMs: 15000 });
            await loadSettingsData();
          } catch (error) {
            showError(`移除 MCP 项目分配失败：${error.message ?? error}`);
          }
        }),
      );
    }
    card.append(info, actions);
    list.append(card);
  }
  const coreNames = new Set(coreServers.map((server) => server.name));
  for (const server of data.servers ?? []) {
    if (coreNames.has(server.name)) continue;
    const card = document.createElement('div');
    card.className = 'agent-settings-card';
    const info = document.createElement('div');
    info.className = 'agent-settings-card-info';
    const title = document.createElement('div');
    title.className = 'agent-settings-card-title';
    title.textContent = server.name;
    const desc = document.createElement('div');
    desc.className = 'agent-settings-card-desc';
    desc.textContent = '项目分配存在，但宿主 MCP 核心当前未报告该 server';
    const meta = document.createElement('div');
    meta.className = 'agent-settings-card-meta';
    const scope = server.all_projects
      ? '所有项目'
      : (server.projects ?? []).length > 0
        ? (server.projects ?? []).join('、')
        : '未指定项目';
    meta.textContent = `${scope} · ${server.enabled === false ? '已停用' : '已启用'}`;
    info.append(title, desc, meta);
    const actions = document.createElement('div');
    actions.className = 'agent-settings-actions';
    actions.append(
      settingsActionButton('edit', '编辑 MCP 项目分配', () => {
        settingsState.editing = { isNew: false, server };
        renderSettings();
      }),
      settingsActionButton('trash', '移除 MCP 项目分配', async () => {
        try {
          await ui.invoke('mcp_delete', { id: server.id }, { timeoutMs: 15000 });
          await loadSettingsData();
        } catch (error) {
          showError(`移除 MCP 项目分配失败：${error.message ?? error}`);
        }
      }),
    );
    card.append(info, actions);
    list.append(card);
  }
  if (coreServers.length === 0 && (data.servers ?? []).length === 0) {
    const empty = document.createElement('div');
    empty.className = 'agent-settings-empty';
    empty.textContent =
      '宿主 MCP 核心暂无已配置 server；请先在系统组件 MCP 出站客户端中添加 servers，或手动新增项目分配。';
    list.append(empty);
  }
  dom.content.append(list);
  const diagnostics = settingsState.mcpDiagnostics;
  if (diagnostics) {
    const panel = document.createElement('div');
    panel.className = 'agent-settings-list';
    const title = document.createElement('div');
    title.className = 'agent-settings-card-title';
    title.textContent = 'MCP 诊断';
    panel.append(title);
    for (const server of diagnostics.servers ?? []) {
      const card = document.createElement('div');
      card.className = 'agent-settings-card';
      const info = document.createElement('div');
      info.className = 'agent-settings-card-info';
      const head = document.createElement('div');
      head.className = 'agent-settings-card-title';
      head.textContent = server.name;
      const meta = document.createElement('div');
      meta.className = 'agent-settings-card-meta';
      const stateLabel =
        {
          loading: '工具清单读取中',
          missing: '工具清单尚未预取',
          failed: '工具清单读取失败',
          stale: '工具清单缓存已过期',
          unassigned: '工具清单未加载',
        }[server.state] ?? '';
      meta.textContent = server.error
        ? `错误：${server.error}`
        : `${(server.tools ?? []).length} 个工具${server.assigned ? '' : ' · 未分配'}${stateLabel ? ` · ${stateLabel}` : ''}`;
      info.append(head, meta);
      card.append(info);
      for (const tool of server.tools ?? []) {
        const row = document.createElement('label');
        row.className = 'agent-settings-check';
        const box = document.createElement('input');
        box.type = 'checkbox';
        box.checked = Boolean(tool.allowed);
        box.disabled = !server.assigned;
        box.addEventListener('change', async () => {
          try {
            await ui.invoke(
              'mcp_toggle_tool',
              { server: server.name, tool: tool.name, allowed: box.checked },
              { timeoutMs: 15000 },
            );
            const raw = await ui.invoke('mcp_diagnostics', {}, { timeoutMs: 30000 });
            settingsState.mcpDiagnostics = JSON.parse(raw);
            await loadSettingsData();
          } catch (error) {
            box.checked = !box.checked;
            showError(`切换工具失败：${error.message ?? error}`);
          }
        });
        row.append(
          box,
          document.createTextNode(
            `${tool.name}${tool.read_only ? '（只读）' : ''}${tool.allowed ? '' : '（禁用）'}`,
          ),
        );
        card.append(row);
      }
      panel.append(card);
    }
    dom.content.append(panel);
  }
}

function renderProjectsTab(dom) {
  const data = settingsState.projects;
  if (!data) return;
  projectController.renderProjectsTab(dom, data);
}

async function refreshExtensionsSettings() {
  if (settingsState.extensionsLoading) return;
  settingsState.extensionsLoading = true;
  settingsState.extensionsError = '';
  renderSettings();
  try {
    await extensionClient.load({ refresh: true });
    settingsState.extensions = extensionClient.state;
  } catch (error) {
    settingsState.extensions = extensionClient.state;
    settingsState.extensionsError = `刷新扩展失败：${error.message ?? error}`;
  } finally {
    settingsState.extensionsLoading = false;
    if (settingsState.tab === 'extensions') renderSettings();
  }
}

async function toggleExtensionSetting(extension, enabled) {
  if (settingsState.extensionBusyId) return;
  settingsState.extensionBusyId = extension.id;
  settingsState.extensionsError = '';
  renderSettings();
  try {
    await extensionClient.setEnabled(extension.id, enabled);
    settingsState.extensions = extensionClient.state;
  } catch (error) {
    settingsState.extensionsError = `切换扩展失败：${error.message ?? error}`;
  } finally {
    settingsState.extensionBusyId = null;
    if (settingsState.tab === 'extensions') renderSettings();
  }
}

function renderExtensionsTab(dom) {
  renderExtensionSettings(dom.content, {
    data: settingsState.extensions || extensionClient.state,
    loading: settingsState.extensionsLoading,
    error: settingsState.extensionsError,
    busyId: settingsState.extensionBusyId,
    onRefresh: refreshExtensionsSettings,
    onToggle: toggleExtensionSetting,
  });
}

function renderGeneralTab(dom) {
  const preferences = settingsState.preferences ?? {
    suggestionsEnabled: view.suggestionsEnabled !== false,
  };
  const enabled = preferences.suggestionsEnabled !== false;
  dom.content.append(
    settingsHeader('通用', '只影响 Agent 界面显示与下一步建议工具注册。'),
  );
  const list = document.createElement('div');
  list.className = 'agent-settings-list';
  const card = document.createElement('div');
  card.className = 'agent-settings-card agent-settings-general-card';
  const info = document.createElement('div');
  info.className = 'agent-settings-card-info';
  const title = document.createElement('div');
  title.className = 'agent-settings-card-title';
  title.textContent = '下一步建议胶囊';
  const desc = document.createElement('div');
  desc.className = 'agent-settings-card-desc';
  desc.textContent =
    '在输入框上方显示 suggest_next_steps 的下一步建议；关闭后隐藏界面并从模型工具列表移除该工具。';
  const meta = document.createElement('div');
  meta.className = 'agent-settings-card-meta';
  meta.textContent = '界面显示 · 关闭后移除工具';
  info.append(title, desc, meta);
  const actions = document.createElement('div');
  actions.className = 'agent-settings-actions';
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = `agent-settings-switch${enabled ? ' on' : ''}`;
  toggle.setAttribute('role', 'switch');
  toggle.setAttribute('aria-checked', String(enabled));
  toggle.setAttribute('aria-label', '下一步建议胶囊');
  toggle.title = enabled ? '点击隐藏下一步建议胶囊' : '点击显示下一步建议胶囊';
  toggle.disabled = settingsState.generalBusy;
  toggle.addEventListener('click', async () => {
    if (settingsState.generalBusy) return;
    const next = !enabled;
    settingsState.generalBusy = true;
    toggle.disabled = true;
    try {
      const raw = await ui.invoke(
        'preferences_set',
        { suggestionsEnabled: next },
        { timeoutMs: 15000 },
      );
      const data = JSON.parse(raw);
      settingsState.preferences = data;
      view.suggestionsEnabled = data?.suggestionsEnabled !== false;
      view.preferencesLoaded = true;
      renderSuggestions();
    } catch (error) {
      showError(`保存通用设置失败：${error.message ?? error}`);
    } finally {
      settingsState.generalBusy = false;
      if (settingsState.tab === 'general') renderSettings();
    }
  });
  actions.append(toggle);
  card.append(info, actions);
  list.append(card);
  dom.content.append(list);
}

function renderSettings() {
  const dom = ensureSettingsModal();
  renderSettingsNav();
  dom.content.replaceChildren();
  if (settingsState.error) {
    const error = document.createElement('div');
    error.className = 'agent-settings-error';
    error.textContent = settingsState.error;
    dom.content.append(error);
    return;
  }
  if (settingsState.editing) {
    if (settingsState.tab === 'presets') renderPresetForm(dom, settingsState.editing);
    else renderMcpForm(dom, settingsState.editing);
    return;
  }
  if (settingsState.tab === 'general') renderGeneralTab(dom);
  else if (settingsState.tab === 'presets') renderPresetsTab(dom);
  else if (settingsState.tab === 'mcp') renderMcpTab(dom);
  else if (settingsState.tab === 'extensions') renderExtensionsTab(dom);
  else renderProjectsTab(dom);
}

const AGENT_AUTO_LABELS = {
  inherit: '跟随默认',
  enabled: '开启',
  disabled: '关闭',
};

function ensurePresetMenu() {
  if (view.presetMenu?.isConnected) return view.presetMenu;
  const menu = document.createElement('div');
  menu.className = 'agent-preset-menu';
  menu.hidden = true;
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', 'Agent 预设');
  document.body.append(menu);
  view.presetMenu = menu;
  document.addEventListener('click', (event) => {
    if (!view.presetMenu || view.presetMenu.hidden) return;
    const target = event.target instanceof Node ? event.target : null;
    if (!target) return;
    if (view.composerUi?.preset?.contains(target) || view.presetMenu.contains(target)) return;
    hidePresetMenu();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') hidePresetMenu();
  });
  window.addEventListener('resize', hidePresetMenu);
  return menu;
}

function hidePresetMenu() {
  if (!view.presetMenu) return;
  view.presetMenu.hidden = true;
  view.presetMenu.replaceChildren();
}

function viewportMenuPosition(menu, button) {
  if (!button) return;
  const rect = button.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - 260))}px`;
  const height = menu.offsetHeight || 220;
  if (rect.top - height - 8 >= 8) {
    menu.style.top = 'auto';
    menu.style.bottom = `${window.innerHeight - rect.top + 6}px`;
  } else {
    menu.style.bottom = 'auto';
    menu.style.top = `${rect.bottom + 6}px`;
  }
}

async function loadPresetsCache(force = false) {
  if (view.presetsCache && !force) return view.presetsCache;
  try {
    const raw = await ui.invoke('presets_list', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    view.presetsCache = data;
    if (data.active) view.activePreset = data.active;
    renderComposerToolbar();
    if (view.presetMenu && !view.presetMenu.hidden) renderPresetMenu(data);
    return data;
  } catch {
    return view.presetsCache;
  }
}

function renderPresetMenu(data) {
  const menu = ensurePresetMenu();
  menu.replaceChildren();
  const title = document.createElement('div');
  title.className = 'agent-preset-menu-title';
  title.textContent = 'Agent 预设';
  menu.append(title);
  for (const preset of data.presets ?? []) {
    const active = preset.id === (data.active || view.activePreset);
    const row = document.createElement('button');
    row.type = 'button';
    row.className = `agent-preset-option${active ? ' selected' : ''}`;
    row.setAttribute('role', 'menuitemradio');
    row.setAttribute('aria-checked', String(active));
    row.title = `切换 Agent 预设：${preset.name}`;
    row.append(iconSvg(active ? 'check' : 'sparkles', 14));
    const info = document.createElement('span');
    info.className = 'agent-preset-option-info';
    const name = document.createElement('span');
    name.className = 'agent-preset-option-name';
    name.textContent = preset.name;
    const desc = document.createElement('span');
    desc.className = 'agent-preset-option-desc';
    desc.textContent = preset.description || (preset.builtin ? '内置预设' : '自定义预设');
    info.append(name, desc);
    row.append(info);
    row.addEventListener('click', () => {
      hidePresetMenu();
      activatePreset(preset.id);
    });
    menu.append(row);
  }
  const divider = document.createElement('div');
  divider.className = 'agent-preset-menu-divider';
  menu.append(divider);
  const autoTitle = document.createElement('div');
  autoTitle.className = 'agent-preset-menu-title';
  autoTitle.textContent = '本会话自动审批';
  menu.append(autoTitle);
  const autoRow = document.createElement('div');
  autoRow.className = 'agent-auto-options';
  const current = view.sessionAutoApprove === undefined ? null : view.sessionAutoApprove;
  const choices = [
    { value: null, label: AGENT_AUTO_LABELS.inherit, title: `跟随默认（${view.defaultAutoApprove ? '开启' : '关闭'}）` },
    { value: true, label: AGENT_AUTO_LABELS.enabled, title: '本会话开启自动审批' },
    { value: false, label: AGENT_AUTO_LABELS.disabled, title: '本会话关闭自动审批' },
  ];
  for (const choice of choices) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-auto-option${current === choice.value ? ' selected' : ''}`;
    button.textContent = choice.label;
    button.title = choice.title;
    button.setAttribute('aria-pressed', String(current === choice.value));
    button.addEventListener('click', () => {
      hidePresetMenu();
      updateSessionOptions({ auto_approve: choice.value });
    });
    autoRow.append(button);
  }
  menu.append(autoRow);
  menu.hidden = false;
  viewportMenuPosition(menu, view.composerUi?.preset);
}

async function togglePresetMenu() {
  if (view.presetMenu && !view.presetMenu.hidden) {
    hidePresetMenu();
    return;
  }
  if (view.running) return;
  const data = await loadPresetsCache(true);
  if (data) renderPresetMenu(data);
}

async function activatePreset(id) {
  if (view.running) return;
  try {
    const raw = await ui.invoke('preset_activate', { id }, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    view.activePreset = data.active || id;
    view.presetsCache = null;
    await refresh();
  } catch (error) {
    showError(`切换 Agent 预设失败：${error.message ?? error}`);
  }
}

const AGENT_MODE_LABELS = {
  read_only: '仅可查看',
  workspace_write: '工作区内修改',
  full_access: '完全权限',
};

const AGENT_MODE_ICONS = {
  read_only: 'eye',
  workspace_write: 'shield',
  full_access: 'unlock',
};

function ensureModeMenu() {
  if (view.modeMenu?.isConnected) return view.modeMenu;
  const menu = document.createElement('div');
  menu.className = 'agent-mode-menu';
  menu.hidden = true;
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', 'Agent 模式');
  document.body.append(menu);
  view.modeMenu = menu;
  document.addEventListener('click', (event) => {
    if (!view.modeMenu || view.modeMenu.hidden) return;
    const target = event.target instanceof Node ? event.target : null;
    if (!target) return;
    if (view.composerUi?.mode?.contains(target) || view.modeMenu.contains(target)) return;
    hideModeMenu();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') hideModeMenu();
  });
  window.addEventListener('resize', hideModeMenu);
  return menu;
}

function hideModeMenu() {
  if (!view.modeMenu) return;
  view.modeMenu.hidden = true;
  view.modeMenu.replaceChildren();
}

function renderModeMenu() {
  const menu = ensureModeMenu();
  menu.replaceChildren();
  const options = [
    { value: 'read_only', label: '仅可查看', icon: AGENT_MODE_ICONS.read_only },
    { value: 'workspace_write', label: '工作区内修改', icon: AGENT_MODE_ICONS.workspace_write },
    { value: 'full_access', label: '完全权限', icon: AGENT_MODE_ICONS.full_access },
  ];
  for (const option of options) {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = `agent-mode-option${view.agentMode === option.value ? ' selected' : ''}`;
    row.setAttribute('role', 'menuitemradio');
    row.setAttribute('aria-checked', String(view.agentMode === option.value));
    row.title = `Agent 模式：${option.label}`;
    row.append(iconSvg(option.icon, 14));
    const label = document.createElement('span');
    label.textContent = option.label;
    row.append(label);
    if (view.agentMode === option.value) row.append(iconSvg('check', 14));
    row.addEventListener('click', () => {
      hideModeMenu();
      updateSessionOptions({ mode: option.value });
    });
    menu.append(row);
  }
  menu.hidden = false;
  viewportMenuPosition(menu, view.composerUi?.mode);
}

function toggleModeMenu() {
  if (view.modeMenu && !view.modeMenu.hidden) {
    hideModeMenu();
    return;
  }
  renderModeMenu();
}

function composerHasInput() {
  const input = promptInput();
  return Boolean(input && input.value.trim().length > 0) || view.pendingAttachments.length > 0;
}

function updateSendButton() {
  const send = byId('send_button');
  if (!send) return;
  const readonly = view.activeTab !== 'main';
  const hasInput = composerHasInput();
  const hasSelection = interactionSystem.hasPendingSelections(view.sessionId);
  const hasContent = hasInput || hasSelection;
  const showStop = !readonly && !hasContent && Boolean(view.running);
  const action = showStop ? 'stop' : 'send';
  if (send.dataset.agentAction !== action) {
    send.dataset.agentAction = action;
    send.replaceChildren(iconSvg(action, 16));
  }
  const cancelling = showStop && Boolean(view.cancelling);
  send.disabled = readonly || cancelling || (!showStop && !hasContent);
  const title = showStop ? (view.cancelling ? '正在停止…' : '停止') : '发送';
  send.title = title;
  send.setAttribute('aria-label', title);
}

function renderComposerToolbar() {
  const ui = view.composerUi;
  if (!ui) return;
  updateSendButton();
  updateSessionTokenStats();
  const modeLabel = AGENT_MODE_LABELS[view.agentMode] || AGENT_MODE_LABELS.workspace_write;
  const modeIconName = AGENT_MODE_ICONS[view.agentMode] || AGENT_MODE_ICONS.workspace_write;
  ui.modeLabel.textContent = modeLabel;
  if (ui.modeIcon) ui.modeIcon.replaceChildren(iconSvg(modeIconName, 14));
  const modeTitle = `Agent 模式：${modeLabel}`;
  ui.mode.title = modeTitle;
  ui.mode.setAttribute('aria-label', modeTitle);
  const preset = (view.presetsCache?.presets ?? []).find(
    (item) => item.id === view.activePreset,
  );
  const presetLabel = preset?.name || view.activePreset || 'Standard';
  ui.presetLabel.textContent = presetLabel;
  const presetTitle = `Agent 预设：${presetLabel}`;
  ui.preset.title = presetTitle;
  ui.preset.setAttribute('aria-label', presetTitle);
  const readonly = view.activeTab !== 'main';
  ui.attach.disabled = readonly;
  if (ui.at) ui.at.disabled = readonly;
  ui.preset.disabled = readonly || view.running;
  ui.mode.disabled = readonly;
  modelSelector.renderSessionModelSelectors(ui, readonly);
  ui.chips.replaceChildren();
  ui.chips.hidden = view.pendingAttachments.length === 0;
  for (const attachment of view.pendingAttachments) {
    if (isImageAttachment(attachment)) {
      const chip = document.createElement('div');
      chip.className = 'agent-attachment-image';
      chip.title = attachment.name || '图片附件';
      chip.append(createImageThumb(attachment, 'compact'));
      const remove = setIconButton(document.createElement('button'), 'close', '移除附件');
      remove.classList.add('agent-image-remove');
      remove.addEventListener('click', (event) => {
        event.stopPropagation();
        view.pendingAttachments = view.pendingAttachments.filter((item) => item !== attachment);
        renderComposerToolbar();
      });
      chip.append(remove);
      ui.chips.append(chip);
      continue;
    }
    const chip = document.createElement('span');
    chip.className = 'agent-attachment-chip';
    chip.append(createFileChip(attachment.path, attachment.name || '附件'));
    const remove = setIconButton(document.createElement('button'), 'close', '移除附件');
    remove.classList.add('agent-attachment-remove');
    remove.addEventListener('click', (event) => {
      event.stopPropagation();
      view.pendingAttachments = view.pendingAttachments.filter((item) => item !== attachment);
      renderComposerToolbar();
    });
    chip.append(remove);
    ui.chips.append(chip);
  }
}

function ensureComposerToolbar() {
  if (view.composerUi?.root?.isConnected) return view.composerUi;
  const composer = byId('composer');
  const inputRow = byId('input_row');
  if (!composer) return null;
  const root = document.createElement('div');
  root.className = 'agent-composer-toolbar';
  const fileInput = document.createElement('input');
  fileInput.type = 'file';
  fileInput.multiple = true;
  fileInput.hidden = true;
  fileInput.addEventListener('change', () => {
    if (fileInput.files?.length) uploadFiles([...fileInput.files]);
    fileInput.value = '';
  });
  const attach = setIconButton(document.createElement('button'), 'paperclip', '上传附件');
  attach.classList.add('agent-composer-icon');
  attach.addEventListener('click', () => fileInput.click());
  const at = document.createElement('button');
  at.type = 'button';
  at.className = 'agent-composer-icon agent-at-button';
  at.title = '引用工作区文件 (@)';
  at.setAttribute('aria-label', at.title);
  at.textContent = '@';
  at.addEventListener('click', (event) => {
    event.stopPropagation();
    view.atMenuToken = null;
    openAtMenu(at, '');
  });
  const preset = document.createElement('button');
  preset.type = 'button';
  preset.className = 'agent-preset-button';
  preset.append(iconSvg('sparkles', 14));
  const presetLabel = document.createElement('span');
  presetLabel.className = 'agent-preset-label';
  preset.append(presetLabel, iconSvg('chevronDown', 12));
  preset.addEventListener('click', (event) => {
    event.stopPropagation();
    togglePresetMenu();
  });
  const mode = document.createElement('button');
  mode.type = 'button';
  mode.className = 'agent-mode-button';
  const modeIcon = document.createElement('span');
  modeIcon.className = 'agent-mode-icon';
  modeIcon.append(iconSvg('shield', 14));
  mode.append(modeIcon);
  const modeLabel = document.createElement('span');
  modeLabel.className = 'agent-mode-label';
  mode.append(modeLabel, iconSvg('chevronDown', 12));
  mode.addEventListener('click', (event) => {
    event.stopPropagation();
    toggleModeMenu();
  });
  const { modelSelect, effortSelect } = modelSelector.createComposerControls(updateSessionOptions);
  const chips = document.createElement('div');
  chips.className = 'agent-attachment-chips';
  chips.hidden = true;
  root.append(fileInput, attach, at, preset, mode, modelSelect, effortSelect, chips);
  const box = document.createElement('div');
  box.className = 'agent-composer-box';
  composer.insertBefore(box, inputRow);
  box.append(inputRow);
  const send = byId('send_button');
  if (send) {
    const spacer = document.createElement('span');
    spacer.className = 'agent-composer-spacer';
    root.append(spacer, send);
  }
  box.append(root);
  const sessionStats = document.createElement('div');
  sessionStats.className = 'agent-session-token-stats';
  sessionStats.hidden = true;
  const usage = document.createElement('button');
  usage.type = 'button';
  usage.className = 'agent-sidebar-usage agent-composer-usage';
  usage.addEventListener('click', openUsageModal);
  const statsRow = document.createElement('div');
  statsRow.className = 'agent-composer-stats';
  statsRow.append(sessionStats, usage);
  composer.append(statsRow);
  view.composerUi = { root, fileInput, attach, at, preset, presetLabel, mode, modeIcon, modeLabel, modelSelect, effortSelect, chips, sessionStats, usage, statsRow };
  renderComposerToolbar();
  return view.composerUi;
}

function updateSessionTokenStats() {
  const node = view.composerUi?.sessionStats;
  if (!node) return;
  const usage = view.usage;
  if (!usage || view.activeTab !== 'main') {
    node.hidden = true;
    node.textContent = '';
    return;
  }
  const total = consumedTokenCount(usage);
  node.hidden = false;
  node.textContent = `本会话 tokens ${formatTokenUnit(total)} · ${tokenUsageBreakdown(usage)}`;
}

async function uploadFiles(files) {
  if (!view.sessionId) {
    showError('请先选择会话再上传附件');
    return;
  }
  for (const file of files) {
    if (file.size > 20 * 1024 * 1024) {
      showError(`附件过大（最大 20MB）：${file.name}`);
      continue;
    }
    try {
      const name = file.name || `screenshot-${Date.now()}.png`;
      const blob = await ui.uploadBlob(file);
      const raw = await ui.invoke(
        'attachment_upload',
        {
          session_id: view.sessionId,
          name,
          mime: file.type || 'application/octet-stream',
          blob: ui.blobArg(blob.id),
        },
        { timeoutMs: 60000 },
      );
      const data = JSON.parse(raw);
      if (data.attachment) {
        view.pendingAttachments.push(data.attachment);
        renderComposerToolbar();
      }
    } catch (error) {
      showError(`上传附件失败：${error.message ?? error}`);
    }
  }
}

async function updateSessionOptions(patch) {
  try {
    const raw = await ui.invoke(
      'session_set_options',
      { session_id: view.sessionId, ...patch },
      { timeoutMs: 15000 },
    );
    const data = JSON.parse(raw);
    view.sessionAutoApprove = data.auto_approve === undefined ? null : data.auto_approve;
    view.agentMode = data.mode || 'workspace_write';
    if (data.model_selection) view.modelSelection = data.model_selection;
    if (data.model !== undefined) view.model = data.model || view.model;
    if (data.context_window !== undefined) {
      applyContextUsage(data);
    } else {
      await refreshContextUsage();
    }
    renderComposerToolbar();
    updateChrome();
  } catch (error) {
    showError(`更新会话设置失败：${error.message ?? error}`);
  }
}

const THEME_STORAGE_KEY = 'agent.theme';
const themeMedia = typeof window.matchMedia === 'function'
  ? window.matchMedia('(prefers-color-scheme: dark)')
  : null;

function storedTheme() {
  try {
    const value = window.localStorage.getItem(THEME_STORAGE_KEY);
    return value === 'dark' || value === 'light' ? value : null;
  } catch {
    return null;
  }
}

function currentTheme() {
  return document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
}

function applyTheme(theme, { persist = false } = {}) {
  const next = theme === 'dark' ? 'dark' : 'light';
  const root = document.documentElement;
  if (root.getAttribute('data-theme') !== next) root.setAttribute('data-theme', next);
  extensionHost.update({ theme: next });
  if (persist) {
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      /* 隐私模式等场景下写不进去，忽略即可 */
    }
  }
}

function renderThemeToggle(button) {
  if (!button) return;
  const dark = currentTheme() === 'dark';
  const label = dark ? '切换到亮色主题' : '切换到暗色主题';
  button.replaceChildren(iconSvg(dark ? 'sun' : 'moon', 16));
  button.title = label;
  button.setAttribute('aria-label', label);
  button.setAttribute('aria-pressed', dark ? 'true' : 'false');
}

function setupThemeToggle() {
  const row = byId('brand_row');
  if (!row) return;
  let button = row.querySelector('.agent-theme-toggle');
  if (!button) {
    button = document.createElement('button');
    button.type = 'button';
    button.className = 'agent-theme-toggle';
    button.setAttribute('data-agent-id', 'theme_toggle');
    row.append(button);
  }
  renderThemeToggle(button);
  if (button.dataset.themeBound === '1') return;
  button.dataset.themeBound = '1';
  button.addEventListener('click', () => {
    applyTheme(currentTheme() === 'dark' ? 'light' : 'dark', { persist: true });
    renderThemeToggle(button);
  });
}

function initTheme() {
  applyTheme(storedTheme() ?? (themeMedia?.matches ? 'dark' : 'light'));
  themeMedia?.addEventListener?.('change', (event) => {
    if (storedTheme()) return;
    applyTheme(event.matches ? 'dark' : 'light');
    renderThemeToggle(document.querySelector('.agent-theme-toggle'));
  });
}

function setupBrand() {
  const icon = byId('brand_icon');
  const text = byId('brand_text');
  if (text) {
    text.textContent = 'Webx Agent';
  }
  if (icon) {
    const mark = document.createElement('span');
    mark.className = 'agent-brand-mark';
    mark.setAttribute('data-agent-id', 'brand_icon');
    mark.setAttribute('aria-hidden', 'true');
    mark.innerHTML =
      '<svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true"><defs><linearGradient id="webxBrandGradient" x1="2" y1="2" x2="22" y2="22" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#6AA6FF"/><stop offset="1" stop-color="#3B7BEF"/></linearGradient></defs><rect x="1.5" y="1.5" width="21" height="21" rx="6.5" fill="url(#webxBrandGradient)"/><path d="M12 5.9l1.6 3.8 4 .35-3 2.65.9 3.9L12 14.45l-3.5 2.15.9-3.9-3-2.65 4-.35L12 5.9Z" fill="#fff" fill-opacity=".96"/><circle cx="18" cy="6.2" r="1.1" fill="#DCEBFF"/></svg>';
    icon.replaceWith(mark);
  }
  byId('brand_row')?.classList.add('agent-brand-row');
  setupThemeToggle();
}

function setupToolbarIcons() {
  setupBrand();
  const configure = (id, icon, title, primary = false) => {
    const button = byId(id);
    if (!button) return;
    button.replaceChildren(iconSvg(icon, 16));
    button.title = title;
    button.setAttribute('aria-label', title);
    button.classList.add('agent-toolbar-icon');
    if (primary) button.classList.add('agent-toolbar-primary');
  };
  configure('send_button', 'send', '发送', true);
  configure('compact_button', 'compact', '压缩上下文');
  configure('refresh_button', 'refresh', '刷新');
  const input = promptInput();
  if (input) input.title = '输入指令，Enter 发送，Shift+Enter 换行';
  ensureComposerToolbar();
  ensureMobileUi();
}

function setupSidebarFooter() {
  const footer = byId('sidebar_footer');
  if (!footer) return;
  footer.replaceChildren();
  footer.classList.add('agent-sidebar-footer');
  const button = setIconButton(document.createElement('button'), 'settings', '设置');
  button.classList.add('agent-settings-entry');
  button.addEventListener('click', openSettings);
  const version = document.createElement('span');
  version.className = 'agent-sidebar-version';
  version.textContent = view.version ? `v${view.version}` : '';
  footer.append(button, version);
  updateSidebarUsage();
}

async function loadSlashSuggestions() {
  try {
    const raw = await ui.invoke('slash_suggestions', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    view.slashData = {
      commands: Array.isArray(data.commands) ? data.commands : [],
      skills: Array.isArray(data.skills) ? data.skills : [],
    };
    if (view.slashVisible) updateSlashMenu();
  } catch {
    // 补全数据读取失败时静默降级，不阻塞输入。
    view.slashData = null;
  }
}

function ensureSlashMenu() {
  if (view.slashMenu?.isConnected) return view.slashMenu;
  const menu = document.createElement('div');
  menu.className = 'agent-slash-menu';
  menu.hidden = true;
  menu.setAttribute('role', 'listbox');
  menu.setAttribute('aria-label', '斜杠命令与技能补全');
  menu.addEventListener('mousedown', (event) => event.preventDefault());
  document.body.append(menu);
  view.slashMenu = menu;
  return menu;
}

function hideSlashMenu() {
  view.slashVisible = false;
  view.slashItems = [];
  view.slashToken = null;
  view.slashIndex = 0;
  if (view.slashMenu) {
    view.slashMenu.hidden = true;
    view.slashMenu.replaceChildren();
  }
}

function currentSlashToken(input) {
  if (!input) return null;
  const position = input.selectionStart ?? input.value.length;
  const before = input.value.slice(0, position);
  const match = before.match(/(?:^|\s)(\/[^\s]*)$/);
  if (!match) return null;
  const token = match[1];
  let skillMode = false;
  let prefix = '';
  if (token.startsWith('/skill:')) {
    skillMode = true;
    prefix = token.slice('/skill:'.length);
  } else if (token === '/skill') {
    skillMode = true;
    prefix = '';
  } else if (token === '/' || /^\/[A-Za-z0-9_-]*$/.test(token)) {
    prefix = token.slice(1);
  } else {
    return null;
  }
  prefix = prefix.toLowerCase();
  return {
    token,
    skillMode,
    prefix,
    start: position - token.length,
    end: position,
  };
}

function slashItemsFor(token) {
  const data = view.slashData;
  if (!data) return [];
  const result = [];
  if (!token.skillMode) {
    for (const command of data.commands) {
      if (String(command.name).toLowerCase().startsWith(token.prefix)) {
        result.push(command);
      }
    }
  }
  for (const skill of data.skills) {
    if (String(skill.name).toLowerCase().startsWith(token.prefix)) {
      result.push(skill);
    }
  }
  return result;
}

function positionSlashMenu() {
  const menu = view.slashMenu;
  const input = promptInput();
  const field = byId('prompt_input');
  if (!menu || !input || !field) return;
  const rect = field.getBoundingClientRect();
  const width = Math.min(Math.max(rect.width, 320), 640);
  const left = Math.min(
    Math.max(8, rect.left),
    Math.max(8, window.innerWidth - width - 8),
  );
  menu.style.width = `${width}px`;
  menu.style.left = `${left}px`;
  const height = menu.offsetHeight || 220;
  if (rect.top - height - 8 >= 8) {
    menu.style.top = 'auto';
    menu.style.bottom = `${window.innerHeight - rect.top + 6}px`;
  } else {
    menu.style.bottom = 'auto';
    menu.style.top = `${Math.min(rect.bottom + 6, window.innerHeight - height - 8)}px`;
  }
}

function renderSlashMenu() {
  const menu = ensureSlashMenu();
  menu.replaceChildren();
  const items = view.slashItems;
  items.forEach((item, index) => {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = `agent-slash-row${index === view.slashIndex ? ' selected' : ''}`;
    row.setAttribute('role', 'option');
    row.setAttribute('aria-selected', String(index === view.slashIndex));
    const title = [
      item.kind === 'command' ? '系统命令' : '技能',
      item.token || item.name,
      item.description || '',
      item.argument_hint ? `参数：${item.argument_hint}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
    row.title = title;
    row.append(iconSvg(item.kind === 'command' ? item.icon || 'compact' : 'sparkles', 14));
    const main = document.createElement('span');
    main.className = 'agent-slash-main';
    const head = document.createElement('span');
    head.className = 'agent-slash-head';
    const name = document.createElement('span');
    name.className = 'agent-slash-name';
    name.textContent = item.token || `/${item.name}`;
    const kind = document.createElement('span');
    kind.className = 'agent-slash-kind';
    kind.textContent = item.kind === 'command' ? '命令' : '技能';
    head.append(name, kind);
    const desc = document.createElement('span');
    desc.className = 'agent-slash-desc';
    desc.textContent = [
      item.description || '',
      item.argument_hint ? `参数：${item.argument_hint}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
    main.append(head, desc);
    row.append(main);
    row.addEventListener('mouseenter', () => {
      view.slashIndex = index;
      updateSlashSelection();
    });
    row.addEventListener('click', (event) => {
      event.stopPropagation();
      acceptSlashSelection(index);
    });
    menu.append(row);
  });
  menu.hidden = false;
  view.slashVisible = true;
  positionSlashMenu();
  updateSlashSelection();
}

function updateSlashSelection() {
  const menu = view.slashMenu;
  if (!menu) return;
  const rows = [...menu.querySelectorAll('.agent-slash-row')];
  rows.forEach((row, index) => {
    const selected = index === view.slashIndex;
    row.classList.toggle('selected', selected);
    row.setAttribute('aria-selected', String(selected));
    if (selected && row.scrollIntoView) {
      row.scrollIntoView({ block: 'nearest' });
    }
  });
}

function updateSlashMenu() {
  const input = promptInput();
  if (!input || input.disabled || view.activeTab !== 'main') {
    hideSlashMenu();
    return;
  }
  const token = currentSlashToken(input);
  if (!token) {
    hideSlashMenu();
    return;
  }
  if (!view.slashData) {
    loadSlashSuggestions().then(updateSlashMenu);
    hideSlashMenu();
    return;
  }
  const items = slashItemsFor(token);
  if (items.length === 0) {
    hideSlashMenu();
    return;
  }
  view.slashToken = token;
  view.slashItems = items;
  view.slashIndex = Math.min(view.slashIndex, items.length - 1);
  if (view.slashIndex < 0) view.slashIndex = 0;
  renderSlashMenu();
}

function acceptSlashSelection(index = view.slashIndex) {
  const input = promptInput();
  const item = view.slashItems[index];
  const token = view.slashToken;
  if (!input || !item || !token) return;
  const insert =
    token.skillMode && item.kind === 'skill' && item.skill_insert
      ? item.skill_insert
      : item.insert || item.token || `/${item.name}`;
  const replacement = `${insert} `;
  const value = input.value;
  input.value = `${value.slice(0, token.start)}${replacement}${value.slice(token.end)}`;
  const position = token.start + replacement.length;
  input.setSelectionRange(position, position);
  hideSlashMenu();
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.focus();
}

function handleSlashKeydown(event) {
  if (!view.slashVisible || view.slashItems.length === 0) return false;
  if (event.key === 'ArrowDown') {
    event.preventDefault();
    view.slashIndex = (view.slashIndex + 1) % view.slashItems.length;
    updateSlashSelection();
    return true;
  }
  if (event.key === 'ArrowUp') {
    event.preventDefault();
    view.slashIndex =
      (view.slashIndex - 1 + view.slashItems.length) % view.slashItems.length;
    updateSlashSelection();
    return true;
  }
  if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    acceptSlashSelection();
    return true;
  }
  if (event.key === 'Tab') {
    event.preventDefault();
    acceptSlashSelection();
    return true;
  }
  if (event.key === 'Escape') {
    event.preventDefault();
    hideSlashMenu();
    return true;
  }
  return false;
}

function hideQuoteButton() {
  view.quoteText = '';
  if (view.quoteButton) view.quoteButton.hidden = true;
}

function ensureQuoteButton() {
  if (view.quoteButton?.isConnected) return view.quoteButton;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'agent-quote-fab';
  button.hidden = true;
  button.title = '引用选中文本到输入框';
  button.setAttribute('aria-label', '引用选中文本到输入框');
  button.append(iconSvg('quote', 14), document.createTextNode('引用文本'));
  button.addEventListener('mousedown', (event) => event.preventDefault());
  button.addEventListener('click', () => {
    const text = view.quoteText;
    hideQuoteButton();
    if (!text) return;
    if (view.activeTab !== 'main') {
      showError('当前为只读视图，无法引用文本');
      return;
    }
    const input = promptInput();
    if (!input || input.disabled) {
      showError('当前无法引用文本');
      return;
    }
    const quoted = text
      .split(/\r?\n/)
      .map((line) => `> ${line}`)
      .join('\n');
    const insertion = `${quoted}\n\n`;
    const start = input.selectionStart ?? input.value.length;
    const end = input.selectionEnd ?? input.value.length;
    input.value = `${input.value.slice(0, start)}${insertion}${input.value.slice(end)}`;
    const position = start + insertion.length;
    input.focus();
    input.setSelectionRange(position, position);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  document.body.append(button);
  view.quoteButton = button;
  return button;
}

function handleTextSelection() {
  if (view.activeTab !== 'main') {
    hideQuoteButton();
    return;
  }
  const selection = window.getSelection?.();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
    hideQuoteButton();
    return;
  }
  const container = messagesEl();
  if (!container) {
    hideQuoteButton();
    return;
  }
  const range = selection.getRangeAt(0);
  const anchor = range.commonAncestorContainer;
  const element =
    anchor.nodeType === Node.TEXT_NODE ? anchor.parentElement : anchor;
  if (!element || !container.contains(element)) {
    hideQuoteButton();
    return;
  }
  const text = selection.toString().replace(/^\s+|\s+$/g, '');
  if (!text) {
    hideQuoteButton();
    return;
  }
  const rect = range.getBoundingClientRect();
  if (!rect || (rect.width === 0 && rect.height === 0)) {
    hideQuoteButton();
    return;
  }
  const button = ensureQuoteButton();
  view.quoteText = text;
  button.hidden = false;
  const width = button.offsetWidth || 96;
  const height = button.offsetHeight || 30;
  const left = Math.min(
    Math.max(8, rect.left),
    Math.max(8, window.innerWidth - width - 8),
  );
  let top = rect.top - height - 8;
  if (top < 8) top = Math.min(rect.bottom + 8, window.innerHeight - height - 8);
  button.style.left = `${left}px`;
  button.style.top = `${Math.max(8, top)}px`;
}

function workspaceFromSessions(sessions, sessionId) {
  const session = (sessions ?? []).find(
    (item) => String(item.id) === String(sessionId),
  );
  return session?.workspace ? String(session.workspace) : '';
}

function extensionWorkspaceForState(data) {
  if (data.session_workspace) return String(data.session_workspace);
  const sessionWorkspace = workspaceFromSessions(data.sessions, data.session_id);
  if (sessionWorkspace) return sessionWorkspace;
  const projects = Array.isArray(data.projects) ? data.projects : view.projects;
  const project = (projects ?? []).find((item) => item.name === data.project);
  if (project?.path) return String(project.path);
  return data.workspace ?? '';
}

function applyState(data) {
  const previousSession = view.sessionId;
  const previousSelectedProject = view.selectedProject;
  if (previousSession) cacheInputDraft(previousSession);
  view.sessionId = data.session_id ?? null;
  const sessionChanged = previousSession !== view.sessionId;
  if (sessionChanged) {
    view.historyGeneration += 1;
    view.historyLoading = false;
  }
  if (view.sessionId) {
    const currentSessionId = String(view.sessionId);
    view.unreadDoneSessions.delete(currentSessionId);
    if (sessionChanged) {
      // 只有真正切换到该会话时才清掉被中止/失败标记；同会话补刷状态不能把黄/红点抹掉。
      view.unreadInterruptedSessions.delete(currentSessionId);
      view.unreadFailedSessions.delete(currentSessionId);
    }
  }
  if (previousSession && data.session_id && previousSession !== data.session_id) {
    view.followBottom = true;
    view.childTabs = [];
    for (const tab of view.fileTabs) releaseFileTabUrls(tab);
    view.fileTabs = [];
    view.fileScroll.clear();
    view.tabScroll.clear();
    view.activeTab = 'main';
    view.childMessages.clear();
    view.childMessageVersions.clear();
    view.childPaintedId = null;
    view.childTitles.clear();
    view.childUserTimes.clear();
    view.childLastUserAt.clear();
    view.lastTurnError = null;
    view.pendingAttachments = [];
    view.pendingApprovals = [];
    view.compactions = [];
    view.contextMaintenance = [];
    view.contextSavings = null;
    view.imagePreviews.clear();
    view.imagePreviewErrors.clear();
    releaseImageObjectUrls();
  }
  view.running = Boolean(data.running);
  if (view.running) {
    const started = Number(data.turn_started_at_ms);
    view.turnStartedAt =
      Number.isFinite(started) && started > 0
        ? started
        : view.turnStartedAt || Date.now();
  } else {
    view.turnStartedAt = null;
    view.cancelling = false;
    view.stopRequested = false;
    view.liveSubagents = new Map();
  }
  view.workspace = data.workspace ?? '';
  view.extensionWorkspace = extensionWorkspaceForState(data);
  extensionHost.update({
    sessionId: view.sessionId,
    workspace: view.extensionWorkspace,
  });
  view.model = data.model ?? '';
  view.baseUrl = data.base_url ?? '';
  view.apiKeySource = data.api_key ?? 'missing';
  view.modelSelection = data.model_selection ?? null;
  view.revealSupported = Boolean(data.reveal_supported);
  if (data.version) {
    view.version = String(data.version);
    const versionLabel = document.querySelector('.agent-sidebar-version');
    if (versionLabel) versionLabel.textContent = `v${view.version}`;
  }
  view.usage = data.usage ?? null;
  view.turnStats = Array.isArray(data.turn_stats) ? data.turn_stats : [];
  applyContextUsage(data);
  view.userTimes = Array.isArray(data.user_message_times)
    ? data.user_message_times
    : [];
  view.lastUserAt = data.last_user_at ?? null;
  view.userPrompts = Array.isArray(data.user_prompts) ? data.user_prompts : [];
  view.userAttachments = Array.isArray(data.user_attachments)
    ? data.user_attachments
    : [];
  view.sessionAutoApprove =
    data.session_auto_approve === undefined ? null : data.session_auto_approve;
  view.agentMode = data.agent_mode || 'workspace_write';
  view.defaultAutoApprove = Boolean(data.auto_approve);
  view.activePreset = data.active_preset || view.activePreset || 'standard';
  view.pendingApprovals = Array.isArray(data.pending_approvals)
    ? data.pending_approvals
    : [];
  view.compactions = Array.isArray(data.compactions) ? data.compactions : [];
  view.contextMaintenance = Array.isArray(data.context_maintenance)
    ? data.context_maintenance
    : [];
  view.contextSavings = data.context_savings ?? null;
  if (Array.isArray(data.sessions)) {
    view.sessions = data.sessions;
    observeSessionStates(view.sessions);
  } else {
    const current = view.sessionId == null ? null : String(view.sessionId);
    view.sessions = view.sessions.map((session) => {
      const active = current !== null && String(session.id) === current;
      return session.active === active ? session : { ...session, active };
    });
  }
  if (Array.isArray(data.projects)) view.projects = data.projects;
  if (data.project !== undefined) view.project = data.project ?? null;
  if (data.selected_project !== undefined) {
    view.selectedProject = data.selected_project || null;
  } else if (view.project) {
    view.selectedProject = view.project;
  }
  if (
    view.selectedProject &&
    !view.projects.some((project) => project.name === view.selectedProject)
  ) {
    view.selectedProject = null;
  }
  if (sessionChanged || previousSelectedProject !== view.selectedProject) {
    revealSelectedProjectSession();
  }
  updateChrome();
  if (sessionChanged) applyInputDraft();
}

async function refreshSessions() {
  try {
    const raw = await ui.invoke('sessions_list', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    if (Array.isArray(data.sessions)) {
      view.sessions = data.sessions;
      observeSessionStates(view.sessions);
      updateChrome();
    }
  } catch {
    // 状态刷新失败时保留上一次会话列表，不打断当前对话。
  }
}

async function refreshProjects() {
  try {
    const raw = await ui.invoke('projects_list', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    if (Array.isArray(data.projects)) {
      const beforeCreateView = showsCreateSessionView();
      const beforeSelectedProject = view.selectedProject;
      view.projects = data.projects;
      if (data.selected_project !== undefined) {
        view.selectedProject = data.selected_project || null;
      }
      if (
        beforeCreateView !== showsCreateSessionView() ||
        beforeSelectedProject !== view.selectedProject
      ) {
        renderSelectedProjectContent();
      } else {
        updateChrome();
      }
    }
  } catch {
    // 项目列表刷新失败时保留上一份数据。
  }
}

let catalogRefreshTimer = null;
let catalogRefreshProjects = false;

function scheduleCatalogRefresh(params) {
  const kind = String(params?.kind ?? '');
  if (
    kind === 'projects_changed' ||
    kind === 'sessions_moved' ||
    kind === 'session_created' ||
    kind === 'session_deleted'
  ) {
    catalogRefreshProjects = true;
  }
  if (catalogRefreshTimer) return;
  catalogRefreshTimer = window.setTimeout(async () => {
    catalogRefreshTimer = null;
    const refreshProjectList = catalogRefreshProjects;
    catalogRefreshProjects = false;
    if (refreshProjectList) {
      await Promise.allSettled([refreshSessions(), refreshProjects()]);
    } else {
      await refreshSessions();
    }
  }, 80);
}

async function loadUiPreferences() {
  try {
    const raw = await ui.invoke('preferences_get', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    if (typeof data?.suggestionsEnabled === 'boolean') {
      view.suggestionsEnabled = data.suggestionsEnabled;
    }
  } catch {
    // 读取界面偏好失败时保持默认值，不阻塞聊天。
  } finally {
    view.preferencesLoaded = true;
    renderSuggestions();
  }
}

async function applyRefreshState(data, { skipStatic = false } = {}) {
  applyState(data);
    view.stream = null;
    view.mainMessages = data.messages ?? [];
    view.mainMessagesOffset = Number(data.messages_offset ?? 0);
    view.mainMessagesTotal = Number(
      data.messages_total ?? view.mainMessages.length,
    );
    view.mainUserTurnsBefore = Number(data.user_turns_before ?? 0);
    interactionSystem.applyMessages(
      view.sessionId,
      view.mainMessages,
      view.mainMessagesOffset,
      data.question_ordinals,
    );
    await extensionRuntime.sync().catch(() => {});
    updateSuggestionsFromMessages(view.mainMessages);
    if (showsCreateSessionView()) {
      paintCreateSessionView();
    } else if (view.activeTab === 'main') {
      paintMessages(view.mainMessages);
      resetTurnRailState();
    } else {
      if (activeFileTab()) saveActiveFileScroll();
      renderActiveChat();
    }
    const hasHeaderData = Boolean(data.subagent_children && data.background_tasks);
    if (hasHeaderData) {
      applyHeaderData(view.sessionId, data.subagent_children, data.background_tasks);
    }
    updateChrome();
    const tasks = [];
    if (data.history_turns) applyTurnRailFromState(data.history_turns);
    else tasks.push(loadTurnRail({ reset: true }));
    if (!hasHeaderData) tasks.push(refreshHeaderData());
    if (!skipStatic || !view.slashData) tasks.push(loadSlashSuggestions());
    if (!skipStatic || !view.presetsCache) tasks.push(loadPresetsCache(true));
    if (!view.modelCatalog) tasks.push(modelSelector.loadModelCatalog());
    if (!extensionClient.state.loaded) tasks.push(extensionClient.load().catch(() => {}));
    await Promise.allSettled(tasks);
}

async function refresh({ skipStatic = false } = {}) {
  try {
    if (!view.preferencesLoaded) await loadUiPreferences();
    const raw = await ui.invoke('state', {}, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    await applyRefreshState(data, { skipStatic });
  } catch (error) {
    setText('status_text', `连接失败：${error.message ?? error}`);
    showError(`加载状态失败：${error.message ?? error}`);
  }
}

async function handleLocalSlash(text) {
  const match = /^\/([a-zA-Z]+)(?:\s+(.*))?$/.exec(String(text ?? '').trim());
  if (!match) return false;
  const command = match[1];
  const arg = (match[2] ?? '').trim();
  if (!['export', 'rewind', 'retry', 'new', 'model', 'help'].includes(command)) {
    return false;
  }
  try {
    if (command === 'help') {
      appendStreamingContent(
        '可用命令：/clear /compact /export [json] /rewind /retry /new /model /skill:<name>',
        'agent-compaction',
      );
      return true;
    }
    if (command === 'new') {
      await newSession();
      return true;
    }
    if (command === 'model') {
      await modelSelector.loadModelCatalog();
      const select = view.composerUi?.modelSelect;
      if (select) {
        select.focus();
        select.click();
      }
      return true;
    }
    if (command === 'export') {
      const format = arg === 'json' ? 'json' : 'markdown';
      const raw = await ui.invoke(
        'session_export',
        { session_id: view.sessionId, format },
        { timeoutMs: 30000 },
      );
      const data = JSON.parse(raw);
      const blob = new Blob([data.content ?? ''], {
        type: format === 'json' ? 'application/json' : 'text/markdown',
      });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = data.filename || `session.${format === 'json' ? 'json' : 'md'}`;
      document.body.append(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
      appendStreamingContent(`已导出会话：${data.filename}`, 'agent-compaction');
      return true;
    }
    if (command === 'rewind') {
      const turns =
        Number(view.mainUserTurnsBefore ?? 0) +
        (view.mainMessages ?? []).filter((message) => message.role === 'user').length;
      if (!turns) {
        showError('没有可回退的用户回合');
        return true;
      }
      await rewindTurn(turns);
      return true;
    }
    if (command === 'retry') {
      view.lastTurnError = null;
      await ui.invoke('retry_turn', {}, { timeoutMs: 30000 });
      view.running = true;
      view.turnStartedAt = Date.now();
      updateChrome();
      await refresh();
      return true;
    }
  } catch (error) {
    showError(`命令 /${command} 失败：${error.message ?? error}`);
    return true;
  }
  return false;
}

async function sendPrompt(prompt, { visible = true, queuedAttachments } = {}) {
  if (showsCreateSessionView()) {
    showError('请先创建或选择会话');
    return;
  }
  const text = String(prompt ?? '').trim();
  const attachments = visible
    ? [...(queuedAttachments ?? view.pendingAttachments)]
    : [];
  const interactionResponses =
    visible && queuedAttachments === undefined
      ? interactionSystem.collectResponses(view.sessionId)
      : [];
  if (!text && attachments.length === 0 && interactionResponses.length === 0) return;
  if (visible && view.running) {
    if (interactionResponses.length > 0) {
      showError('当前回合运行中，请等待结束后再提交选择');
      return;
    }
    view.queuedPrompts = [
      ...(view.queuedPrompts ?? []),
      { id: queuedPromptId(), text, attachments },
    ];
    if (queuedAttachments === undefined) {
      view.pendingAttachments = [];
      renderComposerToolbar();
    }
    renderQueuedPrompts();
    updateChrome();
    return;
  }
  if (view.running) return;
  view.running = true;
  view.turnStartedAt = Date.now();
  view.stream = null;
  view.liveProcess = null;
  view.liveReasoning = null;
  view.lastTurnError = null;
  const contextCommand =
    interactionResponses.length === 0 && (text === '/compact' || text === '/clear');
  if (visible && !contextCommand) {
    const now = Date.now();
    view.userTimes = [...(view.userTimes ?? []), now];
    view.lastUserAt = now;
    view.userPrompts = [...(view.userPrompts ?? []), text];
    view.userAttachments = [...(view.userAttachments ?? []), attachments];
    const summaries = interactionResponses.length
      ? interactionSystem.describeResponses(
          interactionResponses,
          view.mainMessages ?? [],
          view.mainMessagesOffset,
        )
      : null;
    appendUser(text, undefined, now, attachments, null, {
      interactionSummaries: summaries,
    });
    view.suggestionGroup = null;
    renderSuggestions();
  } else {
    appendStreamingContent(`执行 ${text}`, 'agent-compaction');
  }
  updateChrome();
  try {
    const payload = {
      prompt: text,
      attachments: attachments.map((attachment) => ({
        name: attachment.name,
        path: attachment.path,
        mime: attachment.mime,
        kind: attachment.kind,
        size: attachment.size,
      })),
    };
    if (interactionResponses.length > 0) {
      payload.interaction_responses = interactionResponses;
    }
    const raw = await ui.invoke('chat', payload, { timeoutMs: 30000 });
    if (visible && text) panelHost.notifyPrompt(text);
    const data = JSON.parse(raw);
    if (visible) {
      view.pendingAttachments = [];
      renderComposerToolbar();
    }
    if (interactionResponses.length > 0) {
      const sessionId = view.sessionId || data.session_id;
      if (sessionId) interactionSystem.markAnswered(sessionId, interactionResponses);
    }
    if (!view.sessionId && data.session_id) {
      view.sessionId = data.session_id;
      await refreshSessions();
    }
    updateSendButton();
  } catch (error) {
    view.running = false;
    view.turnStartedAt = null;
    updateChrome();
    updateSendButton();
    showTurnError(`发送失败：${error.message ?? error}`);
    if (visible && !contextCommand) {
      // 发送失败时服务端没有持久化这条用户消息：重画回服务端状态，撤掉乐观气泡与摘要。
      await refresh({ skipStatic: true }).catch(() => {});
    }
  }
}

function queuedPromptId() {
  view.queueCounter = (view.queueCounter ?? 0) + 1;
  return `queue-${Date.now()}-${view.queueCounter}`;
}

function ensureQueuePanel() {
  if (view.queuePanel?.isConnected) return view.queuePanel;
  const composer = byId('composer');
  const parent = composer?.parentElement;
  if (!parent) return null;
  const panel = document.createElement('div');
  panel.className = 'agent-queue-panel';
  panel.hidden = true;
  parent.insertBefore(panel, composer);
  view.queuePanel = panel;
  return panel;
}

function removeQueuedPrompt(id) {
  view.queuedPrompts = (view.queuedPrompts ?? []).filter((item) => item.id !== id);
  renderQueuedPrompts();
  updateChrome();
}
async function steerQueuedPrompt(id) {
  const item = (view.queuedPrompts ?? []).find((entry) => entry.id === id);
  if (!item) return;
  if ((item.attachments ?? []).length > 0) {
    showError('运行中插话暂不支持附件，请等待当前回合结束或先停止');
    return;
  }
  if (!view.running) {
    removeQueuedPrompt(id);
    await sendPrompt(item.text, { visible: true, queuedAttachments: [] });
    return;
  }
  view.queuedPrompts = (view.queuedPrompts ?? []).filter((entry) => entry.id !== id);
  renderQueuedPrompts();
  const now = Date.now();
  view.userTimes = [...(view.userTimes ?? []), now];
  view.lastUserAt = now;
  view.userPrompts = [...(view.userPrompts ?? []), item.text];
  view.userAttachments = [...(view.userAttachments ?? []), []];
  appendUser(item.text, undefined, now, []);
  updateChrome();
  try {
    await ui.invoke(
      'chat',
      { prompt: item.text, attachments: [], steer: true },
      { timeoutMs: 30000 },
    );
    if (item.text) panelHost.notifyPrompt(item.text);
  } catch (error) {
    view.queuedPrompts = [item, ...(view.queuedPrompts ?? [])];
    renderQueuedPrompts();
    showError(`插话失败：${error.message ?? error}`);
    await refresh();
  }
}
async function editQueuedPrompt(id) {
  const item = (view.queuedPrompts ?? []).find((entry) => entry.id === id);
  if (!item) return;
  const result = await openAgentDialog({
    title: '编辑排队消息',
    input: true,
    defaultValue: item.text,
    confirmTitle: '保存',
  });
  if (!result.confirmed) return;
  const next = String(result.value ?? '').trim();
  if (!next && (item.attachments ?? []).length === 0) {
    showError('消息内容不能为空');
    return;
  }
  item.text = next;
  renderQueuedPrompts();
}
function renderQueuedPrompts() {
  const panel = ensureQueuePanel();
  if (!panel) return;
  const queue = view.queuedPrompts ?? [];
  panel.replaceChildren();
  panel.hidden = queue.length === 0;
  if (queue.length === 0) return;
  const title = document.createElement('div');
  title.className = 'agent-queue-title';
  title.textContent = `待发送队列（${queue.length}）`;
  panel.append(title);
  queue.forEach((item) => {
    const row = document.createElement('div');
    row.className = 'agent-queue-row';
    const text = document.createElement('span');
    text.className = 'agent-queue-text';
    const count = (item.attachments ?? []).length;
    text.textContent = `${item.text || '（无文本）'}${count ? `（${count} 个附件）` : ''}`;
    text.title = text.textContent;
    const actions = document.createElement('span');
    actions.className = 'agent-queue-actions';
    const edit = setIconButton(document.createElement('button'), 'edit', '编辑排队消息');
    edit.classList.add('agent-queue-action');
    edit.addEventListener('click', (event) => {
      event.stopPropagation();
      editQueuedPrompt(item.id);
    });
    const del = setIconButton(document.createElement('button'), 'close', '删除排队消息');
    del.classList.add('agent-queue-action');
    del.addEventListener('click', (event) => {
      event.stopPropagation();
      removeQueuedPrompt(item.id);
    });
    const steer = setIconButton(
      document.createElement('button'),
      'steer',
      count > 0 ? '插话暂不支持附件' : '插话：立即加入当前回合',
    );
    steer.classList.add('agent-queue-action', 'agent-queue-steer');
    steer.disabled = count > 0;
    steer.addEventListener('click', (event) => {
      event.stopPropagation();
      steerQueuedPrompt(item.id);
    });
    actions.append(steer, edit, del);
    row.append(text, actions);
    panel.append(row);
  });
}
function drainQueuedPrompt() {
  if (view.running) return;
  const queue = view.queuedPrompts ?? [];
  if (queue.length === 0) return;
  const [next, ...rest] = queue;
  view.queuedPrompts = rest;
  renderQueuedPrompts();
  sendPrompt(next.text, { visible: true, queuedAttachments: next.attachments });
}
async function createNewSession(title = '') {
  cacheInputDraft();
  const args = view.selectedProject ? { project: view.selectedProject } : {};
  const explicitTitle = String(title ?? '').trim();
  if (explicitTitle) args.title = explicitTitle;
  await ui.invoke('session_new', args, { timeoutMs: 30000 });
  closeMobileSidebar();
  view.stream = null;
  view.usage = null;
  await refresh();
  if (revealSelectedProjectSession()) renderSessions();
}
async function newSession() {
  try {
    await createNewSession();
  } catch (error) {
    showError(`新建会话失败：${error.message ?? error}`);
  }
}
async function panelNewSession(text, title = '', attachments = []) {
  try {
    await createNewSession(title);
    if (Array.isArray(attachments) && attachments.length > 0) {
      await uploadFiles(attachments);
    }
    if (!panelInsertPrompt(text, { send: false })) {
      showToast('新会话已创建，但当前无法填入提示词，请切换回主会话', 5000);
    }
  } catch (error) {
    showError(`新建会话失败：${error.message ?? error}`);
  }
}
async function deleteSession(session) {
  if (view.running) return;
  const title = session.title || '新会话';
  const result = await openAgentDialog({
    title: '删除会话',
    message: `删除会话“${title}”？会永久删除会话日志，无法恢复。`,
    confirmIcon: 'trash',
    confirmTitle: '删除',
    danger: true,
  });
  if (!result.confirmed) return;
  try {
    await ui.invoke(
      'session_delete',
      { session_id: session.id },
      { timeoutMs: 30000 },
    );
    clearInputDraft(session.id);
    view.stream = null;
    await refresh();
  } catch (error) {
    showError(`删除会话失败：${error.message ?? error}`);
  }
}
function clearSearchHighlights() {
  const container = messagesEl();
  if (!container) return;
  container.querySelectorAll('mark.agent-search-hit').forEach((mark) => {
    const parent = mark.parentNode;
    if (!parent) return;
    parent.replaceChild(document.createTextNode(mark.textContent ?? ''), mark);
    parent.normalize();
  });
}
function highlightSearchKeyword(query, turnNumber) {
  const needle = String(query ?? '').trim();
  if (!needle) return;
  const container = messagesEl();
  if (!container) return;
  let scope = container;
  if (Number.isFinite(turnNumber)) {
    const anchor = container.querySelector(`[data-agent-turn="${turnNumber}"]`);
    scope = anchor?.closest('.agent-virtual-block') ?? container;
  }
  const lowerNeedle = needle.toLowerCase();
  const walker = document.createTreeWalker(
    scope,
    NodeFilter.SHOW_TEXT,
    (node) => {
      const parent = node.parentElement;
      if (!parent) return NodeFilter.FILTER_REJECT;
      if (parent.closest('script, style, .agent-file-chip, .md-copy')) {
        return NodeFilter.FILTER_REJECT;
      }
      return node.nodeValue && node.nodeValue.trim()
        ? NodeFilter.FILTER_ACCEPT
        : NodeFilter.FILTER_REJECT;
    },
  );
  let found = null;
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const text = node.nodeValue ?? '';
    const index = text.toLowerCase().indexOf(lowerNeedle);
    if (index < 0) continue;
    const fragment = document.createDocumentFragment();
    if (index > 0) fragment.append(document.createTextNode(text.slice(0, index)));
    const mark = document.createElement('mark');
    mark.className = 'agent-search-hit';
    mark.textContent = text.slice(index, index + needle.length);
    fragment.append(mark);
    if (index + needle.length < text.length) {
      fragment.append(document.createTextNode(text.slice(index + needle.length)));
    }
    node.replaceWith(fragment);
    found = mark;
    break;
  }
  if (!found) return;
  let details = found.closest('details');
  while (details) {
    details.open = true;
    details = details.parentElement?.closest('details');
  }
  const scroller = byId('messages_scroll');
  if (!scroller) {
    found.scrollIntoView({ block: 'center' });
    return;
  }
  const markRect = found.getBoundingClientRect();
  const scrollerRect = scroller.getBoundingClientRect();
  const targetTop =
    scroller.scrollTop +
    (markRect.top - scrollerRect.top) -
    scroller.clientHeight / 2 +
    markRect.height / 2;
  view.followBottom = false;
  if (view.virtualList) view.virtualList.stickToBottom = false;
  scroller.scrollTo({ top: Math.max(0, targetTop), behavior: 'auto' });
  updateScrollBottomButton();
  scheduleVirtualUpdate();
  updateActiveTurn();
}
async function locateSearchMatch(turnNumber, query) {
  clearSearchHighlights();
  if (Number.isFinite(turnNumber) && turnNumber > 0) {
    if (!hasLoadedTurnUserMessage(turnNumber)) {
      try {
        await ensureHistoryForTurn(turnNumber);
      } catch (error) {
        showError(`加载历史消息失败：${error.message ?? error}`);
        return;
      }
    }
    scrollToTurn(turnNumber);
    await new Promise((resolve) => setTimeout(resolve, 80));
  }
  if (query) highlightSearchKeyword(query, turnNumber);
}
async function switchSession(id, options = {}) {
  try {
    cacheInputDraft();
    await ui.invoke('session_switch', { session_id: id }, { timeoutMs: 30000 });
    const raw = await ui.invoke('session_state', {}, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    closeMobileSidebar();
    clearUnreadDone(id);
    view.stream = null;
    view.queuedPrompts = [];
    view.pendingApprovals = [];
    view.liveSubagents = new Map();
    renderQueuedPrompts();
    await applyRefreshState(data, { skipStatic: true });
    if (options.turn || options.query) {
      await locateSearchMatch(options.turn, options.query);
    }
  } catch (error) {
    showError(`切换会话失败：${error.message ?? error}`);
  }
}
async function renameSession(session) {
  if (view.running) return;
  const result = await openAgentDialog({
    title: '重命名会话',
    input: true,
    defaultValue: session.title || '',
    placeholder: '会话名称',
    confirmTitle: '保存',
  });
  if (!result.confirmed) return;
  const title = result.value.trim();
  if (!title) {
    showError('会话名称不能为空');
    return;
  }
  try {
    await ui.invoke(
      'session_rename',
      { session_id: session.id, title },
      { timeoutMs: 15000 },
    );
    await refresh();
  } catch (error) {
    showError(`重命名会话失败：${error.message ?? error}`);
  }
}
async function toggleArchive(session) {
  if (view.running) return;
  try {
    await ui.invoke(
      session.archived ? 'session_unarchive' : 'session_archive',
      { session_id: session.id },
      { timeoutMs: 15000 },
    );
    await refresh();
  } catch (error) {
    showError(`归档操作失败：${error.message ?? error}`);
  }
}
async function cancelRun() {
  if (!view.running || view.cancelling) return;
  view.cancelling = true;
  view.stopRequested = true;
  updateChrome();
  try {
    await ui.invoke('cancel', {}, { timeoutMs: 15000 });
  } catch (error) {
    view.cancelling = false;
    view.stopRequested = false;
    updateChrome();
    showError(`停止失败：${error.message ?? error}`);
  }
}
const PANEL_WRITE_TOOLS = new Set([
  'deck_issue_create',
  'deck_issue_patch',
  'deck_map_plan_create',
  'deck_map_link',
  'deck_issue_report',
  'write_file',
  'edit_file',
  'exec',
  'tools_call',
]);
function notifyPanelToolWrite(name) {
  if (!PANEL_WRITE_TOOLS.has(String(name ?? ''))) return;
  panelHost.notifyWrite(name);
}
function handleAgentEvent(params) {
  const event = params.event ?? {};
  if (params.session_id && view.sessionId && params.session_id !== view.sessionId) {
    if (
      ['turn_done', 'cancelled', 'error', 'model_error', 'job_settled'].includes(event.type)
    ) {
      const key = String(params.session_id);
      view.sessionRunningStates.set(key, false);
      const background = view.sessions.find((session) => String(session.id) === key);
      if (background) {
        background.running = false;
        background.running_subagents = 0;
      }
      if (event.type === 'cancelled') {
        markSessionStatus(params.session_id, 'interrupted');
      } else if (event.type === 'error' || event.type === 'model_error') {
        markSessionStatus(params.session_id, 'failed');
      } else if (event.type === 'turn_done' || event.type === 'job_settled') {
        markSessionStatus(params.session_id, 'done');
      }
    }
    return;
  }
  switch (event.type) {
    case 'turn_started':
      refreshHeaderData();
      break;
    case 'text_delta': {
      const stream = ensureStreamingAssistant();
      if (!stream) return;
      stream.text += event.delta ?? '';
      stream.content.innerHTML = renderMarkdown(stream.text);
      renderStreamingFencePreviews(stream);
      followBottom();
      break;
    }
    case 'reasoning_delta': {
      const group = ensureLiveProcessGroup();
      if (!group) return;
      if (!view.liveReasoning) {
        const wrapper = createReasoningNode('');
        const body = wrapper.querySelector('.agent-reasoning-body');
        addProcessStep(group, '思考', wrapper);
        view.liveReasoning = { wrapper, body };
      }
      view.liveReasoning.body.textContent += event.delta ?? '';
      followBottom();
      break;
    }
    case 'model_done': {
      const stream = view.stream;
      if (stream && !stream.text) {
        const content = event.message?.content ?? '';
        if (content) {
          stream.text = content;
          stream.content.innerHTML = renderMarkdown(content);
          renderStreamingFencePreviews(stream);
        }
      }
      break;
    }
    case 'tool_call_finished':
      appendStreamingTool({ id: event.id, name: event.name, arguments: event.arguments });
      if (event.name === 'subagent') window.setTimeout(refreshHeaderData, 250);
      break;
    case 'tool_call_completed':
      if (event.success !== false) notifyPanelToolWrite(event.tool_name);
      if (event.tool_name === 'subagent') window.setTimeout(refreshHeaderData, 150);
      if (event.tool_call_id) {
        void hydrateLiveToolOutput({
          view,
          toolCallId: event.tool_call_id,
          toolName: event.tool_name,
          invoke: (name, args, options) => ui.invoke(name, args, options),
          appendOutput: appendToolOutput,
        });
      }
      break;
    case 'subagent_started': {
      const id = event.session_id;
      const prompt = event.prompt || '';
      const name = typeof event.name === 'string' ? event.name.trim() : '';
      if (!id) break;
      const title = name || '子代理运行中';
      view.liveSubagents.set(prompt, {
        id,
        session_id: id,
        name: name || null,
        title,
        label: title,
        prompt,
      });
      if (!view.subagents.pending.some((item) => (item.session_id || item.id) === id)) {
        view.subagents.pending = [
          ...view.subagents.pending,
          { id, session_id: id, name: name || null, title, label: title, prompt },
        ];
      }
      updateHeaderControls();
      if (view.headerUi?.open === 'subagents') {
        renderHeaderPopover();
        positionHeaderPopover();
      }
      refreshHeaderData();
      break;
    }
    case 'subagent_progress':
      handleSessionPushEvent(event, {
        view,
        applyContextUsage,
        refreshHeaderData,
        loadChildSession,
      });
      break;
    case 'refusal':
      appendStreamingContent(`模型拒绝：${event.text ?? ''}`, 'agent-error');
      break;
    case 'model_error':
    case 'error':
      view.running = false;
      view.turnStartedAt = null;
      view.cancelling = false;
      view.liveSubagents = new Map();
      if (view.sessionId) markSessionStatus(view.sessionId, 'failed');
      updateChrome();
      if (!view.stopRequested) {
        showTurnError(`错误：${event.message ?? '未知错误'}`);
      }
      break;
    case 'cancelled':
      view.running = false;
      view.turnStartedAt = null;
      view.cancelling = false;
      view.liveSubagents = new Map();
      if (view.sessionId) markSessionStatus(view.sessionId, 'interrupted');
      updateChrome();
      appendStreamingContent('已停止', 'agent-cancelled');
      break;
    case 'compaction':
      appendStreamingContent(
        `上下文已压缩：${event.summarized_messages ?? 0} 条消息，${event.tokens_before ?? 0} → ${event.tokens_after ?? 0} tokens`,
        'agent-compaction',
      );
      break;
    case 'context_maintenance': {
      // 与 DSH 一致：维护审计不单独插入聊天流，只更新侧栏最近维护与累计节省。
      view.contextMaintenance = [...(view.contextMaintenance ?? []), event].slice(-50);
      if (event.kind === 'new_session_advised') {
        showToast(event.detail || '建议新建会话继续。', 8000, { tone: 'error' });
      }
      updateSidebarUsage();
      break;
    }
    case 'steered':
      // 本地已乐观显示插话气泡；权威消息在 turn_done/state 中到达。
      break;
    case 'usage':
      if (event.session_usage) {
        view.usage = event.session_usage;
        updateChrome();
      }
      break;
    default:
      break;
  }
}
function handleMessage(method, params) {
  if (method !== 'notifications/message') return;
  switch (params.type) {
    case 'agent_event':
      handleAgentEvent(params);
      break;
    case 'approval_request':
      if (!view.sessionId || params.session_id === view.sessionId) {
        const request = {
          ...(params.request ?? {}),
          session_id: params.session_id || params.request?.session_id || view.sessionId,
        };
        if (
          request.tool_call_id &&
          !view.pendingApprovals.some((item) => item.tool_call_id === request.tool_call_id)
        ) {
          view.pendingApprovals = [...view.pendingApprovals, request];
        }
        appendApproval(request);
      }
      break;
    case 'approval_resolved': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) {
        break;
      }
      const toolCallId = String(params.tool_call_id || '');
      if (toolCallId) {
        view.pendingApprovals = view.pendingApprovals.filter(
          (item) =>
            item.tool_call_id !== toolCallId ||
            (params.session_id && item.session_id && item.session_id !== params.session_id),
        );
        const node = messagesEl()?.querySelector(
          `[data-approval-id="${CSS.escape(toolCallId)}"]`,
        );
        node?.remove();
      }
      break;
    }
    case 'approval_timeout': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) {
        break;
      }
      view.pendingApprovals = view.pendingApprovals.filter(
        (item) =>
          item.tool_call_id !== params.tool_call_id ||
          (params.session_id && item.session_id && item.session_id !== params.session_id),
      );
      const node = messagesEl()?.querySelector(
        `[data-approval-id="${CSS.escape(params.tool_call_id || '')}"]`,
      );
      node?.remove();
      appendStreamingContent('审批超时，已按拒绝处理。', 'agent-compaction');
      break;
    }
    case 'transcript': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      const previousSession = view.sessionId;
      view.stream = null;
      view.running = Boolean(params.running);
      if (!view.running) {
        view.turnStartedAt = null;
        view.cancelling = false;
        view.stopRequested = false;
      } else if (!view.turnStartedAt) {
        view.turnStartedAt = Date.now();
      }
      if (params.session_id) {
        view.sessionId = params.session_id;
        const sessionWorkspace = workspaceFromSessions(view.sessions, params.session_id);
        if (sessionWorkspace) view.extensionWorkspace = sessionWorkspace;
        extensionHost.update({
          sessionId: view.sessionId,
          workspace: view.extensionWorkspace ?? view.workspace,
        });
      }
      if (previousSession && params.session_id && previousSession !== params.session_id) {
        view.childTabs = [];
        view.activeTab = 'main';
        view.childMessages.clear();
        view.childTitles.clear();
        view.liveSubagents = new Map();
        view.queuedPrompts = [];
        renderQueuedPrompts();
      }
      if (params.usage) view.usage = params.usage;
      if (Array.isArray(params.turn_stats)) view.turnStats = params.turn_stats;
      applyContextUsage(params);
      view.mainMessages = params.messages ?? [];
      view.mainMessagesOffset = Number(params.messages_offset ?? 0);
      view.mainMessagesTotal = Number(
        params.messages_total ?? view.mainMessages.length,
      );
      view.mainUserTurnsBefore = Number(params.user_turns_before ?? 0);
      interactionSystem.applyMessages(
        view.sessionId,
        view.mainMessages,
        view.mainMessagesOffset,
        params.question_ordinals,
      );
      updateSuggestionsFromMessages(view.mainMessages);
      updateChrome();
      if (view.activeTab === 'main') {
        paintMessages(view.mainMessages);
        resetTurnRailState();
        loadTurnRail({ reset: true });
      }
      refreshHeaderData();
      if (params.context_window === undefined) refreshContextUsage();
      break;
    }
    case 'turn_done': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) {
        refreshSessions();
        return;
      }
      const stoppedByUser = Boolean(view.stopRequested || view.cancelling);
      view.stopRequested = false;
      view.cancelling = false;
      view.stream = null;
      view.running = false;
      view.turnStartedAt = null;
      view.liveSubagents = new Map();
      if (params.usage) view.usage = params.usage;
      if (Array.isArray(params.turn_stats)) view.turnStats = params.turn_stats;
      applyContextUsage(params);
      view.mainMessages = params.messages ?? [];
      view.mainMessagesOffset = Number(params.messages_offset ?? 0);
      view.mainMessagesTotal = Number(
        params.messages_total ?? view.mainMessages.length,
      );
      view.mainUserTurnsBefore = Number(
        params.user_turns_before ?? view.mainUserTurnsBefore,
      );
      interactionSystem.applyMessages(
        view.sessionId,
        view.mainMessages,
        view.mainMessagesOffset,
        params.question_ordinals,
      );
      updateSuggestionsFromMessages(view.mainMessages);
      updateChrome();
      if (view.activeTab === 'main') {
        paintMessages(view.mainMessages);
        loadTurnRail({ reset: false });
      } else {
        loadChildSession(view.activeTab);
      }
      refreshSessions();
      refreshHeaderData();
      if (!stoppedByUser) {
        window.setTimeout(drainQueuedPrompt, 300);
      }
      break;
    }
    case 'session_title': {
      const title = String(params.title ?? '').trim();
      const id = String(params.session_id ?? '');
      if (!title || !id) return;
      view.sessions = (view.sessions ?? []).map((session) =>
        session.id === id ? { ...session, title } : session,
      );
      if (view.sessionId === id) {
        updateChrome();
        renderChatTabs();
      } else {
        renderSessions();
      }
      break;
    }
    case 'job_settled': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      // 后台命令结束只刷新顶部任务列表，不在对话区弹全局 toast 打扰用户。
      refreshHeaderData();
      break;
    }
    case 'job_changed':
    case 'context_usage':
      handleSessionPushEvent(params, {
        view,
        applyContextUsage,
        refreshHeaderData,
        loadChildSession,
      });
      break;
    case 'state':
      applySessionState(params, {
        view,
        saveUnreadSessionSets,
        renderSessions,
        updateChrome,
        refreshHeaderData,
      });
      break;
    case 'session_catalog_changed':
      scheduleCatalogRefresh(params);
      break;
    default:
      break;
  }
}
function bindEvents() {
  document.addEventListener('mouseup', () => {
    window.setTimeout(handleTextSelection, 0);
  });
  document.addEventListener('keyup', () => {
    if (window.getSelection && !window.getSelection().isCollapsed) {
      window.setTimeout(handleTextSelection, 0);
    }
  });
  document.addEventListener('mousedown', (event) => {
    const target = event.target instanceof Node ? event.target : null;
    if (view.quoteButton && target && view.quoteButton.contains(target)) return;
    hideQuoteButton();
  });
  window.addEventListener('resize', hideQuoteButton);
  const send = byId('send_button');
  const input = promptInput();
  const newSessionButton = byId('new_session');
  const compact = byId('compact_button');
  const refreshButton = byId('refresh_button');

  const submit = async () => {
    const value = input?.value ?? '';
    const hasSelection = interactionSystem.hasPendingSelections(view.sessionId);
    if (!value.trim() && view.pendingAttachments.length === 0 && !hasSelection) return;
    if (!hasSelection && (await handleLocalSlash(value))) {
      if (input) input.value = '';
      clearInputDraft();
      autoSize(input);
      updateSendButton();
      return;
    }
    if (input) input.value = '';
    clearInputDraft();
    autoSize(input);
    updateSendButton();
    sendPrompt(value);
  };
  send?.addEventListener('click', async () => {
    const hasSelection = interactionSystem.hasPendingSelections(view.sessionId);
    if (!composerHasInput() && !hasSelection && view.running) {
      await cancelRun();
      return;
    }
    await submit();
  });
  input?.addEventListener('keydown', (event) => {
    if (handleAtKeydown(event)) return;
    if (handleSlashKeydown(event)) return;
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      submit();
    }
  });
  input?.addEventListener('input', () => {
    autoSize(input);
    updateSendButton();
    updateSlashMenu();
    updateAtMenu();
  });
  input?.addEventListener('keyup', (event) => {
    if (['ArrowDown', 'ArrowUp', 'Enter', 'Tab', 'Escape'].includes(event.key)) return;
    updateSlashMenu();
  });
  input?.addEventListener('click', () => {
    updateSlashMenu();
    updateAtMenu();
  });
  input?.addEventListener('paste', (event) => {
    const files = [...(event.clipboardData?.items ?? [])]
      .filter((item) => item.kind === 'file')
      .map((item) => item.getAsFile())
      .filter(Boolean);
    if (files.length === 0) return;
    event.preventDefault();
    uploadFiles(files);
  });
  input?.addEventListener('blur', () => {
    window.setTimeout(hideSlashMenu, 120);
  });
  window.addEventListener('resize', () => {
    hideSlashMenu();
    closeAtMenu();
    applyMobileLayout();
  });
  newSessionButton?.addEventListener('click', newSession);
  compact?.addEventListener('click', () =>
    sendPrompt('/compact', { visible: false }),
  );
  refreshButton?.addEventListener('click', refresh);
  const messagesScroll = byId('messages_scroll');
  let railTimer = null;
  let mobileScrollIntent = false;
  let mobileScrollIntentTimer = null;
  const markMobileScrollIntent = () => {
    if (!isMobileLayout()) return;
    mobileScrollIntent = true;
    window.clearTimeout(mobileScrollIntentTimer);
    mobileScrollIntentTimer = window.setTimeout(() => {
      mobileScrollIntent = false;
    }, 800);
  };
  messagesScroll?.addEventListener('touchstart', markMobileScrollIntent, { passive: true });
  messagesScroll?.addEventListener(
    'touchmove',
    () => {
      markMobileScrollIntent();
      maybeLoadOlderMessages();
    },
    { passive: true },
  );
  messagesScroll?.addEventListener(
    'wheel',
    (event) => {
      markMobileScrollIntent();
      if (event.deltaY <= 0) maybeLoadOlderMessages();
    },
    { passive: true },
  );
  messagesScroll?.addEventListener(
    'scroll',
    () => {
      const vl = view.virtualList;
      const scroller = byId('messages_scroll');
      if (isMobileLayout() && view.mobileComposerOpen && mobileScrollIntent) {
        mobileScrollIntent = false;
        collapseMobileComposer();
      }
      if (scroller) {
        const atBottom = isNearScrollBottom(scroller);
        view.followBottom = atBottom;
        if (vl) vl.stickToBottom = atBottom;
      }
      saveActiveFileScroll();
      updateScrollBottomButton();
      maybeLoadOlderMessages();
      scheduleVirtualUpdate();
      if (railTimer !== null) return;
      railTimer = window.setTimeout(() => {
        railTimer = null;
        updateActiveTurn();
      }, 90);
    },
    { passive: true },
  );
  window.addEventListener('resize', () => {
    positionTurnRail();
    updateActiveTurn();
    updateScrollBottomButton();
    scheduleVirtualUpdate();
  });
  if (typeof ResizeObserver === 'function' && messagesScroll) {
    const observer = new ResizeObserver(() => {
      positionTurnRail();
      updateActiveTurn();
      updateScrollBottomButton();
    });
    observer.observe(messagesScroll);
  }
  messagesEl()?.addEventListener('click', async (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const fileButton = target?.closest('.agent-file-name');
    if (fileButton) {
      event.preventDefault();
      openFilePath(fileButton.dataset.filePath);
      return;
    }
    const revealButton = target?.closest('.agent-file-reveal');
    if (revealButton) {
      event.preventDefault();
      event.stopPropagation();
      revealFilePath(revealButton.dataset.filePath);
      return;
    }
    const anchor = target?.closest('.agent-content a[href]');
    if (anchor) {
      const href = anchor.getAttribute('href') ?? '';
      if (!/^(https?:|mailto:|#)/i.test(href)) {
        event.preventDefault();
        openFilePath(href);
        return;
      }
    }
    const button = target?.closest('.md-copy');
    if (!button) return;
    const code = button.closest('.md-code-block')?.querySelector('pre code');
    if (!code) return;
    try {
      await navigator.clipboard.writeText(code.textContent ?? '');
      button.replaceChildren(iconSvg('check', 13));
      button.title = '已复制';
      button.setAttribute('aria-label', '已复制');
      setTimeout(() => {
        button.replaceChildren(iconSvg('copy', 13));
        button.title = '复制代码';
        button.setAttribute('aria-label', '复制代码');
      }, 1200);
    } catch {
      button.replaceChildren(iconSvg('close', 13));
      button.title = '复制失败';
      button.setAttribute('aria-label', '复制失败');
      setTimeout(() => {
        button.replaceChildren(iconSvg('copy', 13));
        button.title = '复制代码';
        button.setAttribute('aria-label', '复制代码');
      }, 1200);
    }
  });
}
function autoSize(input) {
  if (!input) return;
  input.style.height = 'auto';
  input.style.height = `${Math.min(Math.max(input.scrollHeight, 64), 220)}px`;
}

ui.subscribe({
  onMessage: handleMessage,
  onReset: () => {
    refresh();
  },
});

bindEvents();
initTheme();
setupToolbarIcons();
setupSidebarFooter();
updateChrome();
refresh();
void extensionRuntime.sync().catch(() => {});
