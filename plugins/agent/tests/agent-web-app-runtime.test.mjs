// Agent WebXUI core-runtime host 浏览器冒烟：真实浏览器加载 payload，fake pluginUI RPC/SSE。
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { readFile, stat } from 'node:fs/promises';
import http from 'node:http';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import test from 'node:test';

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, '../../..');
const payload = join(here, '..', 'package', 'payload', 'web', 'agent-test');
const EDGE = process.env.BROWSER_PATH ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const TOKEN_PATH = '/plugin-ui/agent/tok/';
const TOKEN_PREFIX = TOKEN_PATH.slice(0, -1);

function findWebxuiRoot() {
  if (process.env.WEBXUI_ROOT) return resolve(process.env.WEBXUI_ROOT);
  let cursor = repoRoot;
  for (let depth = 0; depth < 8; depth += 1) {
    for (const candidate of [join(cursor, 'webxui'), join(cursor, '..', 'webxui')]) {
      if (existsSync(join(candidate, 'package.json'))) return resolve(candidate);
    }
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }
  return null;
}

const initialState = {
  ok: true,
  session_id: 's1',
  workspace: 'C:/work/proj',
  model: 'deepseek',
  running: false,
  messages: [
    { role: 'user', content: '旧问题' },
    { role: 'assistant', content: '旧回答' },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        {
          id: 'call-write',
          name: 'write_file',
          arguments: JSON.stringify({ path: 'C:/work/proj/notes.txt', content: 'hello' }),
        },
        {
          id: 'call-write-md',
          name: 'write_file',
          arguments: JSON.stringify({
            path: 'C:/work/proj/readme.md',
            content: '---\ntitle: Demo\n---\n\n# 渲染标题\n\n- 条目',
          }),
        },
      ],
    },
    { role: 'tool', tool_call_id: 'call-write', content: '{"ok":true}' },
    { role: 'tool', tool_call_id: 'call-write-md', content: '{"ok":true}' },
    {
      role: 'assistant',
      content:
        '请选择\n```question\n{"id":"deploy","title":"选择部署方式","options":[{"id":"docker","label":"Docker"},{"id":"native","label":"Native"}]}\n```',
    },
    {
      role: 'assistant',
      content: '',
      tool_calls: [
        {
          id: 'call-suggest',
          name: 'suggest_next_steps',
          arguments: JSON.stringify({
            items: [
              {
                intro: '继续下一步',
                prompt: '继续处理下一步',
                reason: '当前已有结果',
                gain: '更快推进',
                cost: '多一次确认',
                priority: 9,
              },
              {
                intro: '检查问题',
                prompt: '检查当前问题',
                reason: '先确认细节',
                gain: '减少返工',
                cost: '多一次往返',
                priority: 7,
              },
            ],
          }),
        },
      ],
    },
    {
      role: 'tool',
      tool_call_id: 'call-suggest',
      content: '{"accepted":true}',
    },
  ],
  messages_offset: 2,
  messages_total: 2,
  sessions: [
    { id: 's2', title: '会话二', last_user_at: Date.now() - 60_000, active: false },
    { id: 's1', title: '会话一', last_user_at: Date.now() - 120_000, active: true },
  ],
  projects: [{ name: 'proj' }],
  pending_approvals: [],
};

