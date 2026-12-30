// Deck 面板 UI DOM 回归：headless Edge/Chrome 打开真实 index.html/deck-panel.js，
// 用桩 plugin-ui.mjs 模拟 deck 能力，并通过 window message 模拟 Agent 面板宿主。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const webDir = path.join(root, 'package/payload/web');
const TEST_TMP = path.join(root, 'target', 'test-tmp');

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

const snapshot = {
  backend: 'local-markdown',
  workspace: 'D:\\work\\proj',
  trackerRoot: '.scratch',
  writable: true,
  capabilities: {
    read: true,
    write: true,
    comments: true,
    labels: true,
    create: true,
    blockedBy: true,
  },
  efforts: [
    {
      slug: 'alpha',
      title: 'Alpha 地图',
      path: '.scratch/alpha',
      open: { kind: 'folder', path: '.scratch/alpha' },
      map: {
        path: '.scratch/alpha/map.md',
        title: 'Alpha 地图',
        status: 'active',
        labels: ['wayfinder:map'],
        body: '## Decisions so far\n\n- 决定 A\n- 决定 B',
        progress: 35,
        open: { kind: 'file', path: '.scratch/alpha/map.md' },
        frontmatter: { title: 'Alpha 地图' },
      },
      spec: {
        path: '.scratch/alpha/spec.md',
        title: 'Alpha 规格',
        status: 'open',
        labels: [],
        body: '规格正文',
        progress: null,
        open: { kind: 'file', path: '.scratch/alpha/spec.md' },
        frontmatter: {},
      },
      issues: [],
    },
  ],
  warnings: [],
};

const tickets = [
  {
    id: '.scratch/alpha/issues/01-first.md',
    path: '.scratch/alpha/issues/01-first.md',
    effort: 'alpha',
    number: 1,
    slug: 'first',
    title: '第一张票',
    status: 'open',
    isOpen: true,
    type: 'task',
    labels: ['backend', 'api', 'bug', 'needs-triage'],
    blockedBy: ['02', '03'],
    blockedByIds: [
      '.scratch/alpha/issues/02-second.md',
      '.scratch/alpha/issues/03-done.md',
    ],
    partOf: 'map',
    commentsCount: 1,
    updatedAt: 123,
    open: { kind: 'file', path: '.scratch/alpha/issues/01-first.md' },
  },
  {
    id: '.scratch/alpha/issues/02-second.md',
    path: '.scratch/alpha/issues/02-second.md',
    effort: 'alpha',
    number: 2,
    slug: 'second',
    title: '02: 第二张票',
    status: 'open',
    isOpen: true,
    type: 'research',
    labels: ['frontend'],
    blockedBy: [],
    blockedByIds: [],
    partOf: null,
    commentsCount: 0,
    updatedAt: 124,
    open: { kind: 'file', path: '.scratch/alpha/issues/02-second.md' },
  },
  {
    id: '.scratch/alpha/issues/03-done.md',
    path: '.scratch/alpha/issues/03-done.md',
    effort: 'alpha',
    number: 3,
    slug: 'done',
    title: '已完成票',
    status: 'done',
    isOpen: false,
    type: 'task',
    labels: ['enhancement', 'ready-for-agent'],
    blockedBy: [],
    blockedByIds: [],
    partOf: null,
    commentsCount: 0,
    updatedAt: 125,
    open: { kind: 'file', path: '.scratch/alpha/issues/03-done.md' },
  },
];
snapshot.efforts[0].issues = tickets;

const mapView = {
  effort: 'alpha',
  title: 'Alpha 地图',
  map: snapshot.efforts[0].map,
  spec: snapshot.efforts[0].spec,
  tickets,
  edges: [
    {
      from: '.scratch/alpha/issues/01-first.md',
      to: '.scratch/alpha/issues/02-second.md',
      blockerOpen: true,
    },
  ],
};

const details = {
  '.scratch/alpha/issues/01-first.md': {
    ...tickets[0],
    body: '正文一。\n\n需要实现完整流程。',
    frontmatter: { title: '第一张票' },
    comments: [{ id: 'comment-1', author: 'alice', body: '先看看。' }],
  },
  '.scratch/alpha/issues/02-second.md': {
    ...tickets[1],
    title: '02: 第二张票',
    body: '正文二。',
    frontmatter: {},
    comments: [],
  },
  '.scratch/alpha/issues/03-done.md': {
    ...tickets[2],
    body: '正文三。',
    frontmatter: {},
    comments: [],
  },
};

function stubDataScript() {
  return `<script>
globalThis.__panelSnapshot = ${JSON.stringify(snapshot)};
globalThis.__panelMap = ${JSON.stringify(mapView)};
globalThis.__panelDetails = ${JSON.stringify(details)};
globalThis.__panelMessages = [];
globalThis.__panelCalls = [];
globalThis.__panelPrefs = {};
globalThis.addEventListener('message', (event) => {
  const data = event.data;
  if (!data || data.source !== 'agent-panel') return;
  globalThis.__panelMessages.push(data);
  document.body.dataset.messages = JSON.stringify(globalThis.__panelMessages);
});
</script>`;
}

const pluginUiStub = `export function pluginUI() {
  return {
    async invoke(name, args = {}) {
      globalThis.__panelCalls.push({ name, args });
      document.body.dataset.calls = JSON.stringify(globalThis.__panelCalls);
      if (name === 'snapshot') {
        if (globalThis.__panelSnapshotError) {
          throw new Error(globalThis.__panelSnapshotError);
        }
        const ws = String(args.workspace ?? '');
        const tr = String(args.trackerRoot ?? '');
        const backend = args.backend === 'auto' ? 'local-markdown' : args.backend;
        const withBackend = (data) => ({
          ...data,
          backend: backend || data.backend,
          workspace: globalThis.__panelSnapshotWorkspace ?? (ws || data.workspace),
        });
        if (Array.isArray(globalThis.__panelSnapshotPages)) {
          const page = Math.max(1, Number(args.page ?? 1) || 1);
          if (globalThis.__panelSnapshotDelayMs && page > 1) {
            await new Promise((resolve) => setTimeout(resolve, globalThis.__panelSnapshotDelayMs));
          }
          const data = globalThis.__panelSnapshotPages[page - 1] ?? {
            ...globalThis.__panelSnapshot,
            efforts: [],
            warnings: [],
            pagination: { page, pageSize: 50, hasMore: false },
          };
          return JSON.stringify(withBackend(data));
        }
        if (ws.includes('other') && ws.endsWith('.scratch') && !tr) {
          return JSON.stringify(withBackend({
            ...globalThis.__panelSnapshot,
            trackerRoot: '.scratch',
            efforts: [],
            warnings: [],
          }));
        }
        if (ws.includes('other') && tr === '.scratch') {
          return JSON.stringify(withBackend({
            ...(globalThis.__panelOtherSnapshot ?? globalThis.__panelSnapshot),
            trackerRoot: tr,
            warnings: [],
          }));
        }
        return JSON.stringify(withBackend({ ...globalThis.__panelSnapshot }));
      }
      if (name === 'list_directories') {
        const target = args.path ? String(args.path) : '';
        if (globalThis.__panelDirs && Object.prototype.hasOwnProperty.call(globalThis.__panelDirs, target)) {
          return JSON.stringify(globalThis.__panelDirs[target]);
        }
        if (!target) {
          return JSON.stringify({
            path: '',
            parent: null,
            entries: [{ name: 'D:/', path: 'D:/' }],
            truncated: false,
          });
        }
        return JSON.stringify({ path: target, parent: 'D:/work', entries: [], truncated: false });
      }
      if (name === 'preferences_get') {
        const target = String(args.workspace ?? '');
        return JSON.stringify(
          globalThis.__panelPrefs?.[target] ?? { location: null, backend: null },
        );
      }
      if (name === 'preferences_set') {
        const target = String(args.workspace ?? '');
        const current = { ...(globalThis.__panelPrefs?.[target] ?? { location: null, backend: null }) };
        if (Object.prototype.hasOwnProperty.call(args, 'location')) current.location = args.location;
        if (Object.prototype.hasOwnProperty.call(args, 'backend')) current.backend = args.backend;
        globalThis.__panelPrefs = { ...(globalThis.__panelPrefs ?? {}), [target]: current };
        return JSON.stringify(current);
      }
      if (name === 'pick_directory') {
        if (globalThis.__panelPickResult) {
          return JSON.stringify(globalThis.__panelPickResult);
        }
        throw new Error('unsupported');
      }
      if (name === 'work_route') {
        return JSON.stringify(
          globalThis.__panelRouteBySession?.[args.sessionId] ??
            globalThis.__panelRoute ?? {
              status: 'ok',
              text: '在办表',
              data: { total: 0, returned: 0, groups: [] },
            },
        );
      }
      if (name === 'list_backends') {
        return JSON.stringify({
          backends: [
            { id: 'local-markdown', label: '本地 Markdown' },
            { id: 'github-issues', label: 'GitHub Issues' },
            { id: 'gitlab-issues', label: 'GitLab Issues' },
            { id: 'gitee-issues', label: 'Gitee Issues' },
          ],
        });
      }
      if (name === 'issue_report') {
        return JSON.stringify({
          status: 'ok',
          text: '票 ' + args.key + ' 已上报',
          data: { key: args.key, effortId: args.effort },
        });
      }
      if (name === 'comment_add') {
        const detail = globalThis.__panelDetails[args.id];
        if (!detail) throw new Error('missing detail');
        const comment = { id: 'comment-new', author: '我', body: args.body };
        globalThis.__panelDetails[args.id] = {
          ...detail,
          comments: [...(detail.comments ?? []), comment],
        };
        return JSON.stringify(comment);
      }
      if (name === 'map_tickets') return JSON.stringify(globalThis.__panelMap);
      if (name === 'issue_detail') {
        const detail = globalThis.__panelDetails[args.id];
        if (!detail) throw new Error('missing detail');
        return JSON.stringify(detail);
      }
      if (name === 'init_tracker') {
        const effort = args.effort || 'default';
        const effortObject = {
          slug: effort,
          title: effort,
          path: '.scratch/' + effort,
          open: { kind: 'folder', path: '.scratch/' + effort },
          map: {
            path: '.scratch/' + effort + '/map.md',
            title: effort,
            status: 'active',
            labels: ['wayfinder:map'],
            body: '',
            progress: 0,
            open: { kind: 'file', path: '.scratch/' + effort + '/map.md' },
            frontmatter: {},
          },
          spec: null,
          issues: [],
        };
        globalThis.__panelSnapshot = {
          ...globalThis.__panelSnapshot,
          efforts: [...(globalThis.__panelSnapshot.efforts ?? []), effortObject],
          warnings: [],
        };
        globalThis.__panelMap = {
          effort,
          title: effort,
          map: effortObject.map,
          spec: null,
          tickets: [],
          edges: [],
        };
        return JSON.stringify({ effort, title: effort, path: '.scratch/' + effort });
      }
      if (name === 'issue_update') {
        const detail = globalThis.__panelDetails[args.id];
        if (!detail) throw new Error('missing detail');
        const isOpen = !['done', 'closed', 'resolved'].includes(args.status);
        const updated = { ...detail, status: args.status, isOpen };
        globalThis.__panelDetails[args.id] = updated;
        const updateTicket = (ticket) =>
          ticket.id === args.id ? { ...ticket, status: args.status, isOpen } : ticket;
        globalThis.__panelMap = {
          ...globalThis.__panelMap,
          tickets: globalThis.__panelMap.tickets.map(updateTicket),
        };
        globalThis.__panelSnapshot = {
          ...globalThis.__panelSnapshot,
          efforts: globalThis.__panelSnapshot.efforts.map((effort) => ({
            ...effort,
            issues: (effort.issues ?? []).map(updateTicket),
          })),
        };
        return JSON.stringify(updated);
      }
      return JSON.stringify({ ok: true });
    },
  };
}`;

function startServer(checkScript) {
  const server = http.createServer((req, res) => {
    res.setHeader('Connection', 'close');
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/plugin-ui.mjs') {
      res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' });
      res.end(pluginUiStub);
      return;
    }
    if (url.pathname === '/' || url.pathname === '/index.html') {
      const html = fs.readFileSync(path.join(webDir, 'index.html'), 'utf8');
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(
        html.replace(
          '</body>',
          `${stubDataScript()}<script>${checkScript}</script></body>`,
        ),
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
    const types = {
      '.js': 'text/javascript; charset=utf-8',
      '.mjs': 'text/javascript; charset=utf-8',
      '.css': 'text/css; charset=utf-8',
      '.html': 'text/html; charset=utf-8',
      '.svg': 'image/svg+xml',
    };
    res.writeHead(200, { 'content-type': types[ext] ?? 'application/octet-stream' });
    res.end(fs.readFileSync(file));
  });
  server.keepAliveTimeout = 100;
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

function runCheck(browser, checkScript, expected, budget = 5000) {
  return new Promise(async (resolve, reject) => {
    const server = await startServer(checkScript);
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
          '--dump-dom',
          `http://127.0.0.1:${port}/index.html`,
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
            throw new Error(`browser produced no DOM (code=${code}, stderr=${stderr.slice(0, 600)})`);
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
if (!browser) throw new Error('no headless browser found');

await runCheck(
  browser,
  `setTimeout(async () => {
    const initUi = () => {
      window.postMessage(
        {
          source: 'agent-host',
          version: 1,
          type: 'init',
          sessionId: 's1',
          workspace: 'D:\\\\work\\\\proj',
          theme: 'light',
          locale: 'zh-CN',
        },
        '*',
      );
    };
    const hostMessages = () => JSON.parse(document.body.dataset.messages ?? '[]');
    initUi();
    await new Promise((r) => setTimeout(r, 450));
    const body = document.body;
    const rows = [...document.querySelectorAll('.deck-ticket')];
    const mapRow = document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]');
    const summaryMessage = hostMessages().find((message) => message.type === 'summary');
    const summaryCounts = Object.fromEntries(
      (summaryMessage?.items ?? [])
        .filter((item) => typeof item.count === 'number')
        .map((item) => [item.id, item.count]),
    );
    body.dataset.render = String(
      summaryCounts.takeable === 1 &&
        summaryCounts.bug === 1 &&
        summaryCounts.triage === 1 &&
        rows.length === 5 &&
        rows
          .filter((row) => row.dataset.issueId !== 'effort:alpha:spec')
          .every((row) => row.querySelector('.deck-label')) &&
        Boolean(document.querySelector('.deck-ticket[data-issue-id="effort:alpha:spec"]')) &&
        document.querySelector('.deck-ticket[data-issue-id="effort:alpha:spec"] .deck-ticket-number')
          ?.textContent === '规格' &&
        mapRow?.querySelector('.deck-row-primary')?.textContent.trim() === '执行' &&
        !document.querySelector('.deck-detail-card') &&
        Boolean(mapRow) &&
        mapRow?.querySelector('.deck-label')?.textContent === 'wayfinder:map' &&
        !document.querySelector('.deck-sidebar') &&
        !document.querySelector('.deck-effort') &&
        !document.querySelector('.deck-kpi') &&
        !document.querySelector('.deck-global-card') &&
        Boolean(document.querySelector('.deck-filter.deck-label-filter.is-purple')) &&
        Boolean(document.querySelector('.deck-filter.deck-label-filter.is-red')) &&
        !document.getElementById('location_button') &&
        !document.getElementById('backend_button') &&
        Boolean(document.getElementById('refresh_button')) &&
        Boolean(document.getElementById('close_button')) &&
        Boolean(document.getElementById('new_requirement_button')?.title.includes('新建需求')) &&
        Boolean(document.getElementById('new_bug_button')?.title.includes('新增 BUG')) &&
        document.querySelectorAll('.deck-ticket.done .deck-check').length === 1 &&
        Boolean(document.querySelector('.deck-ticket .deck-label.is-red')) &&
        Boolean(document.querySelector('.deck-ticket .deck-label.is-amber')) &&
        Boolean(document.querySelector('.deck-ticket .deck-label.is-green')) &&
        Boolean(document.querySelector('.deck-ticket .deck-label.is-cyan')) &&
        Boolean(document.querySelector('.deck-ticket .deck-label.is-purple')) &&
        document.querySelectorAll('.deck-ticket .deck-parent-ticket').length === 3 &&
        !document.querySelector('.deck-ticket .deck-action-chip') &&
        Boolean(document.querySelector('.deck-ticket .deck-parent-ticket.is-map')) &&
        Boolean(document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/02-second.md"] .deck-fallback-label')) &&
        document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/02-second.md"] .deck-fallback-label')?.textContent === 'wayfinder:task' &&
        !document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"] .deck-fallback-label') &&
        document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"] .deck-parent-ticket')?.textContent === '#alpha' &&
        document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"] .deck-parent-ticket')?.title.includes('Alpha 地图') &&
        document.querySelectorAll('.deck-filter').length >= 5 &&
        hostMessages().some((message) => message.type === 'ready') &&
        (globalThis.__panelCalls ?? []).some(
          (call) => call.name === 'snapshot' && call.args.workspace === 'D:\\\\work\\\\proj',
        ),
    );
    mapRow?.click();
    await new Promise((r) => setTimeout(r, 350));
    const mapText = document.querySelector('.deck-map-card')?.textContent ?? '';
    const mapActionLabels = [...document.querySelectorAll('.deck-map-card button')].map((node) =>
      node.textContent.trim(),
    );
    body.dataset.mapview = String(
      mapText.includes('本图 3 张子票（已完成 1 张）') &&
        mapActionLabels.includes('执行') &&
        mapActionLabels.includes('查看地图详情') &&
        mapActionLabels.includes('查看规格正文') &&
        !mapActionLabels.includes('继续地图') &&
        !mapActionLabels.includes('打开地图') &&
        !mapActionLabels.includes('定位地图') &&
        !document.querySelector('.deck-doc-section') &&
        !document.querySelector('.deck-doc-sections') &&
        document.querySelectorAll('.deck-ticket .deck-parent-ticket').length === 3 &&
        Boolean(document.querySelector('.deck-ticket .deck-fallback-label')) &&
        Boolean(document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/02-second.md"] .deck-fallback-label')) &&
        Boolean(document.querySelector('.deck-back-bar')) &&
        Boolean(document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"]')),
    );

    [...document.querySelectorAll('.deck-map-card button')]
      .find((node) => node.textContent.trim() === '查看地图详情')
      ?.click();
    await new Promise((r) => setTimeout(r, 280));
    const mapOpenMessages = hostMessages();
    body.dataset.mapopen = String(
      mapOpenMessages.some(
        (message) =>
          message.type === 'openFile' &&
          message.path === 'D:\\\\work\\\\proj/.scratch/alpha/map.md' &&
          message.workspace === 'D:\\\\work\\\\proj',
      ) && !mapOpenMessages.some((message) => message.type === 'close'),
    );

    window.postMessage({ source: 'agent-host', version: 1, type: 'theme', theme: 'dark' }, '*');
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.theme = String(document.documentElement.getAttribute('data-theme') === 'dark');

    globalThis.__panelSnapshot = {
      ...globalThis.__panelSnapshot,
      efforts: globalThis.__panelSnapshot.efforts.map((effort, index) =>
        index === 0
          ? {
              ...effort,
              issues: [
                ...(effort.issues ?? []),
                {
                  id: '.scratch/alpha/issues/99-auto.md',
                  path: '.scratch/alpha/issues/99-auto.md',
                  effort: 'alpha',
                  number: 99,
                  slug: 'auto',
                  title: '自动刷新票',
                  status: 'open',
                  isOpen: true,
                  labels: ['bug', 'needs-triage'],
                  blockedBy: [],
                  blockedByIds: [],
                  commentsCount: 0,
                  open: { kind: 'file', path: '.scratch/alpha/issues/99-auto.md' },
                },
              ],
            }
          : effort,
      ),
    };
    window.dispatchEvent(new Event('focus'));
    await new Promise((r) => setTimeout(r, 500));
    const latestSummary = hostMessages()
      .filter((message) => message.type === 'summary')
      .at(-1);
    const latestCounts = Object.fromEntries(
      (latestSummary?.items ?? [])
        .filter((item) => typeof item.count === 'number')
        .map((item) => [item.id, item.count]),
    );
    body.dataset.autorefresh = String(
      latestCounts.takeable === 2 && latestCounts.bug === 2 && latestCounts.triage === 2,
    );
    globalThis.__panelSnapshot = {
      ...globalThis.__panelSnapshot,
      efforts: globalThis.__panelSnapshot.efforts.map((effort, index) =>
        index === 0
          ? {
              ...effort,
              issues: [
                ...(effort.issues ?? []),
                {
                  id: '.scratch/alpha/issues/100-tool.md',
                  path: '.scratch/alpha/issues/100-tool.md',
                  effort: 'alpha',
                  number: 100,
                  slug: 'tool',
                  title: '工具写事件票',
                  status: 'open',
                  isOpen: true,
                  labels: ['bug', 'needs-triage'],
                  blockedBy: [],
                  blockedByIds: [],
                  commentsCount: 0,
                  open: { kind: 'file', path: '.scratch/alpha/issues/100-tool.md' },
                },
              ],
            }
          : effort,
      ),
    };
    window.postMessage({ source: 'agent-host', version: 1, type: 'refresh' }, '*');
    await new Promise((r) => setTimeout(r, 300));
    const toolSummary = hostMessages()
      .filter((message) => message.type === 'summary')
      .at(-1);
    const toolCounts = Object.fromEntries(
      (toolSummary?.items ?? [])
        .filter((item) => typeof item.count === 'number')
        .map((item) => [item.id, item.count]),
    );
    body.dataset.toolrefresh = String(
      toolCounts.takeable === 3 && toolCounts.bug === 3 && toolCounts.triage === 3,
    );

    const blockedBadgeTitle =
      document.querySelector(
        '.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"] .deck-blocked-badge',
      )?.title ?? '';
    document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"]')?.click();
    await new Promise((r) => setTimeout(r, 300));
    const detail = document.querySelector('.deck-detail-card');
    const blockers = [...document.querySelectorAll('.deck-blocker')].map((node) => node.textContent);
    body.dataset.detail = String(
      Boolean(detail) &&
        detail.textContent.includes('第一张票') &&
        detail.textContent.includes('正文一') &&
        Boolean(detail.querySelector('.deck-markdown p')) &&
        blockers.length === 2 &&
        blockers[0].includes('第二张票') &&
        blockers[0].startsWith('#2 ') &&
        blockers[1].includes('已完成票') &&
        blockers[1].startsWith('#3 ') &&
        blockedBadgeTitle === '被阻塞：#2',
    );

    const click = (label) => {
      const button = [...document.querySelectorAll('button')].find(
        (node) => node.textContent.trim() === label,
      );
      button?.click();
    };
    const actionLabels = [...document.querySelectorAll('.deck-detail-card .deck-action-button')].map(
      (node) => node.textContent.trim(),
    );
    click('诊断');
    click('新会话');
    await new Promise((r) => setTimeout(r, 180));
    const detailMessages = hostMessages();
    body.dataset.actions = String(
      actionLabels.join(',') === '诊断,新会话' &&
        ![...document.querySelectorAll('.deck-detail-card button')].some((node) =>
          ['打开文件', '定位文件', '开始处理', '继续处理', '标记完成'].includes(
            node.textContent.trim(),
          ),
        ) &&
        detailMessages.some(
          (message) =>
            message.type === 'insertPrompt' &&
            message.text.startsWith('/triage\\n#1\\n') &&
            message.text.includes('按 /triage 技能诊断这张 issue') &&
            message.send === false,
        ) &&
        detailMessages.some(
          (message) =>
            message.type === 'newSession' &&
            message.text.startsWith('/triage\\n#1\\n'),
        ),
    );
    click('返回');
    await new Promise((r) => setTimeout(r, 100));
    click('执行');
    click('查看规格正文');
    await new Promise((r) => setTimeout(r, 300));
    const messages = hostMessages();
    const open = messages.filter((message) => message.type === 'openFile').at(-1);
    body.dataset.actions = String(
      body.dataset.actions === 'true' &&
        open?.path === 'D:\\\\work\\\\proj/.scratch/alpha/spec.md' &&
        open?.workspace === 'D:\\\\work\\\\proj' &&
        !messages.some((message) => message.type === 'close') &&
        !messages.some((message) => message.type === 'revealPath') &&
        messages.some(
          (message) =>
            message.type === 'insertPrompt' &&
            message.text.startsWith('/wayfinder #alpha\\n\\n') &&
            message.text.includes('请按 wayfinder 技能推进这张 map'),
        ),
    );

    document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/01-first.md"]')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const textarea = document.querySelector('.deck-textarea');
    if (textarea) {
      textarea.value = '评审意见';
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
    }
    click('发送');
    await new Promise((r) => setTimeout(r, 300));
    const commentCall = (globalThis.__panelCalls ?? []).find((call) => call.name === 'comment_add');
    body.dataset.comment = String(
      commentCall?.args?.id === '.scratch/alpha/issues/01-first.md' &&
        commentCall?.args?.body === '评审意见' &&
        document.querySelector('.deck-detail-card')?.textContent.includes('评审意见') &&
        hostMessages().some(
          (message) => message.type === 'notify' && message.message.includes('已添加评论'),
        ),
    );

    document.querySelector('.deck-blocker')?.click();
    await new Promise((r) => setTimeout(r, 250));
    const blockerTitle = document
      .querySelector('.deck-detail-card .deck-card-title')
      ?.textContent.trim();
    body.dataset.blockerjump = String(
      document.querySelector('.deck-detail-card')?.textContent.includes('第二张票') &&
        blockerTitle === '#2 第二张票',
    );

    click('返回');
    await new Promise((r) => setTimeout(r, 150));
    const blockerBack = Boolean(
      document.querySelector('.deck-detail-card')?.textContent.includes('第一张票'),
    );
    click('返回');
    await new Promise((r) => setTimeout(r, 150));
    const secondRowTitle = document
      .querySelector(
        '.deck-ticket[data-issue-id=".scratch/alpha/issues/02-second.md"] .deck-ticket-title',
      )
      ?.textContent.trim();
    body.dataset.blockerback = String(
      blockerBack &&
        !document.querySelector('.deck-detail-card') &&
        secondRowTitle === '第二张票' &&
        Boolean(document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/03-done.md"]')),
    );
    document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/03-done.md"]')?.click();
    await new Promise((r) => setTimeout(r, 250));
    body.dataset.doneactions = String(
      Boolean(document.querySelector('.deck-detail-card')) &&
        !document.querySelector('.deck-detail-card .deck-action-button') &&
        ![...document.querySelectorAll('.deck-detail-card button')].some((node) =>
          ['实施', '新会话'].includes(node.textContent.trim()),
        ),
    );

    document.getElementById('refresh_button')?.click();
    document.getElementById('close_button')?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.close = String(
      hostMessages().some((message) => message.type === 'close') &&
        (globalThis.__panelCalls ?? []).filter((call) => call.name === 'snapshot').length >= 3,
    );
  }, 1200);`,
  {
    render: 'true',
    mapview: 'true',
    mapopen: 'true',
    theme: 'true',
    autorefresh: 'true',
    toolrefresh: 'true',
    detail: 'true',
    actions: 'true',
    comment: 'true',
    blockerjump: 'true',
    blockerback: 'true',
    doneactions: 'true',
    close: 'true',
  },
  12000,
);
console.log('deck panel UI DOM test passed');

await runCheck(
  browser,
  `globalThis.__panelReadySnapshot = globalThis.__panelSnapshot;
  globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [],
    warnings: [],
  };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const body = document.body;
    const createButton = document.getElementById('empty_create_requirement_button');
    const emptyReady = Boolean(
      document.querySelector('.deck-init .deck-card-title')?.textContent ===
        '当前工作空间还没有需求' &&
        createButton?.textContent.trim() === '创建需求' &&
        !document.querySelector('.deck-init .deck-input'),
    );
    createButton?.click();
    await new Promise((r) => setTimeout(r, 120));
    const chooserCards = [...document.querySelectorAll('.deck-chooser-card')].map((node) =>
      node.querySelector('.deck-chooser-card-eyebrow')?.textContent,
    );
    document.querySelector('.deck-chooser-card[data-entry-card="spec"]')?.click();
    await new Promise((r) => setTimeout(r, 150));
    const messages = JSON.parse(body.dataset.messages ?? '[]');
    const newSessionCount = messages.filter((message) => message.type === 'newSession').length;
    const insertedPrompt = messages
      .filter((message) => message.type === 'insertPrompt')
      .at(-1);
    globalThis.__panelSnapshot = globalThis.__panelReadySnapshot;
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'refresh', reason: 'tool-write' },
      '*',
    );
    await new Promise((r) => setTimeout(r, 450));
    body.dataset.emptycreate = String(
      emptyReady &&
        chooserCards.join(',') === '探索地图,实施地图' &&
        newSessionCount === 0 &&
        insertedPrompt?.send === false &&
        insertedPrompt?.text?.includes('/grill-with-docs') &&
        messages.some((message) => message.type === 'close') &&
        Boolean(document.querySelector('.deck-ticket')) &&
        !document.getElementById('empty_create_requirement_button'),
    );
  }, 1200);`,
  { emptycreate: 'true' },
  5000,
);
console.log('deck panel empty create requirement test passed');

await runCheck(
  browser,
  `globalThis.__panelDirs = {
    'D:\\\\work\\\\proj': {
      path: 'D:\\\\work\\\\proj',
      parent: 'D:\\\\work',
      entries: [
        { name: '.scratch', path: 'D:/work/proj/.scratch' },
        { name: 'other', path: 'D:/work/other' },
        { name: 'empty', path: 'D:/work/empty' },
      ],
      truncated: false,
    },
  };
  globalThis.__panelOtherSnapshot = { ...globalThis.__panelSnapshot };
  globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [],
    warnings: [],
  };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const body = document.body;
    const openEnvironment = async () => {
      window.postMessage(
        { source: 'agent-host', version: 1, type: 'view', view: 'environment' },
        '*',
      );
      await new Promise((r) => setTimeout(r, 120));
    };
    await openEnvironment();
    document.getElementById('env_location_button')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const pickerOpened =
      Boolean(document.querySelector('.deck-picker')) &&
      document.querySelectorAll('.deck-picker-entry').length === 3;
    const pickerInput = document.querySelector('.deck-picker-path');
    if (pickerInput) {
      pickerInput.value = 'D:/work/other/.scratch';
      pickerInput.dispatchEvent(new Event('input', { bubbles: true }));
    }
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '转到')
      ?.click();
    await new Promise((r) => setTimeout(r, 200));
    const listed = (globalThis.__panelCalls ?? []).some(
      (call) =>
        call.name === 'list_directories' && call.args.path === 'D:/work/other/.scratch',
    );
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '选择此目录')
      ?.click();
    await new Promise((r) => setTimeout(r, 600));
    const calls = globalThis.__panelCalls ?? [];
    const triedWorkspace = calls.some(
      (call) =>
        call.name === 'snapshot' &&
        call.args.workspace === 'D:/work/other/.scratch' &&
        call.args.trackerRoot === '',
    );
    const triedTracker = calls.some(
      (call) =>
        call.name === 'snapshot' &&
        call.args.workspace === 'D:/work/other' &&
        call.args.trackerRoot === '.scratch',
    );
    const mapping = globalThis.__panelPrefs?.['D:\\\\work\\\\proj']?.location;
    const header = document.getElementById('env_location_line')?.textContent ?? '';
    body.dataset.location = String(
      pickerOpened &&
        listed &&
        triedWorkspace &&
        triedTracker &&
        !document.querySelector('.deck-picker') &&
        mapping?.workspace === 'D:/work/other' &&
        mapping?.trackerRoot === '.scratch' &&
        header.includes('D:/work/other/.scratch') &&
        (globalThis.__panelCalls ?? []).some(
          (call) =>
            call.name === 'preferences_set' &&
            call.args.workspace === 'D:\\\\work\\\\proj' &&
            call.args.location?.workspace === 'D:/work/other',
        ),
    );
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'context',
        sessionId: 's2',
        workspace: 'D:\\\\work\\\\new',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const switched = (globalThis.__panelCalls ?? []).some(
      (call) =>
        call.name === 'snapshot' &&
        call.args.workspace === 'D:\\\\work\\\\new' &&
        call.args.trackerRoot === '',
    );
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'context',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 450));
    const restored = (globalThis.__panelCalls ?? [])
      .filter(
        (call) =>
          call.name === 'snapshot' &&
          call.args.workspace === 'D:/work/other' &&
          call.args.trackerRoot === '.scratch',
      )
      .length >= 2;
    body.dataset.context = String(
      switched && restored && Boolean(document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]')),
    );
    await openEnvironment();
    document.getElementById('env_location_button')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const pickerReset = [...document.querySelectorAll('button')].find(
      (node) => node.textContent.trim() === '使用当前工作区',
    );
    pickerReset?.click();
    await new Promise((r) => setTimeout(r, 450));
    const cleared = !globalThis.__panelPrefs?.['D:\\\\work\\\\proj']?.location;
    const currentCall = (globalThis.__panelCalls ?? [])
      .filter(
        (call) =>
          call.name === 'snapshot' &&
          call.args.workspace === 'D:\\\\work\\\\proj' &&
          call.args.trackerRoot === '',
      )
      .length >= 2;
    await openEnvironment();
    document.getElementById('env_location_button')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const emptyInput = document.querySelector('.deck-picker-path');
    if (emptyInput) {
      emptyInput.value = 'D:/work/empty';
      emptyInput.dispatchEvent(new Event('input', { bubbles: true }));
    }
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '转到')
      ?.click();
    await new Promise((r) => setTimeout(r, 200));
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '选择此目录')
      ?.click();
    await new Promise((r) => setTimeout(r, 450));
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.includes('返回任务列表'))
      ?.click();
    await new Promise((r) => setTimeout(r, 200));
    const emptyMapping = globalThis.__panelPrefs?.['D:\\\\work\\\\proj']?.location;
    const emptyTitle = document.querySelector('.deck-init .deck-card-title')?.textContent ?? '';
    const emptyCreateButton = document.getElementById('empty_create_requirement_button');
    body.dataset.emptycreate = String(
      cleared &&
        currentCall &&
        emptyMapping?.workspace === 'D:/work/empty' &&
        emptyMapping?.trackerRoot === '' &&
        emptyTitle.includes('关联的位置还没有需求') &&
        emptyCreateButton?.textContent.trim() === '创建需求' &&
        !(globalThis.__panelCalls ?? []).some((call) => call.name === 'init_tracker'),
    );
    await openEnvironment();
    document.getElementById('env_backend_button')?.click();
    await new Promise((r) => setTimeout(r, 200));
    const backendOptions = document.querySelectorAll('.deck-backend-option');
    const backendLabels = [...backendOptions].map((node) =>
      node.querySelector('.deck-backend-name')?.textContent.trim(),
    );
    const githubOption = [...backendOptions].find((node) =>
      node.textContent.includes('GitHub Issues'),
    );
    githubOption?.click();
    await new Promise((r) => setTimeout(r, 450));
    body.dataset.backend = String(
      backendOptions.length === 5 &&
        backendLabels.join(',') ===
          '跟随插件配置,本地 Markdown,GitHub Issues,GitLab Issues,Gitee Issues' &&
        globalThis.__panelPrefs?.['D:\\\\work\\\\proj']?.backend === 'github-issues' &&
        (globalThis.__panelCalls ?? []).some(
          (call) => call.name === 'snapshot' && call.args.backend === 'github-issues',
        ) &&
        document.getElementById('env_backend_line')?.textContent.includes('github-issues'),
    );
  }, 1500);`,
  { location: 'true', context: 'true', emptycreate: 'true', backend: 'true' },
  12000,
);
console.log('deck panel tracker location test passed');

await runCheck(
  browser,
  `globalThis.__panelPrefs = {
    'D:\\\\work\\\\proj': {
      location: {
        workspace: 'D:\\\\work\\\\other',
        trackerRoot: '.scratch',
        label: 'D:\\\\work\\\\other\\\\.scratch',
      },
      backend: null,
    },
  };
  globalThis.__panelOtherSnapshot = { ...globalThis.__panelSnapshot };
  globalThis.__panelSnapshot = { ...globalThis.__panelSnapshot, efforts: [], warnings: [] };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 500));
    const calls = globalThis.__panelCalls ?? [];
    const listReady = Boolean(document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]'));
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'view', view: 'environment' },
      '*',
    );
    await new Promise((r) => setTimeout(r, 150));
    const header = document.getElementById('env_location_line')?.textContent ?? '';
    document.body.dataset.restore = String(
      calls.some(
        (call) =>
          call.name === 'snapshot' &&
          call.args.workspace === 'D:\\\\work\\\\other' &&
          call.args.trackerRoot === '.scratch',
      ) &&
        listReady &&
        header.includes('D:\\\\work\\\\other\\\\.scratch'),
    );
  }, 600);`,
  { restore: 'true' },
  4000,
);
console.log('deck panel tracker location restore test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: '\\\\\\\\?\\\\D:\\\\work\\\\proj\\\\.worktrees\\\\ticket-1',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 700));
    const calls = globalThis.__panelCalls ?? [];
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'view', view: 'environment' },
      '*',
    );
    await new Promise((r) => setTimeout(r, 180));
    const header = document.getElementById('env_location_line')?.textContent ?? '';
    document.body.dataset.worktree = String(
      calls.some(
        (call) =>
          call.name === 'snapshot' &&
          call.args.workspace === 'D:\\\\work\\\\proj' &&
          call.args.trackerRoot === '',
      ) &&
        header.includes('D:\\\\work\\\\proj') &&
        !header.includes('.worktrees'),
    );
  }, 0);`,
  { worktree: 'true' },
  5000,
);
console.log('deck panel tracker worktree root test passed');

await runCheck(
  browser,
  `globalThis.__panelPickResult = { path: 'D:/work/other/.scratch', cancelled: false };
  globalThis.__panelOtherSnapshot = { ...globalThis.__panelSnapshot };
  globalThis.__panelSnapshot = { ...globalThis.__panelSnapshot, efforts: [], warnings: [] };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'view', view: 'environment' },
      '*',
    );
    await new Promise((r) => setTimeout(r, 150));
    document.getElementById('env_location_button')?.click();
    await new Promise((r) => setTimeout(r, 500));
    const nativeCall = (globalThis.__panelCalls ?? []).find(
      (call) => call.name === 'pick_directory',
    );
    const mapping = globalThis.__panelPrefs?.['D:\\\\work\\\\proj']?.location;
    document.body.dataset.native = String(
      nativeCall?.args?.initialPath === 'D:\\\\work\\\\proj' &&
        !document.querySelector('.deck-picker') &&
        mapping?.workspace === 'D:/work/other' &&
        mapping?.trackerRoot === '.scratch' &&
        document.querySelector('.deck-env-card') !== null &&
        document.getElementById('env_location_line')?.textContent.includes('D:/work/other/.scratch'),
    );
  }, 600);`,
  { native: 'true' },
  5000,
);
console.log('deck panel native directory picker test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    const body = document.body;
    globalThis.__panelSnapshot = {
      ...globalThis.__panelSnapshot,
      efforts: [
        ...globalThis.__panelSnapshot.efforts,
        {
          slug: 'beta',
          title: 'Beta 地图',
          path: '.scratch/beta',
          map: null,
          spec: null,
          issues: [
            {
              id: '.scratch/beta/issues/01-triage.md',
              path: '.scratch/beta/issues/01-triage.md',
              effort: 'beta',
              number: 1,
              slug: 'triage',
              title: '未分诊票',
              status: 'open',
              isOpen: true,
              labels: [],
              blockedBy: [],
              blockedByIds: [],
              commentsCount: 0,
            },
          ],
        },
      ],
    };
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
        filter: { group: 'triage', label: '' },
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 500));
    const rows = [...document.querySelectorAll('.deck-ticket')];
    const summary = JSON.parse(body.dataset.messages ?? '[]')
      .filter((message) => message.type === 'summary')
      .at(-1);
    const triageCount = summary?.items?.find((item) => item.id === 'triage')?.count;
    const heading = document.querySelector('.deck-section-title')?.textContent ?? '';
    const header = document.querySelector('.deck-header');
    const headerTop = header?.getBoundingClientRect().top;
    const main = document.querySelector('.deck-main');
    const headerHeight = header?.getBoundingClientRect().height ?? 999;
    const beforeScroll = { h: headerHeight, top: headerTop };
    if (main) main.scrollTop = main.scrollHeight;
    await new Promise((r) => setTimeout(r, 80));
    body.dataset.triageGlobal = String(
      rows.length === 2 &&
        triageCount === 2 &&
        heading.includes('诊断（2）') &&
        rows.every((row) =>
          row.querySelector('.deck-label') ||
          row.querySelector('.deck-pill.is-open'),
        ) &&
        rows.some((row) =>
          [...row.querySelectorAll('.deck-label')].some(
            (label) => label.textContent === 'needs-triage',
          ),
        ) &&
        rows.every((row) => !row.querySelector('.deck-effort-tag')) &&
        document.querySelectorAll('.deck-ticket .deck-fallback-label').length >= 1 &&
        Boolean(document.querySelector('.deck-filter.deck-label-filter.is-purple')) &&
        Boolean(document.querySelector('.deck-filter.deck-label-filter.is-red')),
    );
    body.dataset.compactHeader = String(
      beforeScroll.h <= 64 &&
        Math.abs((header?.getBoundingClientRect().top ?? -1) - beforeScroll.top) <= 1 &&
        document.documentElement.scrollHeight <= window.innerHeight + 1,
    );
  }, 800);`,
  { 'triage-global': 'true', 'compact-header': 'true' },
  4000,
);
console.log('deck panel global triage list and compact header test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [
      ...globalThis.__panelSnapshot.efforts,
      {
        slug: 'beta',
        title: 'Beta 地图',
        path: '.scratch/beta',
        map: {
          path: '.scratch/beta/map.md',
          title: 'Beta 地图',
          status: 'active',
          labels: [],
          body: 'Beta map body',
          progress: 0,
          open: { kind: 'file', path: '.scratch/beta/map.md' },
          frontmatter: {},
        },
        spec: null,
        issues: [
          {
            id: '.scratch/beta/issues/01-new.md',
            path: '.scratch/beta/issues/01-new.md',
            effort: 'beta',
            number: 1,
            slug: 'new',
            title: 'Beta 新票',
            status: 'open',
            isOpen: true,
            labels: [],
            blockedBy: [],
            blockedByIds: [],
            commentsCount: 0,
            updatedAt: 999,
          },
        ],
      },,
      {
        slug: 'gamma',
        title: 'Gamma 规格',
        path: '.scratch/gamma',
        map: null,
        spec: {
          path: '.scratch/gamma/spec.md',
          title: 'Gamma 规格',
          status: null,
          labels: [],
          body: 'Gamma spec body',
          progress: null,
          open: { kind: 'file', path: '.scratch/gamma/spec.md' },
          frontmatter: {},
        },
        issues: [
          {
            id: '.scratch/gamma/issues/01-legacy.md',
            path: '.scratch/gamma/issues/01-legacy.md',
            effort: 'gamma',
            number: 1,
            slug: 'legacy',
            title: 'Gamma 子票',
            status: 'open',
            isOpen: true,
            labels: [],
            blockedBy: [],
            blockedByIds: [],
            commentsCount: 0,
            updatedAt: 500,
          },
        ],
      }
    ],
  };
  globalThis.__panelRoute = {
    data: {
      total: 2,
      returned: 2,
      groups: [
        {
          currentSession: true,
          items: [
            { ticketKey: 'pdf-image-ocr', title: '旧地图', state: 'open', actionAt: 1 },
            { ticketKey: '1', title: '第一张票', state: 'open', actionAt: 2 },
          ],
        },
      ],
    },
  };
  setTimeout(async () => {
    const body = document.body;
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
        view: 'task',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 650));
    const taskView = Boolean(
      document.querySelector('.deck-detail-card')?.textContent.includes('第一张票'),
    );
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await new Promise((r) => setTimeout(r, 200));
    const afterBack = [...document.querySelectorAll('.deck-ticket')].length;
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'view', view: 'maps' },
      '*',
    );
    await new Promise((r) => setTimeout(r, 220));
    const mapRows = [...document.querySelectorAll('.deck-ticket')];
    const mapTitles = mapRows.map((row) => row.querySelector('.deck-ticket-title')?.textContent);
    const mapTags = mapRows.map(
      (row) => row.querySelector('.deck-label')?.textContent,
    );
    const mapBack = [...document.querySelectorAll('button')].find((node) =>
      node.textContent.includes('全部任务'),
    );
    const pillNowrap =
      getComputedStyle(mapRows[0]?.querySelector('.deck-pill') ?? document.body).whiteSpace ===
      'nowrap';
    mapBack?.click();
    await new Promise((r) => setTimeout(r, 180));
    const backToAll = [...document.querySelectorAll('.deck-ticket')].some(
      (row) => row.dataset.issueId === '.scratch/beta/issues/01-new.md',
    );
    body.dataset.taskview = String(taskView);
    body.dataset.maplist = String(
      afterBack >= 5 &&
        mapRows.length === 4 &&
        mapTitles.join(',') === 'Beta 地图,Gamma 规格,Alpha 地图,Alpha 规格' &&
        mapRows[1]?.querySelector('.deck-ticket-number')?.textContent === '规格' &&
        mapRows[3]?.querySelector('.deck-ticket-number')?.textContent === '规格' &&
        mapTags[0] === 'wayfinder:map' &&
        mapTags[1] === undefined &&
        mapTags[2] === 'wayfinder:map' &&
        mapTags[3] === undefined &&
        Boolean(mapBack) &&
        pillNowrap &&
        backToAll,
    );
  }, 900);`,
  { taskview: 'true', maplist: 'true' },
  5000,
);
console.log('deck panel task entry and map list test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshotWorkspace = 'D:/work/real-repo';
  setTimeout(async () => {
    const body = document.body;
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 450));
    const requirementButton = document.getElementById('new_requirement_button');
    const bugButton = document.getElementById('new_bug_button');
    requirementButton?.click();
    await new Promise((r) => setTimeout(r, 100));
    const chooser = document.querySelector('.deck-chooser');
    const cards = [...document.querySelectorAll('.deck-chooser-card')].map((node) =>
      node.querySelector('.deck-chooser-card-eyebrow')?.textContent,
    );
    document.querySelector('.deck-chooser-card[data-entry-card="explore"]')?.click();
    await new Promise((r) => setTimeout(r, 120));
    const exploreMessage = JSON.parse(body.dataset.messages ?? '[]')
      .filter((message) => message.type === 'newSession')
      .at(-1);
    requirementButton?.click();
    await new Promise((r) => setTimeout(r, 100));
    document.querySelector('.deck-chooser-card[data-entry-card="spec"]')?.click();
    await new Promise((r) => setTimeout(r, 120));
    const specMessage = JSON.parse(body.dataset.messages ?? '[]')
      .filter((message) => message.type === 'newSession')
      .at(-1);
    bugButton?.click();
    await new Promise((r) => setTimeout(r, 120));
    const bugMessage = JSON.parse(body.dataset.messages ?? '[]')
      .filter((message) => message.type === 'newSession')
      .at(-1);
    body.dataset.createtools = String(
      Boolean(requirementButton) &&
        Boolean(bugButton) &&
        Boolean(chooser) &&
        cards.join(',') === '探索地图,实施地图' &&
        exploreMessage?.text?.includes('/wayfinder') &&
        exploreMessage?.text?.includes('需求描述：') &&
        exploreMessage?.text?.includes('D:/work/real-repo') &&
        specMessage?.text?.includes('/grill-with-docs') &&
        specMessage?.text?.includes('需求描述：') &&
        specMessage?.text?.includes('D:/work/real-repo') &&
        bugMessage?.text?.includes('/wayfinder') &&
        bugMessage?.text?.includes('新增一个 BUG 单') &&
        bugMessage?.text?.includes('Labels: bug, needs-triage') &&
        bugMessage?.text?.includes('D:/work/real-repo') &&
        !document.querySelector('.deck-chooser'),
    );
  }, 700);`,
  { createtools: 'true' },
  5000,
);
console.log('deck panel create requirement and bug tools test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [
      {
        ...globalThis.__panelSnapshot.efforts[0],
        map: {
          ...globalThis.__panelSnapshot.efforts[0].map,
          status: 'closed',
        },
      },
    ],
  };
  globalThis.__panelMap = {
    ...globalThis.__panelMap,
    map: { ...globalThis.__panelMap.map, status: 'closed' },
  };
  setTimeout(async () => {
    const body = document.body;
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 450));
    document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]')?.click();
    await new Promise((r) => setTimeout(r, 350));
    body.dataset.closedmap = String(
      Boolean(document.querySelector('.deck-map-card')) &&
        ![...document.querySelectorAll('.deck-map-card button')].some((node) =>
          ['继续地图', '打开地图', '定位地图'].includes(node.textContent.trim()),
        ),
    );
  }, 700);`,
  { closedmap: 'true' },
  5000,
);
console.log('deck panel closed map actions test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [
      {
        ...globalThis.__panelSnapshot.efforts[0],
        map: null,
        spec: null,
        issues: Array.from({ length: 120 }, (_, index) => ({
          id: '.scratch/alpha/issues/' + String(index + 1).padStart(3, '0') + '-item.md',
          path: '.scratch/alpha/issues/' + String(index + 1).padStart(3, '0') + '-item.md',
          effort: 'alpha',
          number: index + 1,
          slug: 'item-' + (index + 1),
          title: '任务 ' + (index + 1),
          status: 'open',
          isOpen: true,
          labels: ['bug'],
          blockedBy: [],
          blockedByIds: [],
          commentsCount: 0,
          updatedAt: index,
        })),
      },
    ],
  };
  globalThis.__panelDetails['.scratch/alpha/issues/060-item.md'] = {
    id: '.scratch/alpha/issues/060-item.md',
    path: '.scratch/alpha/issues/060-item.md',
    effort: 'alpha',
    number: 60,
    slug: 'item-60',
    title: '任务 60',
    status: 'open',
    isOpen: true,
    labels: ['bug'],
    blockedBy: [],
    blockedByIds: [],
    commentsCount: 0,
    body: '详情正文',
    frontmatter: {},
    comments: [],
  };
  setTimeout(async () => {
    const body = document.body;
    const rows = () => document.querySelectorAll('.deck-ticket').length;
    const scrollBottom = async () => {
      const main = document.querySelector('.deck-main');
      main.scrollTop = main.scrollHeight;
      main.dispatchEvent(new Event('scroll'));
      await new Promise((r) => setTimeout(r, 160));
    };
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 500));
    const first = rows();
    const hint = document.querySelector('.deck-load-more')?.textContent ?? '';
    await scrollBottom();
    const second = rows();
    await scrollBottom();
    const third = rows();
    const endHint = document.querySelector('.deck-load-more')?.textContent ?? '';
    const main = document.querySelector('.deck-main');
    main.scrollTop = 900;
    const beforeDetail = main.scrollTop;
    document.querySelector('.deck-ticket[data-issue-id=".scratch/alpha/issues/060-item.md"]')?.click();
    await new Promise((r) => setTimeout(r, 300));
    const openedDetail = Boolean(document.querySelector('.deck-detail-card'));
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await new Promise((r) => setTimeout(r, 220));
    const restoredScroll = document.querySelector('.deck-main')?.scrollTop ?? 0;
    const afterBackRows = rows();
    document.querySelector('.deck-filter[data-filter="open"]')?.click();
    await new Promise((r) => setTimeout(r, 180));
    const afterReset = rows();
    body.dataset.pagination = String(
      first === 50 &&
        hint.includes('已显示 50 / 120 条') &&
        second === 100 &&
        third === 120 &&
        endHint.includes('已显示全部 120 条') &&
        openedDetail &&
        Math.abs(beforeDetail - 900) <= 1 &&
        Math.abs(restoredScroll - beforeDetail) <= 2 &&
        afterBackRows === 120 &&
        afterReset === 50,
    );
  }, 700);`,
  { pagination: 'true' },
  6000,
);
console.log('deck panel pagination test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshot = {
    ...globalThis.__panelSnapshot,
    efforts: [
      {
        slug: 'specdemo',
        title: 'Demo 地图',
        path: '.scratch/specdemo',
        map: {
          path: '.scratch/specdemo/map.md',
          title: 'Demo 地图',
          status: 'active',
          labels: ['wayfinder:map'],
          body: '## Destination\\n\\n目标正文',
          progress: 20,
          open: { kind: 'file', path: '.scratch/specdemo/map.md' },
          frontmatter: {},
        },
        spec: {
          path: '.scratch/specdemo/spec.md',
          title: 'Demo 规格',
          status: 'open',
          labels: [],
          body: '## Problem Statement\\n\\n问题正文\\n\\n## Solution\\n\\n解决正文\\n\\n## User Stories\\n\\n故事正文',
          progress: null,
          open: { kind: 'file', path: '.scratch/specdemo/spec.md' },
          frontmatter: {},
        },
        issues: [
          {
            id: '.scratch/specdemo/issues/01-a.md',
            path: '.scratch/specdemo/issues/01-a.md',
            effort: 'specdemo',
            number: 1,
            slug: 'a',
            title: '实施票一',
            status: 'open',
            isOpen: true,
            labels: ['ready-for-agent'],
            blockedBy: [],
            blockedByIds: [],
            commentsCount: 0,
            updatedAt: 100,
            open: { kind: 'file', path: '.scratch/specdemo/issues/01-a.md' },
          },
          {
            id: '.scratch/specdemo/issues/02-b.md',
            path: '.scratch/specdemo/issues/02-b.md',
            effort: 'specdemo',
            number: 2,
            slug: 'b',
            title: '被阻塞票',
            status: 'open',
            isOpen: true,
            labels: ['bug'],
            blockedBy: ['01'],
            blockedByIds: ['.scratch/specdemo/issues/01-a.md'],
            commentsCount: 0,
            updatedAt: 90,
            open: { kind: 'file', path: '.scratch/specdemo/issues/02-b.md' },
          },
        ],
      },
      {
        slug: 'empty-spec',
        title: '空规格',
        path: '.scratch/empty-spec',
        map: null,
        spec: {
          path: '.scratch/empty-spec/spec.md',
          title: '空规格',
          status: 'open',
          labels: [],
          body: '## Problem Statement\\n\\n空规格问题',
          progress: null,
          open: { kind: 'file', path: '.scratch/empty-spec/spec.md' },
          frontmatter: {},
        },
        issues: [],
      },
      {
        slug: 'empty-map',
        title: '空地图',
        path: '.scratch/empty-map',
        map: {
          path: '.scratch/empty-map/map.md',
          title: '空地图',
          status: 'active',
          labels: ['wayfinder:map'],
          body: '',
          progress: 0,
          open: { kind: 'file', path: '.scratch/empty-map/map.md' },
          frontmatter: {},
        },
        spec: null,
        issues: [],
      },
      {
        slug: 'done-spec',
        title: '已完成规格',
        path: '.scratch/done-spec',
        map: null,
        spec: {
          path: '.scratch/done-spec/spec.md',
          title: '已完成规格',
          status: 'open',
          labels: [],
          body: '',
          progress: null,
          open: { kind: 'file', path: '.scratch/done-spec/spec.md' },
          frontmatter: {},
        },
        issues: [
          {
            id: '.scratch/done-spec/issues/01-done.md',
            path: '.scratch/done-spec/issues/01-done.md',
            effort: 'done-spec',
            number: 1,
            slug: 'done',
            title: '已关闭实施票',
            status: 'done',
            isOpen: false,
            labels: ['ready-for-agent'],
            blockedBy: [],
            blockedByIds: [],
            commentsCount: 0,
            updatedAt: 90,
            open: { kind: 'file', path: '.scratch/done-spec/issues/01-done.md' },
          },
        ],
      },
    ],
  };
  globalThis.__panelMap = {
    effort: 'specdemo',
    title: 'Demo 地图',
    map: globalThis.__panelSnapshot.efforts[0].map,
    spec: globalThis.__panelSnapshot.efforts[0].spec,
    tickets: globalThis.__panelSnapshot.efforts[0].issues,
    edges: [],
  };
  globalThis.__panelDetails['.scratch/specdemo/issues/01-a.md'] = {
    ...globalThis.__panelSnapshot.efforts[0].issues[0],
    body: '实施票正文。',
    frontmatter: {},
    comments: [],
  };
  globalThis.__panelDetails['.scratch/specdemo/issues/02-b.md'] = {
    ...globalThis.__panelSnapshot.efforts[0].issues[1],
    body: '被阻塞票正文。',
    frontmatter: {},
    comments: [],
  };
  setTimeout(async () => {
    const body = document.body;
    const messages = () => JSON.parse(body.dataset.messages ?? '[]');
    const lastMessage = (type) => messages().filter((message) => message.type === type).at(-1);
    const ticketRow = (id) => document.querySelector('.deck-ticket[data-issue-id="' + id + '"]');
    const primaryOf = (row) => row?.querySelector('[data-row-action="primary"]');
    const buttonWithText = (row, label) =>
      [...(row?.querySelectorAll('button') ?? [])].find(
        (node) => node.textContent.trim() === label,
      );
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 500));
    const emptySpecRow = ticketRow('effort:empty-spec');
    const emptyMapRow = ticketRow('effort:empty-map');
    const doneSpecRow = ticketRow('effort:done-spec');
    const issueRow = ticketRow('.scratch/specdemo/issues/01-a.md');
    const blockedRow = ticketRow('.scratch/specdemo/issues/02-b.md');
    const labelsOk =
      primaryOf(emptySpecRow)?.textContent.trim() === '拆票' &&
      emptySpecRow?.querySelector('.deck-container-stats')?.textContent.includes('实施票 0/0') &&
      primaryOf(emptyMapRow)?.textContent.trim() === '检查' &&
      primaryOf(doneSpecRow)?.textContent.trim() === '完成' &&
      primaryOf(issueRow)?.textContent.trim() === '实施' &&
      !primaryOf(blockedRow) &&
      Boolean(buttonWithText(blockedRow, '新会话')) &&
      !blockedRow?.querySelector('[title="复制链接"]') &&
      Boolean(blockedRow?.querySelector('[title="打开原票"]'));
    primaryOf(emptySpecRow)?.click();
    await new Promise((r) => setTimeout(r, 80));
    const splitMessage = lastMessage('insertPrompt');
    buttonWithText(emptySpecRow, '新会话')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const newSessionMessage = lastMessage('newSession');
    emptySpecRow?.querySelector('[title="打开原票"]')?.click();
    await new Promise((r) => setTimeout(r, 80));
    const openOriginalMessage = lastMessage('openFile');
    primaryOf(issueRow)?.click();
    await new Promise((r) => setTimeout(r, 150));
    const issuePrimaryMessage = lastMessage('insertPrompt');
    const issueReportCall = (globalThis.__panelCalls ?? []).find(
      (call) => call.name === 'issue_report' && call.args?.key === '1',
    );
    const stayedList = !document.querySelector('.deck-detail-card');
    issueRow?.click();
    await new Promise((r) => setTimeout(r, 280));
    const detailOpenButton = [...document.querySelectorAll('.deck-detail-card button')].find(
      (node) => node.textContent.trim() === '打开原票',
    );
    detailOpenButton?.click();
    await new Promise((r) => setTimeout(r, 80));
    const detailOpen = lastMessage('openFile');
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await new Promise((r) => setTimeout(r, 120));
    ticketRow('.scratch/specdemo/issues/02-b.md')?.click();
    await new Promise((r) => setTimeout(r, 280));
    const blockerText = document.querySelector('.deck-blocker')?.textContent ?? '';
    [...document.querySelectorAll('button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await new Promise((r) => setTimeout(r, 120));
    body.dataset.specactions = String(
      labelsOk &&
        splitMessage?.text.startsWith('/to-tickets\\n#empty-spec/spec\\n') &&
        splitMessage?.send === false &&
        newSessionMessage?.text.startsWith('/to-tickets\\n#empty-spec/spec\\n') &&
        typeof newSessionMessage?.title === 'string' &&
        newSessionMessage.title.length > 0 &&
        openOriginalMessage?.path === 'D:\\\\work\\\\proj/.scratch/empty-spec/spec.md' &&
        issuePrimaryMessage?.text.startsWith('/implement\\n#1\\n') &&
        issuePrimaryMessage?.text.includes('deck_issue_report') &&
        issueReportCall?.args?.effort === 'specdemo' &&
        issueReportCall?.args?.sessionId === 's1' &&
        stayedList &&
        Boolean(detailOpenButton) &&
        detailOpen?.path === 'D:\\\\work\\\\proj/.scratch/specdemo/issues/01-a.md' &&
        detailOpen?.workspace === 'D:\\\\work\\\\proj' &&
        blockerText.includes('实施票一'),
    );
    ticketRow('effort:specdemo:spec')?.click();
    await new Promise((r) => setTimeout(r, 350));
    const card = document.querySelector('.deck-map-card');
    const cardText = card?.textContent ?? '';
    const specPrimary = card?.querySelector('.deck-action-button');
    const specPrimaryLabel = specPrimary?.textContent.trim();
    specPrimary?.click();
    await new Promise((r) => setTimeout(r, 100));
    const specPrompt = lastMessage('insertPrompt');
    body.dataset.specview = String(
      cardText.includes('Demo 规格') &&
        cardText.includes('本规格 2 张实施票（已完成 0 张）') &&
        !cardText.includes('本图 2 张子票') &&
        specPrimaryLabel === '执行' &&
        !card?.querySelector('.deck-doc-section') &&
        !card?.querySelector('.deck-doc-sections') &&
        !cardText.includes('问题正文') &&
        Boolean(document.querySelector('.deck-ticket')) &&
        specPrompt?.text.startsWith('/implement-spec\\n#specdemo/spec\\n') &&
        specPrompt?.send === false,
    );
  }, 900);`,
  { specactions: 'true', specview: 'true' },
  6000,
);
console.log('deck panel spec containers and row actions test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    const body = document.body;
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: null,
        workspace: '',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 300));
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'userPrompt',
        text: '/implement #3',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const call = (globalThis.__panelCalls ?? []).find(
      (item) => item.name === 'issue_report' && item.args?.key === '3',
    );
    body.dataset.promptticket = String(
      Boolean(call) &&
        call.args?.sessionId === 's1' &&
        call.args?.workspace === 'D:\\\\work\\\\proj',
    );
  }, 700);`,
  { promptticket: 'true' },
  4000,
);
console.log('deck panel user prompt ticket sync test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    const body = document.body;
    const route = (sessionId, key) => ({
      status: 'ok',
      text: '在办表',
      data: {
        total: 1,
        returned: 1,
        groups: [
          {
            sessionLabel: sessionId,
            currentSession: true,
            items: [{ ticketKey: key, title: '任务' + key, state: 'open', actionAt: 1 }],
          },
        ],
      },
    });
    globalThis.__panelRouteBySession = {
      s1: route('s1', '10'),
      s2: route('s2', '12'),
    };
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\work\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 450));
    const currentLabels = () =>
      JSON.parse(document.body.dataset.messages ?? '[]')
        .filter((message) => message.type === 'summary')
        .at(-1)
        ?.items?.find((item) => item.id === 'entry')?.label ?? '';
    const first = currentLabels();
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'context',
        sessionId: 's2',
        workspace: 'D:\\work\\proj',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 400));
    const second = currentLabels();
    const routeCalls = (globalThis.__panelCalls ?? [])
      .filter((call) => call.name === 'work_route')
      .map((call) => call.args?.sessionId);
    body.dataset.routesession = String(
      first === '#10' && second === '#12' && routeCalls.includes('s1') && routeCalls.includes('s2'),
    );
  }, 300);`,
  { routesession: 'true' },
);
console.log('deck panel same-workspace session route refresh test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    const body = document.body;
    const oldKey = 'D:\\\\work\\\\old';
    const newKey = 'D:\\\\work\\\\new';
    globalThis.__panelPrefs = {
      [oldKey]: {
        location: {
          workspace: 'D:/learn/harmess_workspace/plugins',
          trackerRoot: '.scratch',
          label: 'D:/learn/harmess_workspace/plugins/.scratch',
        },
        backend: 'local-markdown',
      },
    };
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: oldKey,
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 300));
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'workspaceRenamed',
        oldWorkspace: oldKey,
        newWorkspace: newKey,
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const moved = globalThis.__panelPrefs?.[newKey];
    const cleared = globalThis.__panelPrefs?.[oldKey];
    body.dataset.workspacerename = String(
      moved?.location?.workspace === 'D:/learn/harmess_workspace/plugins' &&
        moved?.location?.trackerRoot === '.scratch' &&
        moved?.backend === 'local-markdown' &&
        cleared?.location === null &&
        cleared?.backend === null,
    );
  }, 700);`,
  { workspacerename: 'true' },
  4000,
);
console.log('deck panel workspace rename preference migration test passed');