test('Agent core-runtime payload 在真实浏览器渲染页面', async (t) => {
  const webxuiRoot = findWebxuiRoot();
  if (!existsSync(EDGE) || webxuiRoot === null || !existsSync(join(payload, 'agent-chat.html'))) {
    t.skip('缺少 Edge、WEBXUI_ROOT 或 Agent payload');
    return;
  }
  const requireFromWebxui = createRequire(join(webxuiRoot, 'package.json'));
  const playwright = await import(pathToFileURL(requireFromWebxui.resolve('playwright-core')).href);
  const chromium = playwright.chromium ?? playwright.default?.chromium;
  const sse = new Set();
  const calls = [];
  const server = http.createServer(async (req, res) => {
    try {
      const url = new URL(req.url ?? '/', 'http://127.0.0.1');
      const rawPath = url.pathname;
      const pathname =
        rawPath === TOKEN_PREFIX || rawPath.startsWith(TOKEN_PREFIX + '/')
          ? rawPath.slice(TOKEN_PREFIX.length) || '/'
          : rawPath;
      if (pathname === '/rpc' && req.method === 'POST') {
        let raw = '';
        for await (const chunk of req) raw += chunk;
        const message = JSON.parse(raw);
        const name = message?.params?.name;
        calls.push({ name, input: message?.params?.arguments });
        if (name === 'session_switch') {
          const target = String(message?.params?.arguments?.session_id ?? '');
          initialState.session_id = target;
          initialState.sessions = initialState.sessions.map((session) => ({
            ...session,
            active: session.id === target,
          }));
        }
        const result =
          name === 'chat'
            ? { ok: true, session_id: 's1', accepted: true }
            : name === 'state'
            ? initialState
            : name === 'extensions_list' || name === 'extensions_refresh'
              ? {
                  protocol: 1,
                  revision: 1,
                  types: [],
                  extensions: [
                    {
                      id: 'question',
                      title: '提问选项',
                      type: 'interactive',
                      status: 'active',
                      entry: 'extensions/question/index.js',
                      permissions: [],
                    },
                    {
                      id: 'deck/board',
                      title: 'Deck 看板',
                      type: 'panel',
                      status: 'active',
                      placement: 'composer',
                      entry: 'board.html',
                      permissions: ['composer.insert', 'file.open', 'file.reveal'],
                      source: { kind: 'plugin', pluginId: 'deck' },
                    },
                  ],
                }
              : name === 'projects_list'
                ? { ok: true, projects: [{ name: 'alpha', path: 'C:/work/alpha' }] }
                : name === 'file_preview'
                  ? String(message?.params?.arguments?.path ?? '').endsWith('readme.md')
                    ? {
                        name: 'readme.md',
                        path: 'C:/work/proj/readme.md',
                        mime: 'text/markdown',
                        kind: 'text',
                        size: 40,
                        text: '---\ntitle: Demo\n---\n\n# 渲染标题\n\n- 条目',
                        reveal_supported: true,
                      }
                    : {
                        name: 'notes.txt',
                        path: 'C:/work/proj/notes.txt',
                        mime: 'text/plain',
                        kind: 'text',
                        size: 5,
                        text: 'hello',
                        reveal_supported: true,
                      }
                  : name === 'preferences_get'
                    ? { suggestionsEnabled: true }
                    : name === 'provider_catalog'
                      ? {
                          default_provider: 'deepseek',
                          providers: [
                            {
                              id: 'deepseek',
                              name: 'DeepSeek',
                              models: [
                                {
                                  id: 'deepseek-flash',
                                  name: 'deepseek-flash',
                                  effort_levels: ['low', 'high'],
                                },
                              ],
                            },
                          ],
                        }
                      : name === 'presets_list'
                        ? { active: 'standard', presets: [{ id: 'standard', name: 'Standard' }] }
                        : null;
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(
          JSON.stringify({
            jsonrpc: '2.0',
            id: message?.id,
            result: {
              content: [{ type: 'text', text: JSON.stringify(result) }],
              structuredContent: result,
            },
          }),
        );
        return;
      }
      if (pathname === '/api/v1/plugins/deck/ui-token' && req.method === 'POST') {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ token: 'tok', url: '/plugin-ui/deck/tok/', expiresIn: 3600 }));
        return;
      }
      if (pathname === '/plugin-ui/deck/tok/board.html') {
        res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        res.end(
          '<!doctype html><button id="insert">插入</button><button id="close">关闭</button><button id="openfile">打开文件</button><script>' +
            'window.addEventListener("message", (event) => {' +
            '  const data = event.data;' +
            '  if (data && data.source === "agent-host" && data.type === "init") {' +
            '    parent.postMessage({ source: "agent-panel", version: 1, type: "ready" }, "*");' +
            '  }' +
            '});' +
            'document.getElementById("close").addEventListener("click", () => {' +
            '  parent.postMessage({ source: "agent-panel", version: 1, type: "close" }, "*");' +
            '});' +
            'document.getElementById("insert").addEventListener("click", () => {' +
            '  parent.postMessage({ source: "agent-panel", version: 1, type: "insertPrompt", text: "面板插入" }, "*");' +
            '});' +
            'document.getElementById("openfile").addEventListener("click", () => {' +
            '  parent.postMessage({ source: "agent-panel", version: 1, type: "openFile", path: "C:/work/proj/notes.txt", workspace: "C:/work/proj" }, "*");' +
            '});' +
            '<\/script>',
        );
        return;
      }
      if (
        pathname === '/agent-panel-host.js' ||
        pathname === '/agent-panel-resize.js' ||
        pathname === '/agent-panel-bridge.js' ||
        pathname === '/agent-settings.css' ||
        pathname.startsWith('/extensions/')
      ) {
        const body = await readFile(join(payload, '..', pathname.slice(1)));
        res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' });
        res.end(body);
        return;
      }
      if (pathname === '/events') {
        res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
        res.write(': connected\n\n');
        sse.add(res);
        res.on('close', () => sse.delete(res));
        return;
      }
      const rel =
        pathname === '/' || pathname === '/index.html'
          ? 'index.html'
          : pathname.startsWith('/agent-test/')
            ? pathname.slice('/agent-test/'.length)
            : pathname.startsWith('/pages/')
              ? pathname.slice(1)
              : pathname === '/capabilities.json'
                ? 'capabilities.json'
                : pathname.slice(1);
      const file = join(payload, rel);
      if (!resolve(file).startsWith(resolve(payload))) {
        res.writeHead(403).end();
        return;
      }
      const info = await stat(file);
      if (!info.isFile()) {
        res.writeHead(404).end();
        return;
      }
      const body = await readFile(file);
      // svcd 在插件 UI 页面开头注入 token 根目录 base，嵌套入口的页面资源依赖它。
      const responseBody =
        extname(file) === '.html'
          ? Buffer.concat([Buffer.from(`<base href="${TOKEN_PATH}">\n`), body])
          : body;
      const mime =
        extname(file) === '.html'
          ? 'text/html; charset=utf-8'
          : extname(file) === '.js'
            ? 'text/javascript; charset=utf-8'
            : extname(file) === '.css'
              ? 'text/css; charset=utf-8'
              : 'application/json; charset=utf-8';
      res.writeHead(200, { 'content-type': mime });
      res.end(responseBody);
    } catch (error) {
      res.writeHead(500, { 'content-type': 'text/plain' });
      res.end(String(error));
    }
  });
  const port = await new Promise((resolvePort) => {
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      resolvePort(typeof address === 'object' && address !== null ? address.port : 0);
    });
  });
  let browser;
  let page;
  try {
    browser = await chromium.launch({ executablePath: EDGE, headless: true });
    page = await browser.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    await page.goto(`http://127.0.0.1:${port}${TOKEN_PATH}`, { waitUntil: 'domcontentloaded' });
    await page.waitForFunction(() => document.body.textContent?.includes('旧回答'), null, {
      timeout: 15_000,
    });
    assert.equal(errors.length, 0, errors.join('\n'));
    assert.equal(await page.locator('.wx-transcript-more').count(), 0, '消息列表顶部不应显示加载更多按钮');
    const userBubble = page.locator('.wx-message[data-role="user"]').first();
    await userBubble.waitFor();
    const bubbleStyle = await userBubble.evaluate((element) => {
      const style = getComputedStyle(element);
      return {
        background: style.backgroundColor,
        border: style.borderTopColor,
        maxWidth: style.maxWidth,
        marginLeft: style.marginLeft,
      };
    });
    assert.equal(bubbleStyle.background, 'rgb(238, 244, 255)');
    assert.equal(bubbleStyle.border, 'rgb(214, 228, 255)');
    assert.equal(bubbleStyle.maxWidth, '78%');
    assert.notEqual(bubbleStyle.marginLeft, '0px');
    const process = page.locator('.wx-process').first();
    await process.waitFor();
    await process.locator('.wx-process-summary').click();
    const processStep = process.locator('.wx-process-step').first();
    await processStep.locator('summary').click();
    const processText = await processStep.innerText();
    assert.match(processText, /输入/, '思考过程应显示工具输入');
    assert.match(processText, /输出/, '思考过程应显示工具输出');
    assert.match(processText, /\{"ok":true\}/, '思考过程应显示工具结果');
    const refreshIcon = page.locator('.agent-header-refresh');
    assert.ok(await refreshIcon.isVisible(), '桌面顶部应显示刷新图标');
    assert.equal((await refreshIcon.innerText()).trim(), '', '顶部刷新应是图标而非文字');
    assert.ok((await refreshIcon.locator('svg').count()) > 0, '顶部刷新图标应渲染 SVG');
    assert.ok((await page.locator('textarea').count()) > 0, 'Composer 未渲染');
    assert.match(await page.locator('.agent-sidebar').innerText(), /proj/);

    const sessionRowOne = page.locator('.agent-session-row').filter({ hasText: '会话一' }).first();
    await sessionRowOne.waitFor();
    assert.deepEqual(
      await sessionRowOne.locator('.agent-session-action').evaluateAll((items) =>
        items.map((item) => item.getAttribute('aria-label')),
      ),
      ['重命名 会话一', '归档 会话一', '删除 会话一', '更多操作 会话一'],
      '会话标题行应只显示重命名/归档/删除/更多操作',
    );
    assert.match(await sessionRowOne.innerText(), /\d{2}:\d{2}/, '会话行应显示时间');
    await sessionRowOne.locator('button[aria-haspopup="menu"]').click();
    const sessionMenu = page.locator('.agent-session-menu');
    await sessionMenu.waitFor();
    assert.match(await sessionMenu.innerText(), /置顶会话/);
    assert.match(await sessionMenu.innerText(), /分支会话/);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.agent-session-menu'));

    const sessionOrderBefore = await page.locator('.agent-session-open').allInnerTexts();
    await page.locator('.agent-session-open').filter({ hasText: '会话二' }).click();
    await page.waitForFunction(() =>
      document.querySelector('.agent-session-row.is-active .agent-session-open')?.textContent?.includes('会话二'),
    );
    const sessionOrderAfter = await page.locator('.agent-session-open').allInnerTexts();
    assert.deepEqual(sessionOrderAfter, sessionOrderBefore, '打开会话不应改变会话顺序');
    await page.locator('.agent-session-open').filter({ hasText: '会话一' }).click();
    await page.waitForFunction(() =>
      document.querySelector('.agent-session-row.is-active .agent-session-open')?.textContent?.includes('会话一'),
    );

    const modelButton = page.locator('.agent-composer-toolbar button[aria-label="本会话模型"]');
    await modelButton.click();
    await page.locator('.agent-toolbar-menu button[role="menuitemradio"]').first().waitFor();
    await page.waitForTimeout(150);
    const modelPopup = await page.evaluate(() => {
      const trigger = document.querySelector('.agent-composer-toolbar button[aria-label="本会话模型"]');
      const menu = document.querySelector('.agent-toolbar-menu');
      if (!trigger || !menu) return null;
      const anchorRect = trigger.getBoundingClientRect();
      const menuRect = menu.getBoundingClientRect();
      return {
        position: getComputedStyle(menu).position,
        anchorLeft: anchorRect.left,
        menuLeft: menuRect.left,
      };
    });
    assert.ok(modelPopup, '模型菜单未打开');
    assert.equal(modelPopup.position, 'fixed', '模型菜单应使用视口定位');
    assert.ok(
      Math.abs(modelPopup.menuLeft - modelPopup.anchorLeft) <= 2,
      `模型菜单应锚定到触发按钮，而不是工具栏左侧：${JSON.stringify(modelPopup)}`,
    );
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.agent-toolbar-menu'));

    await page.locator('.wx-transcript-viewport').evaluate((element) => {
      element.scrollTop = 0;
    });
    const scrollToBottom = page.locator('.wx-transcript-unread');
    await scrollToBottom.waitFor();
    assert.equal(await scrollToBottom.getAttribute('aria-label'), '回到底部');
    await scrollToBottom.click();
    await page.waitForFunction(() => document.querySelector('.wx-transcript-unread') === null);

    const suggestion = page.locator('.agent-suggestion-pill').first();
    await suggestion.waitFor();
    await suggestion.click();
    await page.waitForFunction(
      () => document.querySelector('textarea')?.value?.includes('继续处理下一步') === true,
    );
    await page.locator('.agent-sidebar-settings').click();
    await page.waitForSelector('.agent-settings-overlay');
    assert.ok(await page.locator('.agent-settings-dialog').isVisible(), '设置面板未打开');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.agent-settings-overlay'));
    await page.waitForSelector('[data-interaction-id="deploy"]');
    assert.equal(
      await page.locator('.agent-question-provider button').count(),
      0,
      'question 只应展示选项，不展示提交/取消按钮',
    );
    await page.locator('input[value="docker"]').check();
    await page.waitForFunction(() => {
      const button = [...document.querySelectorAll('button')].find(
        (item) => item.getAttribute('aria-label') === '发送消息',
      );
      return button !== undefined && !button.disabled;
    });
    await page.locator('button[aria-label="发送消息"]').click();
    await page.waitForTimeout(300);
    assert.ok(
      calls.some(
        (call) =>
          call.name === 'chat' &&
          Array.isArray(call.input?.interaction_responses) &&
          call.input.interaction_responses.length === 1,
      ),
      '提交选择后应携带 interaction_responses：' + JSON.stringify(calls),
    );
    const headerHeight = () =>
      page.locator('.agent-header').evaluate((element) => element.getBoundingClientRect().height);
    const headerOnTitle = await headerHeight();
    const notesFile = page.locator('.wx-message-file').filter({ hasText: 'notes.txt' }).first();
    await notesFile.waitFor();
    await notesFile.click();
    await page.waitForSelector('.agent-file-overlay.is-inline');
    const headerOnFile = await headerHeight();
    assert.equal(headerOnFile, headerOnTitle, '文件标签激活时顶栏高度不应变化');
    assert.equal(await page.locator('[role="dialog"]').count(), 0, '文件应在标签页中打开，而非对话框');
    assert.match(await page.locator('.agent-tabs').innerText(), /notes\.txt/);
    assert.ok(await page.locator('.agent-header .agent-tabs').isVisible(), '标签栏应融合进顶栏');
    assert.ok(
      await page.locator('.agent-tabs .agent-header-title').isVisible(),
      '会话标题应作为第一个标签页显示在标签栏中',
    );
    const tabCloseBorders = await page.locator('.agent-tabs .agent-tab-close').evaluateAll((buttons) =>
      buttons.map((button) => getComputedStyle(button).borderTopWidth),
    );
    assert.ok(
      tabCloseBorders.length > 0 && tabCloseBorders.every((width) => width === '0px'),
      '标签关闭应在标题右侧且没有独立边框',
    );
    const tabChrome = await page.locator('.agent-tab-holder').evaluateAll((holders) =>
      holders.map((holder) => {
        const style = getComputedStyle(holder);
        return {
          height: Math.round(holder.getBoundingClientRect().height * 100) / 100,
          border: style.borderTopWidth,
          background: style.backgroundColor,
        };
      }),
    );
    assert.ok(
      tabChrome.every((tab) => tab.height === tabChrome[0]?.height),
      '标签切换不应改变高度',
    );
    assert.ok(
      tabChrome.every((tab) => tab.border === '0px' && tab.background === 'rgba(0, 0, 0, 0)'),
      '标签不应有边框或底色',
    );
    const activeTabShadow = await page
      .locator('.agent-tab-holder.is-active')
      .first()
      .evaluate((holder) => getComputedStyle(holder).boxShadow);
    assert.match(activeTabShadow, /inset/, '当前标签只应有底部高亮线');
    assert.ok(
      await page.locator('.agent-file-actions button').evaluateAll((buttons) =>
        buttons.every((button) => button.textContent?.trim() === '' && button.querySelector('svg') !== null),
      ),
      '文件预览顶部操作应为图标',
    );
    assert.equal(
      await page
        .locator('[data-a2ui-id="transcript"]')
        .evaluate((element) => getComputedStyle(element).display),
      'none',
      '文件标签页激活时应隐藏聊天内容',
    );
    await page.locator('.agent-header-title').click();
    await page.waitForFunction(
      () => getComputedStyle(document.querySelector('[data-a2ui-id="transcript"]')).display !== 'none',
    );
    assert.equal(await page.locator('.agent-file-overlay.is-inline').count(), 0);
    assert.equal(await headerHeight(), headerOnFile, '切回会话标题标签时顶栏高度应保持一致');
    const readmeFile = page.locator('.wx-message-file').filter({ hasText: 'readme.md' }).first();
    await readmeFile.waitFor();
    await readmeFile.click();
    await page.waitForSelector('.agent-file-markdown');
    const markdownText = await page.locator('.agent-file-markdown').innerText();
    assert.match(markdownText, /渲染标题/, 'Markdown 文件应显示渲染后的内容');
    assert.doesNotMatch(markdownText, /title: Demo/, 'Markdown 预览不应显示 frontmatter');
    const measureTabs = () =>
      page.locator('.agent-tab-holder').evaluateAll((holders) =>
        holders.map((holder) => ({
          label: holder.textContent?.replace(/\s+/g, ' ').trim(),
          width: Math.round(holder.getBoundingClientRect().width * 100) / 100,
        })),
      );
    const tabsBeforeSwitch = await measureTabs();
    await page.locator('.agent-tab-label').filter({ hasText: 'notes.txt' }).click();
    await page.waitForFunction(() =>
      [...document.querySelectorAll('.agent-tab-holder.is-active .agent-tab-label')].some((label) =>
        label.textContent?.includes('notes.txt'),
      ),
    );
    const tabsWhileNotes = await measureTabs();
    await page.locator('.agent-tab-label').filter({ hasText: 'readme.md' }).click();
    await page.waitForFunction(() =>
      [...document.querySelectorAll('.agent-tab-holder.is-active .agent-tab-label')].some((label) =>
        label.textContent?.includes('readme.md'),
      ),
    );
    const tabsWhileReadme = await measureTabs();
    assert.deepEqual(tabsWhileNotes, tabsBeforeSwitch, '切换文件预览标签不应改变标签宽度');
    assert.deepEqual(tabsWhileReadme, tabsBeforeSwitch, '切回文件预览标签不应改变标签宽度');
    await page.locator('.agent-tab-close[aria-label="关闭文件标签 readme.md"]').click();
    await page.waitForFunction(() => document.querySelector('.agent-file-overlay.is-inline') === null);
    const panelEntry = page.locator('.agent-panel-entries-composer .agent-panel-entry-composer');
    await panelEntry.waitFor();
    assert.match(await panelEntry.first().textContent(), /Deck 看板/);
    await panelEntry.first().click();
    const panelFrame = page.locator('.agent-panel-overlay iframe');
    await panelFrame.waitFor();
    assert.ok(await page.locator('.agent-panel-close').isVisible(), '面板右侧应显示宿主关闭按钮');
    assert.match(
      (await panelFrame.getAttribute('src')) ?? '',
      /\/plugin-ui\/deck\/tok\/board\.html/,
    );
    const deckFrame = page.frameLocator('.agent-panel-overlay iframe');
    await deckFrame.locator('#insert').click();
    await page.waitForFunction(
      () => document.querySelector('textarea')?.value?.includes('面板插入') === true,
    );
    await deckFrame.locator('#close').click();
    await page.waitForFunction(() => document.querySelectorAll('.agent-panel-overlay').length === 0);
    const headerDeck = page.locator('.agent-header-icon[aria-label="打开面板 Deck 看板"]');
    assert.ok(await headerDeck.isVisible(), '关闭面板后顶部应显示面板图标入口');
    assert.ok(await page.locator('.agent-header-subagents').isVisible(), '顶部应显示子会话图标');
    assert.ok(await page.locator('.agent-header-tasks').isVisible(), '顶部应显示后台任务图标');
    assert.ok(await page.locator('.agent-header-compact').isVisible(), '顶部应显示压缩上下文图标');
    const headerBorders = await page.locator('.agent-header-tools button').evaluateAll((buttons) =>
      buttons.map((button) => getComputedStyle(button).borderTopWidth),
    );
    assert.ok(
      headerBorders.every((width) => width === '0px'),
      '顶部右侧图标不应带按钮边框',
    );
    await headerDeck.click();
    await page.waitForSelector('.agent-panel-overlay');
    await page
      .frameLocator('.agent-panel-overlay iframe')
      .locator('#openfile')
      .click();
    await page.waitForFunction(() => document.querySelectorAll('.agent-panel-overlay').length === 0);
    assert.match(
      await page.locator('.agent-tabs').innerText(),
      /notes\.txt/,
      'Deck 打开文件后应在主窗口文件标签中显示并关闭抽屉',
    );
    await page.locator('.agent-tabs .agent-tab-close').first().click();
    await page.waitForFunction(() => document.querySelector('.agent-file-overlay.is-inline') === null);
    await page.locator('.agent-sidebar-theme').click();
    await page.waitForFunction(() => document.documentElement.getAttribute('data-theme') === 'dark');
    const darkTheme = await page.evaluate(() => {
      const parse = (value) => {
        const match = value.match(/rgba?\(([^)]+)\)/);
        if (match === null) return { r: 0, g: 0, b: 0, a: 1 };
        const parts = match[1].split(',').map((part) => Number(part.trim()));
        return { r: parts[0], g: parts[1], b: parts[2], a: parts[3] ?? 1 };
      };
      const luminance = (color) => {
        const channel = (value) => {
          const next = value / 255;
          return next <= 0.03928 ? next / 12.92 : ((next + 0.055) / 1.055) ** 2.4;
        };
        return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
      };
      const contrast = (left, right) => {
        const a = luminance(left);
        const b = luminance(right);
        return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      };
      const backgroundOf = (element) => {
        let current = element;
        while (current !== null) {
          const color = parse(getComputedStyle(current).backgroundColor);
          if (color.a > 0.05) return color;
          current = current.parentElement;
        }
        return { r: 255, g: 255, b: 255, a: 1 };
      };
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const markdown = [...document.querySelectorAll('.wx-markdown')].find(
        (element) => visible(element) && element.innerText.trim().length > 0,
      );
      const column = document.querySelector('.wx-column[data-a2ui-id="main"]');
      const header = document.querySelector('.agent-header');
      const sidebar = document.querySelector('.agent-sidebar');
      const panelSummary = document.querySelector('.agent-panel-entries-composer');
      const composer = document.querySelector('.wx-composer');
      return {
        theme: document.documentElement.getAttribute('data-theme'),
        markdownContrast: markdown === null ? 0 : contrast(parse(getComputedStyle(markdown).color), backgroundOf(markdown)),
        columnLuminance: column === null ? 1 : luminance(backgroundOf(column)),
        headerLuminance: header === null ? 1 : luminance(backgroundOf(header)),
        sidebarLuminance: sidebar === null ? 1 : luminance(backgroundOf(sidebar)),
        panelSummaryLuminance: panelSummary === null ? 1 : luminance(backgroundOf(panelSummary)),
        composerLuminance: composer === null ? 1 : luminance(backgroundOf(composer)),
      };
    });
    assert.equal(darkTheme.theme, 'dark');
    assert.ok(darkTheme.markdownContrast >= 4.5, '暗色主题正文对比度不足：' + JSON.stringify(darkTheme));
    assert.ok(darkTheme.columnLuminance < 0.2, '暗色主题主区域仍是浅色：' + JSON.stringify(darkTheme));
    assert.ok(darkTheme.headerLuminance < 0.2, '暗色主题顶栏仍是浅色：' + JSON.stringify(darkTheme));
    assert.ok(darkTheme.sidebarLuminance < 0.2, '暗色主题侧栏仍是浅色：' + JSON.stringify(darkTheme));
    assert.ok(darkTheme.panelSummaryLuminance < 0.2, '暗色主题面板摘要条仍是浅色：' + JSON.stringify(darkTheme));
    assert.ok(darkTheme.composerLuminance < 0.2, '暗色主题输入区仍是浅色：' + JSON.stringify(darkTheme));
    await page.goto(`http://127.0.0.1:${port}${TOKEN_PATH}agent-test/agent-setup.html`, {
      waitUntil: 'domcontentloaded',
    });
    await page.waitForFunction(() => document.body.textContent?.includes('alpha'), null, {
      timeout: 15_000,
    });
    assert.equal(await page.locator('input[type="checkbox"]').isChecked(), true);
  } catch (error) {
    console.error('Agent browser smoke failed:', error);
    if (page !== undefined) {
      console.error('BODY:', await page.locator('body').textContent().catch(() => ''));
    }
    throw error;
  } finally {
    await browser?.close();
    for (const response of sse) response.destroy();
    server.closeAllConnections?.();
    await new Promise((resolveClose) => server.close(() => resolveClose()));
  }
});