await runCheck(
  browser,
  `setTimeout(async () => {
    const body = document.body;
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
        pinned: true,
      },
      '*',
    );
    await new Promise((r) => setTimeout(r, 350));
    const brand = document.querySelector('.deck-brand');
    const title = brand?.querySelector('h1');
    const pin = document.getElementById('pin_button');
    const messages = () => JSON.parse(document.body.dataset.messages ?? '[]');
    const afterTitle = Boolean(
      title &&
        pin &&
        title.compareDocumentPosition(pin) & Node.DOCUMENT_POSITION_FOLLOWING,
    );
    const iconPath = pin?.querySelector('svg path')?.getAttribute('d');
    const initialOn = Boolean(
      pin?.classList.contains('active') &&
        pin.getAttribute('aria-pressed') === 'true' &&
        !messages().some((message) => message.type === 'pin'),
    );
    pin?.click();
    await new Promise((r) => setTimeout(r, 50));
    const off = Boolean(
      !pin?.classList.contains('active') &&
        pin.getAttribute('aria-pressed') === 'false' &&
        messages().some((message) => message.type === 'pin' && message.pinned === false),
    );
    pin?.click();
    await new Promise((r) => setTimeout(r, 50));
    const onAgain = Boolean(
      pin?.classList.contains('active') &&
        messages().filter((message) => message.type === 'pin' && message.pinned === true).length === 1,
    );
    document.getElementById('close_button')?.click();
    await new Promise((r) => setTimeout(r, 50));
    const closed = Boolean(
      pin?.classList.contains('active') &&
        pin.getAttribute('aria-pressed') === 'true' &&
        messages().some((message) => message.type === 'close'),
    );
    body.dataset.pinbutton = String(
      afterTitle &&
        iconPath === 'M9 3h6l1 6 3 3H5l3-3 1-6ZM12 12v9' &&
        initialOn &&
        off &&
        onAgain &&
        closed,
    );
  }, 600);`,
  { pinbutton: 'true' },
  4000,
);
console.log('deck panel pin button test passed');

await runCheck(
  browser,
  `globalThis.__panelSnapshotError = '读取失败：program not found';
  setTimeout(async () => {
    const post = (message) =>
      window.postMessage({ source: 'agent-host', version: 1, ...message }, '*');
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const hostMessages = () => JSON.parse(document.body.dataset.messages ?? '[]');
    const body = document.body;
    post({
      type: 'init',
      sessionId: 's1',
      workspace: 'D:\\\\\\\\work\\\\\\\\proj',
      theme: 'light',
      locale: 'zh-CN',
    });
    await wait(350);
    const summary = hostMessages()
      .filter((message) => message.type === 'summary')
      .at(-1);
    const errorBox = document.getElementById('error_box');
    const envOnlySummary =
      summary?.items?.length === 1 &&
      summary.items[0]?.id === 'environment' &&
      summary.items[0]?.action?.type === 'open' &&
      summary.items[0]?.action?.view === 'environment';
    const errorVisible =
      errorBox?.hidden === false &&
      errorBox.textContent.includes('读取 Deck 数据失败') &&
      errorBox.textContent.includes('program not found');
    post({ type: 'view', view: 'environment' });
    await wait(150);
    const envVisible =
      document.querySelector('.deck-card-title')?.textContent === '设置' &&
      document.getElementById('env_backend_button')?.disabled === false &&
      document.getElementById('env_location_button')?.disabled === false;
    body.dataset.errorstateenv = String(envOnlySummary && errorVisible && envVisible);
    globalThis.__panelSnapshotError = '';
    document.getElementById('env_backend_button')?.click();
    await wait(150);
    const pickerOpened = Boolean(document.getElementById('deck_backend_picker'));
    const markdownOption = [...document.querySelectorAll('.deck-backend-option')].find(
      (button) =>
        button.querySelector('.deck-backend-name')?.textContent === '本地 Markdown',
    );
    markdownOption?.click();
    await wait(500);
    const calls = globalThis.__panelCalls ?? [];
    const prefsSaved = calls.some(
      (call) =>
        call.name === 'preferences_set' &&
        call.args.workspace === 'D:\\\\\\\\work\\\\\\\\proj' &&
        call.args.backend === 'local-markdown',
    );
    const retried = calls.some(
      (call) =>
        call.name === 'snapshot' &&
        call.args.workspace === 'D:\\\\\\\\work\\\\\\\\proj' &&
        call.args.backend === 'local-markdown',
    );
    const backendLine = document.getElementById('env_backend_line')?.textContent ?? '';
    body.dataset.recoveredfromerror = String(
      pickerOpened &&
        prefsSaved &&
        retried &&
        document.getElementById('error_box')?.hidden === true &&
        backendLine.includes('local-markdown'),
    );
  }, 500);`,
  { errorstateenv: 'true', recoveredfromerror: 'true' },
  5000,
);
console.log('deck panel error environment entry test passed');

await runCheck(
  browser,
  `const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const remoteIssue = {
    id: '#3',
    path: '#3',
    effort: 'alpha',
    number: 3,
    slug: '3',
    title: '远端任务',
    status: 'open',
    isOpen: true,
    labels: ['ready-for-agent'],
    blockedBy: [],
    blockedByIds: [],
    commentsCount: 0,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/3' },
  };
  const emptyRemote = {
    backend: 'github-issues',
    workspace: 'D:\\\\work\\\\proj',
    trackerRoot: 'github-issues:o/r',
    writable: true,
    capabilities: {
      read: true,
      write: true,
      comments: true,
      labels: true,
      create: true,
      blockedBy: true,
    },
    efforts: [],
    warnings: [],
  };
  globalThis.__panelSnapshot = emptyRemote;
  globalThis.__panelDetails = { '#3': { ...remoteIssue, body: '远端正文', comments: [] } };
  globalThis.__opened = [];
  globalThis.open = (...args) => {
    globalThis.__opened.push(args);
    return null;
  };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await wait(400);
    const body = document.body;
    const emptyTitle = document.querySelector('.deck-init .deck-card-title')?.textContent ?? '';
    const hasInitInput = Boolean(document.querySelector('.deck-init .deck-input'));
    const revisionCalls = (globalThis.__panelCalls ?? []).filter((call) => call.name === 'revision').length;
    globalThis.__panelSnapshot = {
      ...emptyRemote,
      efforts: [
        {
          slug: 'alpha',
          title: '远端需求',
          path: '#alpha',
          open: { kind: 'url', url: 'https://github.com/o/r' },
          map: null,
          spec: null,
          issues: [remoteIssue],
        },
      ],
    };
    window.postMessage(
      { source: 'agent-host', version: 1, type: 'refresh', reason: 'tool-write' },
      '*',
    );
    await wait(500);
    const row = document.querySelector('.deck-ticket[data-issue-id="#3"]');
    const refreshed = Boolean(row) && row.textContent.includes('远端任务');
    row?.click();
    await wait(350);
    const openButton = [...document.querySelectorAll('.deck-detail-card button')].find(
      (node) => node.textContent.trim() === '打开原票',
    );
    openButton?.click();
    await wait(120);
    const messages = JSON.parse(body.dataset.messages ?? '[]');
    body.dataset.remoteissues = String(
      emptyTitle === '远端仓库还没有可显示的 issue' &&
        !hasInitInput &&
        revisionCalls === 0 &&
        refreshed &&
        globalThis.__opened[0]?.[0] === 'https://github.com/o/r/issues/3' &&
        !messages.some((message) => message.type === 'openFile'),
    );
  }, 300);`,
  { remoteissues: 'true' },
  5000,
);
console.log('deck panel remote issues test passed');

await runCheck(
  browser,
  `const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const makeIssue = (number) => ({
    id: '#' + number,
    path: '#' + number,
    effort: 'alpha',
    number,
    slug: String(number),
    title: '远端任务 ' + number,
    status: 'open',
    isOpen: true,
    labels: [],
    blockedBy: [],
    blockedByIds: [],
    commentsCount: 0,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/' + number },
  });
  const makePage = (page, count, offset, hasMore) => ({
    backend: 'github-issues',
    workspace: 'D:\\\\work\\\\proj',
    trackerRoot: 'github-issues:o/r',
    writable: true,
    capabilities: {
      read: true,
      write: true,
      comments: true,
      labels: true,
      create: true,
      blockedBy: true,
    },
    efforts: [
      {
        slug: 'alpha',
        title: '远端需求',
        path: '#alpha',
        open: { kind: 'url', url: 'https://github.com/o/r' },
        map: null,
        spec: null,
        issues: Array.from({ length: count }, (_, index) => makeIssue(offset + index + 1)),
      },
    ],
    warnings: [],
    pagination: { page, pageSize: 50, hasMore },
  });
  globalThis.__panelSnapshotPages = [makePage(1, 50, 0, true), makePage(2, 10, 50, false)];
  globalThis.__panelSnapshot = globalThis.__panelSnapshotPages[0];
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await wait(500);
    const rows = () => document.querySelectorAll('.deck-ticket').length;
    const snapshotPages = () =>
      (globalThis.__panelCalls ?? [])
        .filter((call) => call.name === 'snapshot')
        .map((call) => call.args.page);
    const first = rows();
    const initialPages = snapshotPages();
    const firstHint = document.querySelector('.deck-load-more')?.textContent ?? '';
    const main = document.querySelector('.deck-main');
    globalThis.__panelSnapshotDelayMs = 400;
    main.scrollTop = main.scrollHeight;
    main.dispatchEvent(new Event('scroll'));
    await wait(100);
    // 加载下一页的请求还在路上时用户往上滚；响应回来后应停在当前位置，而不是跳回发起时的底部。
    main.scrollTop = 123;
    await wait(600);
    const second = rows();
    const keptScroll = main.scrollTop;
    globalThis.__panelSnapshotDelayMs = 0;
    const afterPages = snapshotPages();
    const secondHint = document.querySelector('.deck-load-more')?.textContent ?? '';
    const mapCalls = (globalThis.__panelCalls ?? []).filter(
      (call) => call.name === 'map_tickets',
    ).length;
    document.getElementById('refresh_button')?.click();
    await wait(700);
    const refreshPages = (globalThis.__panelCalls ?? [])
      .filter((call) => call.name === 'snapshot' && call.args.refresh === true)
      .map((call) => call.args.page);
    document.body.dataset.remotepagination = String(
      first === 50 &&
        initialPages.length === 1 &&
        initialPages[0] === 1 &&
        firstHint.includes('已显示 50 条') &&
        second === 60 &&
        Math.abs(keptScroll - 123) <= 2 &&
        afterPages.length === 2 &&
        afterPages[1] === 2 &&
        secondHint.includes('已显示全部 60 条') &&
        mapCalls === 0 &&
        refreshPages.length === 2 &&
        refreshPages[0] === 1 &&
        refreshPages[1] === 2,
    );
  }, 300);`,
  { remotepagination: 'true' },
  7000,
);
console.log('deck panel remote pagination test passed');

await runCheck(
  browser,
  `const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const closedIssue = {
    id: '#3',
    path: '#3',
    effort: 'alpha',
    number: 3,
    slug: '3',
    title: '远端已完成任务',
    status: 'closed',
    isOpen: false,
    labels: [],
    blockedBy: [],
    blockedByIds: [],
    commentsCount: 0,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/3' },
  };
  const mapDoc = {
    path: '#1',
    title: '远端地图',
    status: 'closed',
    labels: ['wayfinder:map'],
    body: '## 目的',
    progress: null,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/1' },
    frontmatter: {},
  };
  globalThis.__panelSnapshot = {
    backend: 'github-issues',
    workspace: 'D:\\\\work\\\\proj',
    trackerRoot: 'github-issues:o/r',
    writable: true,
    capabilities: {
      read: true,
      write: true,
      comments: true,
      labels: true,
      create: true,
      blockedBy: true,
    },
    efforts: [
      {
        slug: 'alpha',
        title: '远端需求',
        path: '#alpha',
        open: { kind: 'url', url: 'https://github.com/o/r' },
        map: mapDoc,
        spec: null,
        issues: [closedIssue],
      },
    ],
    warnings: [],
  };
  globalThis.__panelDetails = {
    '#3': { ...closedIssue, body: '远端正文', frontmatter: {}, comments: [] },
  };
  globalThis.__opened = [];
  globalThis.open = (...args) => {
    globalThis.__opened.push(args);
    return null;
  };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await wait(400);
    const calls = () => globalThis.__panelCalls ?? [];
    const mapRow = document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]');
    const issueRow = document.querySelector('.deck-ticket[data-issue-id="#3"]');
    const listIcons =
      Boolean(mapRow?.querySelector('[title="打开原票"]')) &&
      Boolean(issueRow?.querySelector('[title="打开原票"]'));
    issueRow?.click();
    await wait(300);
    const detailButton = document.querySelector(
      '.deck-detail-card button[title="在浏览器打开远端 issue"]',
    );
    const detailIcon =
      Boolean(detailButton?.querySelector('svg')) &&
      detailButton?.textContent.includes('打开原票');
    const beforeSnapshots = calls().filter((call) => call.name === 'snapshot').length;
    const beforeDetails = calls().filter((call) => call.name === 'issue_detail').length;
    document.getElementById('refresh_button')?.click();
    await wait(450);
    const detailCalls = calls()
      .filter((call) => call.name === 'issue_detail')
      .slice(beforeDetails);
    const detailSynced =
      detailCalls.length === 1 &&
      detailCalls[0].args.refresh === true &&
      detailCalls[0].args.id === '#3' &&
      calls().filter((call) => call.name === 'snapshot').length === beforeSnapshots;
    [...document.querySelectorAll('.deck-back-bar button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await wait(220);
    const beforeListDetails = calls().filter((call) => call.name === 'issue_detail').length;
    document.getElementById('refresh_button')?.click();
    await wait(450);
    const listRefresh = calls()
      .filter((call) => call.name === 'snapshot')
      .slice(beforeSnapshots);
    const listSynced =
      listRefresh.some(
        (call) => call.args.refresh === true && call.args.page === 1,
      ) &&
      calls().filter((call) => call.name === 'issue_detail').length === beforeListDetails;
    document.body.dataset.remotedetail = String(
      listIcons && detailIcon && detailSynced && listSynced && globalThis.__opened.length === 0,
    );
  }, 300);`,
  { remotedetail: 'true' },
  7000,
);
console.log('deck panel remote detail cache and links test passed');

await runCheck(
  browser,
  `const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const mapDoc = {
    path: '#1',
    title: '远端地图',
    status: 'open',
    labels: ['wayfinder:map'],
    body: '## 目的\\n\\n地图正文',
    progress: null,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/1' },
    frontmatter: {},
  };
  const specDoc = {
    path: '#2',
    title: '远端规格',
    status: 'open',
    labels: ['wayfinder:spec'],
    body: '## 范围\\n\\n规格正文',
    progress: null,
    open: { kind: 'url', url: 'https://github.com/o/r/issues/2' },
    frontmatter: {},
  };
  globalThis.__panelSnapshot = {
    backend: 'github-issues',
    workspace: 'D:\\\\work\\\\proj',
    trackerRoot: 'github-issues:o/r',
    writable: true,
    capabilities: {
      read: true,
      write: true,
      comments: true,
      labels: true,
      create: true,
      blockedBy: true,
    },
    efforts: [
      {
        slug: 'alpha',
        title: '远端需求',
        path: '#alpha',
        open: { kind: 'url', url: 'https://github.com/o/r' },
        map: mapDoc,
        spec: specDoc,
        issues: [],
      },
    ],
    warnings: [],
  };
  globalThis.__panelDetails = {
    '#1': {
      ...mapDoc,
      id: '#1',
      path: '#1',
      effort: 'alpha',
      number: 1,
      slug: '1',
      issueType: 'map',
      type: 'map',
      isOpen: true,
      blockedBy: [],
      blockedByIds: [],
      commentsCount: 0,
      comments: [],
    },
    '#2': {
      ...specDoc,
      id: '#2',
      path: '#2',
      effort: 'alpha',
      number: 2,
      slug: '2',
      issueType: 'spec',
      type: 'spec',
      isOpen: true,
      blockedBy: [],
      blockedByIds: [],
      commentsCount: 0,
      comments: [],
    },
  };
  globalThis.__opened = [];
  globalThis.open = (...args) => {
    globalThis.__opened.push(args);
    return null;
  };
  setTimeout(async () => {
    window.postMessage(
      {
        source: 'agent-host',
        version: 1,
        type: 'init',
        sessionId: 's1',
        workspace: 'D:\\\\work\\\\proj',
        theme: 'light',
        locale: 'zh-CN',
      },
      '*',
    );
    await wait(400);
    const calls = () => globalThis.__panelCalls ?? [];
    document.querySelector('.deck-ticket[data-issue-id="effort:alpha"]')?.click();
    await wait(250);
    [...document.querySelectorAll('.deck-map-card button')]
      .find((node) => node.textContent.trim() === '查看地图详情')
      ?.click();
    await wait(350);
    const mapDetail = document.querySelector('.deck-detail-card')?.textContent ?? '';
    const beforeSnapshots = calls().filter((call) => call.name === 'snapshot').length;
    const beforeDetails = calls().filter((call) => call.name === 'issue_detail').length;
    document.getElementById('refresh_button')?.click();
    await wait(400);
    const detailCalls = calls()
      .filter((call) => call.name === 'issue_detail')
      .slice(beforeDetails);
    const mapRefresh =
      detailCalls.length === 1 &&
      detailCalls[0].args.refresh === true &&
      detailCalls[0].args.id === '#1' &&
      calls().filter((call) => call.name === 'snapshot').length === beforeSnapshots;
    [...document.querySelectorAll('.deck-back-bar button')]
      .find((node) => node.textContent.trim() === '返回')
      ?.click();
    await wait(250);
    [...document.querySelectorAll('.deck-map-card button')]
      .find((node) => node.textContent.trim() === '查看规格正文')
      ?.click();
    await wait(350);
    const specDetail = document.querySelector('.deck-detail-card')?.textContent ?? '';
    document.body.dataset.containerdetail = String(
      mapDetail.includes('地图正文') &&
        mapDetail.includes('map') &&
        !mapDetail.includes('新会话') &&
        specDetail.includes('规格正文') &&
        mapRefresh &&
        globalThis.__opened.length === 0,
    );
  }, 300);`,
  { containerdetail: 'true' },
  7000,
);
console.log('deck panel remote container detail test passed');
