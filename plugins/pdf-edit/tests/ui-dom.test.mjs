// pdf-edit 插件页的 headless 浏览器 DOM 回归（票 13）——**一条**，跑完页面主链路：
//
//   上传 PDF → inspect → render → 叠框（bbox/页尺寸 → 百分比位置）→ 点框选中 / 点空白取消 →
//   改文字行攒草稿 → 预检标红并拦下提交 → 原地改掉红字 → 单独移除草稿 →
//   提交被插件打回（失败是一次结果 `{"ok":false,"errors":[…]}`，结构化 errors[] 标红到草稿项）→
//   保存（output: "blob" + 下载）→ 表单字段 / 下拉 / 图片替换草稿 →
//   另存（output: "file" + out + overwrite）→ 旋转页（/Rotate = 90）降级 →
//   write_root 未配置的提示 + 另存路径留空被拦下（不发 edit）、填了路径才另存 →
//   整批级失败（`{"ok":false,"message":"…"}` 进结论那行小字，不标红草稿）。
//   改文字行那两步分别走「回车记入草稿」与「不点记入草稿直接点保存」。
//
// 范式照 plugins/deck/tests/ui-dom.test.mjs：node 起本地 http 服务真实页面、把 `plugin-ui.mjs`
// 换成桩（固定的 inspect / render / edit / upload / download）、headless Edge/Chrome 打开真实
// index.html 跑检查脚本，检查脚本把观察写成 `<body data-…>`，node 端比对 —— 对不上就红。
//
// 运行：node plugins/pdf-edit/tests/ui-dom.test.mjs
// 机器上没有 Chromium / Edge 时**跳过并说明**（CI 的 runner 上有；本地没装浏览器也不会误红）。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const webDir = path.join(root, 'package/payload/web');

function findBrowser() {
  const candidates = [
    process.env.BROWSER,
    'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
    'C:/Program Files/Google/Chrome/Application/chrome.exe',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/microsoft-edge',
    '/opt/google/chrome/chrome',
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  ].filter(Boolean);
  return candidates.find((candidate) => fs.existsSync(candidate));
}

/* ---- 桩数据：一次上传的 inspect 快照 / 每次 edit 的结果 --------------------- */

/** 内容 id 的形状（宿主的内容地址：`sha256:` + 64 位十六进制）。 */
const contentId = (char) => 'sha256:' + char.repeat(64);

const PDF1 = contentId('1');
const PDF2 = contentId('2');
const IMG = contentId('3');
const SAVE_BLOB = contentId('b');

/** 另存产物落盘的路径（`edit` 的 file 模式回显的 `out`）。 */
const OUT_PATH = 'D:\\work\\proj\\out\\edited\\out.pdf';
const OUT_PATH2 = 'D:\\work\\proj\\second.pdf';

/** 插件给的一条结构化错误（`errors[]` 里的 `message`；页面按原样摊给用户）。 */
const EDIT_ERROR = 'edits[0]：字体 Helvetica 编不出这些字形：Ω';

/** 整批级失败（`{"ok":false,"message":"…"}`）的一句话原因。 */
const BATCH_ERROR = '目标 second-out.pdf 已存在（需要 overwrite: true 才覆盖）';

/** 插件给的一条降级提示（`warnings[]`）。 */
const EDIT_WARNING = 'edits[0]：第 1 页的字体 SomeFont 没有可用度量，已降级为只改内容不重排';

/** 两页的文档：第 1 页 600×800 pt（2 行文字 + 3 个表单字段 + 1 张图），第 2 页 /Rotate = 90。 */
const doc = {
  page_count: 2,
  bytes: 20480,
  write_root: 'D:\\work\\proj\\out',
  pages: [
    {
      page: 0,
      width: 600,
      height: 800,
      rotate: 0,
      editable: true,
      reason: '',
      ocr_suggested: false,
      lines: [
        { id: 'p0-l0', page: 0, text: 'Hello', font: 'Helvetica', font_size: 12, bbox: [60, 80, 120, 20] },
        { id: 'p0-l1', page: 0, text: 'World', font: 'Times-Roman', font_size: 12, bbox: [60, 380, 300, 12] },
      ],
      fields: [
        { id: 'p0-f0', name: 'who', type: 'text', value: 'Ada', options: [], bbox: [300, 100, 120, 20] },
        { id: 'p0-f1', name: 'agree', type: 'checkbox', value: false, options: [], bbox: [300, 160, 24, 24] },
        {
          id: 'p0-f2',
          name: 'color',
          type: 'choice',
          value: 'r',
          options: [
            { value: 'r', label: '红' },
            { value: 'g', label: '绿' },
          ],
          bbox: [300, 220, 180, 20],
        },
      ],
      images: [{ id: 'p0-i0', name: 'logo', size: [64, 64], bbox: [360, 400, 120, 120] }],
    },
    {
      page: 1,
      width: 600,
      height: 800,
      rotate: 90,
      editable: true,
      reason: '',
      ocr_suggested: false,
      lines: [
        { id: 'p1-l0', page: 1, text: 'Rotated', font: 'Helvetica', font_size: 12, bbox: [60, 80, 120, 20] },
      ],
      fields: [],
      images: [],
    },
  ],
};

/** 桩数据：桩与检查脚本共用的那一份（`window.__pdfStubData`）。 */
const stubData = {
  doc,
  noWriteRootDoc: { ...doc, write_root: null },
  noWriteRoot: false,
  // 上传按调用顺序发 id：第 1 次是 PDF、第 2 次是替换图片、第 3 次是第二份 PDF。
  uploadIds: [PDF1, IMG, PDF2],
  // 每次 `edit` 的结果（按调用顺序消费；多一次调用就报错，免得页面偷偷多提交一次还看不出来）。
  editResults: [
    // 1) 打回：失败是一次**结果**（`{"ok":false,…}`、`isError` 为 false —— 插件退出 0）；
    //    结构化的 errors[] 按 kind + 下标指回 edits[0]（p0-l0）
    {
      text: JSON.stringify({
        ok: false,
        errors: [{ message: EDIT_ERROR, kind: 'edits', index: 0, id: 'p0-l0' }],
      }),
    },
    // 2) 保存（blob 模式）：产物是宿主内容库里的一个 blob
    { text: '已保存', structuredContent: { $blob: SAVE_BLOB } },
    // 3) 另存（file 模式）：回显落盘路径、计数与 warnings
    {
      text: JSON.stringify({
        out: OUT_PATH,
        bytes: 1234,
        edits: 0,
        fields: 2,
        images: 1,
        warnings: [EDIT_WARNING],
      }),
    },
    // 4) 另一份文档的另存（没有 write_root，out 也没填 → 插件侧按原文件名落盘）
    {
      text: JSON.stringify({ out: OUT_PATH2, bytes: 512, edits: 1, fields: 0, images: 0, warnings: [] }),
    },
    // 5) 整批级失败（`{"ok":false,"message":"…"}`）：一句话原因，不标红任何草稿项
    { text: JSON.stringify({ ok: false, message: BATCH_ERROR }) },
  ],
};

/* ---- 桩 plugin-ui.mjs（页面 import './plugin-ui.mjs'） -------------------- */

const pluginUiStub = `export function pluginUI() {
  const data = globalThis.__pdfStubData;
  const calls = (globalThis.__pdfCalls = globalThis.__pdfCalls ?? []);
  const record = (name, args) => calls.push({ name, args });
  const RENDER_IDS = ['c', 'd', 'e', 'f', 'g', 'h'];
  let uploads = 0;
  let renders = 0;
  return {
    blobArg: (id) => ({ $blob: id }),
    blobUrl: (id) => '/api/v1/blobs/' + id,
    async uploadBlob(file) {
      const id = data.uploadIds[uploads] ?? data.uploadIds[data.uploadIds.length - 1];
      uploads += 1;
      record('uploadBlob', { fileName: file.name, size: file.size });
      return { id, size: file.size };
    },
    async downloadBlob(id, options = {}) {
      record('downloadBlob', { id, filename: options.filename ?? '' });
      return null;
    },
    async invoke(name, args = {}) {
      record(name, args);
      if (name === 'inspect') {
        return JSON.stringify(data.noWriteRoot ? data.noWriteRootDoc : data.doc);
      }
      throw new Error('回归桩没准备这个能力：' + name);
    },
    async invokeResult(name, args = {}) {
      record(name, args);
      if (name === 'render') {
        const id = 'sha256:' + (RENDER_IDS[renders] ?? 'z').repeat(64);
        renders += 1;
        return { text: '', isError: false, content: [], structuredContent: { $blob: id }, raw: {} };
      }
      if (name === 'edit') {
        const preset = data.editResults.shift();
        if (!preset) {
          return {
            text: '回归桩：页面多提交了一次 edit（桩里只准备了 5 个结果）',
            isError: true,
            content: [],
            structuredContent: null,
            raw: {},
          };
        }
        return {
          text: preset.text,
          isError: Boolean(preset.isError),
          content: [],
          structuredContent: preset.structuredContent ?? null,
          raw: {},
        };
      }
      throw new Error('回归桩没准备这个能力：' + name);
    },
  };
}`;

/* ---- 页面里跑的检查脚本（注入到 index.html 的 </body> 前） ----------------- */

function browserCheck() {
  const body = document.body;
  const byId = (id) => document.getElementById(id);
  const put = (key, value) => {
    body.dataset[key] = typeof value === 'string' ? value : JSON.stringify(value);
  };
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const until = async (why, predicate) => {
    const deadline = Date.now() + 6000;
    for (;;) {
      let ok = false;
      try {
        ok = Boolean(predicate());
      } catch (error) {
        ok = false;
      }
      if (ok) return;
      if (Date.now() > deadline) throw new Error('等不到：' + why);
      await sleep(25);
    }
  };
  const callsOf = (name) => (globalThis.__pdfCalls ?? []).filter((call) => call.name === name);
  const lastOf = (name) => {
    const list = callsOf(name);
    return list[list.length - 1];
  };
  // 两个提交按钮都点得动 = 这次提交（上传 / 保存 / 另存）整段跑完了。
  const idle = () => !byId('btn-save').disabled && !byId('btn-save-as').disabled;
  const boxOf = (kind, id) =>
    document.querySelector('#overlay .box[data-kind="' + kind + '"][data-id="' + id + '"]');
  const listRow = (kind, id) =>
    document.querySelector('#object-lists .row[data-kind="' + kind + '"][data-id="' + id + '"]');
  const draftRow = (id) => document.querySelector('#draft-list .draft-row[data-id="' + id + '"]');
  const draftRows = () => document.querySelectorAll('#draft-list .draft-row').length;
  // 像用户那样把手上的文件交给 <input type=file>：造 File + DataTransfer，改 files 再派 change。
  const handFiles = (inputId, name, type, bytes) => {
    const input = byId(inputId);
    const transfer = new DataTransfer();
    transfer.items.add(new File([new Uint8Array(bytes)], name, { type }));
    input.files = transfer.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const pct = (raw) => Number(String(raw).replace('%', '')).toFixed(2);
  const boxesText = () =>
    Array.from(document.querySelectorAll('#overlay .box'))
      .map((box) =>
        [
          box.dataset.kind,
          ':',
          box.dataset.id,
          '@',
          pct(box.style.left),
          ',',
          pct(box.style.top),
          ',',
          pct(box.style.width),
          ',',
          pct(box.style.height),
        ].join(''),
      )
      .join(' ');

  (async () => {
    try {
      // 0) 页面的 module 脚本是 defer 的：等 boot 把状态行写上字再动手。
      await until('页面 boot', () => byId('status').textContent.length > 0);

      // 1) 上传 → inspect → render → 叠框
      handFiles('file', 'sample.pdf', 'application/pdf', [37, 80, 68, 70]);
      await until('叠框画出来', () => document.querySelectorAll('#overlay .box').length === 6);
      await until('渲染图加载完', () => byId('page-image').naturalWidth > 0);
      await until('上传后页面空闲', idle);

      put('upload', [callsOf('uploadBlob').length, callsOf('uploadBlob')[0].args.fileName].join('|'));
      put('inspect1', callsOf('inspect')[0].args);
      put('render1', callsOf('render')[0].args);
      put('imgsrc', byId('page-image').getAttribute('src'));
      put('img', [byId('page-image').naturalWidth, byId('page-image').complete].join('|'));
      put('boxes', boxesText());
      put('docmeta', [
        byId('doc-name').textContent,
        byId('doc-pages').textContent,
        byId('page-label').textContent,
      ].join('|'));
      put('writerootconfigured', String(byId('write-root-warn').hidden));

      // 2) 点框选中（侧栏出属性 + 编辑块）；点空白取消选中
      boxOf('line', 'p0-l0').click();
      put('selected', {
        boxOn: boxOf('line', 'p0-l0').classList.contains('on'),
        listRowOn: listRow('line', 'p0-l0').classList.contains('on'),
        editbar: !byId('editbar').hidden,
        target: byId('editbar-target').textContent,
        text: byId('editbar-text').value,
        size: byId('edit-font-size').value,
        boldDisabled: byId('edit-bold').disabled,
        facts: byId('sel-facts').textContent.includes('p0-l0'),
      });
      byId('page-frame').click();
      put('cleared', {
        boxOn: document.querySelectorAll('#overlay .box.on').length,
        editbarHidden: byId('editbar').hidden,
        emptyShown: !byId('sel-empty').hidden,
      });

      // 3) 改文字行：文本改到要重排 + 同时改字号 → 预检标红；这时点保存被页面拦下（不发 edit）
      boxOf('line', 'p0-l0').click();
      byId('editbar-text').value = 'a'.repeat(90);
      byId('edit-font-size').value = '14';
      byId('edit-apply').click();
      put('preflight', {
        rows: draftRows(),
        why: (draftRow('p0-l0').querySelector('.draft-why')?.textContent ?? '').length > 0,
        count: byId('drafts-count').textContent,
      });
      byId('btn-save').click();
      put('preflightblock', {
        edits: callsOf('edit').length,
        tone: byId('save-result').className,
      });

      // 4) 文本改短（字号仍是 14）：预检的红字消失；草稿还是那一条（原地改，不新开）。
      //    这一下按回车而不是点「记入草稿」—— 输入框里回车同样算记入。
      byId('editbar-text').value = 'Hello there';
      byId('editbar-text').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      const summary = draftRow('p0-l0').querySelector('.draft-summary').textContent;
      put('preflightfixed', {
        rows: draftRows(),
        why: Boolean(draftRow('p0-l0').querySelector('.draft-why')),
        summaryText: summary.includes('Hello there'),
        summarySize: summary.includes('14'),
      });

      // 5) 单独移除那条草稿（这就是撤销）
      draftRow('p0-l0').querySelector('.draft-remove').click();
      put('afterremove', {
        rows: draftRows(),
        emptyShown: !byId('drafts-empty').hidden,
        count: byId('drafts-count').textContent,
      });

      // 6) 输入框里改了字、**不点「记入草稿」直接点保存**：输入框里的改动被收编成草稿再提交；
      //    插件打回：结构化 errors[] 标红到那条草稿（草稿清单 / 叠框 / 对象清单三处），草稿留着
      byId('editbar-text').value = 'Hello!';
      byId('edit-font-size').value = '12';
      byId('btn-save').click();
      await until(
        '失败标红',
        () => Boolean(draftRow('p0-l0')?.classList.contains('bad')) && idle(),
      );
      put('errormark', {
        rowBad: draftRow('p0-l0').classList.contains('bad'),
        boxBad: boxOf('line', 'p0-l0').classList.contains('bad'),
        listRowBad: listRow('line', 'p0-l0').classList.contains('bad'),
        message: draftRow('p0-l0').querySelector('.draft-error')?.textContent ?? '',
        banner: !byId('commit-errors').hidden,
        rows: draftRows(),
        resultBad: byId('save-result').className.includes('bad'),
        note: (byId('save-result').querySelector('.save-note')?.textContent ?? '').length > 0,
      });

      // 7) 再点保存：成功 → 下载改好的 PDF、源换成产出的 blob、草稿清空、重新 inspect + 渲染
      byId('btn-save').click();
      await until(
        '保存成功',
        () => byId('save-result').className.includes('ok') && draftRows() === 0 && idle(),
      );
      put('saveargs', callsOf('edit')[1].args);
      put('download', callsOf('downloadBlob')[0].args);
      put('saveresult', {
        ok: byId('save-result').className.includes('ok'),
        note: Boolean(byId('save-result').querySelector('.save-note')),
        warningsHidden: byId('save-warnings').hidden,
      });
      put('aftersave', {
        rows: draftRows(),
        inspectPath: lastOf('inspect').args.path,
        docName: byId('doc-name').textContent,
      });

      // 8) 表单字段按 type 出控件（文本框 / 下拉只能是 options 里的项）；图片只做替换
      listRow('field', 'p0-f0').click();
      put('fieldcontrols', {
        text: !byId('field-row-text').hidden,
        checkbox: !byId('field-row-checkbox').hidden,
        choice: !byId('field-row-choice').hidden,
        value: byId('field-text').value,
      });
      byId('field-text').value = 'Grace';
      byId('field-apply').click();

      listRow('field', 'p0-f2').click();
      put(
        'choiceoptions',
        Array.from(byId('field-choice').options).map((option) => option.value + '=' + option.textContent),
      );
      byId('field-choice').value = 'g';
      byId('field-apply').click();

      listRow('image', 'p0-i0').click();
      handFiles('image-file', 'new-logo.png', 'image/png', [137, 80, 78, 71]);
      await until('图片草稿进清单', () => draftRows() === 3 && idle());
      put('imagedraft', {
        rows: draftRows(),
        kinds: Array.from(document.querySelectorAll('#draft-list .draft-row')).map(
          (row) => row.dataset.kind + ':' + row.dataset.id,
        ),
      });

      // 9) 另存：一次 edit（file 模式 + out 相对路径 + overwrite）→ 回显落盘路径、计数与 warnings
      byId('save-path').value = 'edited/out.pdf';
      byId('save-overwrite').checked = true;
      byId('btn-save-as').click();
      await until(
        '另存成功',
        () => byId('save-result').className.includes('ok') && draftRows() === 0 && idle(),
      );
      put('saveasargs', callsOf('edit')[2].args);
      const note = byId('save-result').querySelector('.save-note')?.textContent ?? '';
      put('saveasresult', {
        ok: byId('save-result').className.includes('ok'),
        counts: note.includes('字段 2 个') && note.includes('图片 1 张'),
        warningsShown: !byId('save-warnings').hidden,
        warningText: byId('save-warnings').firstElementChild?.textContent ?? '',
      });
      put('saveassource', lastOf('inspect').args.path);
      put('saveasname', byId('doc-name').textContent);

      // 10) 旋转页（/Rotate = 90）：只警告、不画叠框，清单仍能选对象
      byId('next').click();
      await until('旋转页渲染完', () => !byId('page-frame').hidden && !byId('rot-warn').hidden);
      put('rotatepage', {
        warn: !byId('rot-warn').hidden,
        mentions90: byId('rot-warn').textContent.includes('90'),
        boxes: document.querySelectorAll('#overlay .box').length,
        label: byId('page-label').textContent,
      });
      listRow('line', 'p1-l0').click();
      put('rotateselect', {
        editbar: !byId('editbar').hidden,
        target: byId('editbar-target').textContent,
        text: byId('editbar-text').value,
      });

      // 11) write_root 未配置：顶部明说另存没有边界保护；另存路径留空被页面上拦下（不发 edit），
      //     填了路径才另存（out 就是填的那个）
      globalThis.__pdfStubData.noWriteRoot = true;
      handFiles('file', 'second.pdf', 'application/pdf', [37, 80, 68, 70]);
      await until('第二份文档读进来', () => byId('doc-name').textContent === 'second.pdf');
      await until('第二份的叠框画出来', () => document.querySelectorAll('#overlay .box').length === 6 && idle());
      put('writerootwarn', {
        visible: !byId('write-root-warn').hidden,
        mentionsWriteRoot: byId('write-root-warn').textContent.includes('write_root'),
      });

      listRow('line', 'p0-l0').click();
      byId('editbar-text').value = 'Hello there';
      byId('edit-apply').click();
      byId('save-path').value = '';
      byId('save-overwrite').checked = false;
      byId('btn-save-as').click();
      put('saveasemptyoutblocked', {
        edits: callsOf('edit').length,
        tone: byId('save-result').className,
        mentions: byId('save-result').textContent.includes('write_root 未配置'),
        placeholder: byId('save-path').placeholder.includes('必须填'),
      });
      byId('save-path').value = 'second-out.pdf';
      byId('btn-save-as').click();
      await until(
        '填了路径的另存成功',
        () => byId('save-result').className.includes('ok') && draftRows() === 0 && idle(),
      );
      put('saveaswithpath', callsOf('edit')[3].args);

      // 12) 整批级失败也是一次**结果**（`{"ok":false,"message":"…"}`、`isError` 为 false）：
      //     原因进结论那行小字，不把任何草稿标红、不往顶部兜底里挂
      listRow('line', 'p0-l0').click();
      byId('editbar-text').value = 'Hello there';
      byId('btn-save').click();
      await until('整批级失败显示出来', () => byId('save-result').className.includes('bad') && idle());
      put('batchfailure', {
        tone: byId('save-result').className,
        mentions: byId('save-result').textContent.includes(BATCH_ERROR),
        marked: document.querySelectorAll('#draft-list .draft-row.bad').length,
        rows: draftRows(),
        bannerHidden: byId('commit-errors').hidden,
      });
    } catch (error) {
      put('error', String(error && error.message ? error.message : error));
    }
  })();
}

/* ---- 本地 http 服务 + headless 浏览器 ------------------------------------- */

/** 一张 1×1 的 PNG：`render` 的 `$blob` 地址要真的能当 `<img src>` 加载，否则页面会把渲染记成失败。 */
const ONE_PIXEL_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

function startServer() {
  const server = http.createServer((req, res) => {
    res.setHeader('Connection', 'close');
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/plugin-ui.mjs') {
      res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' });
      res.end(pluginUiStub);
      return;
    }
    if (url.pathname.startsWith('/api/v1/blobs/')) {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(ONE_PIXEL_PNG);
      return;
    }
    if (url.pathname === '/' || url.pathname === '/index.html') {
      const html = fs.readFileSync(path.join(webDir, 'index.html'), 'utf8');
      const injected =
        `<script>window.__pdfStubData = ${JSON.stringify(stubData)};</script>` +
        `<script>(${browserCheck.toString()})();</script>`;
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(html.replace('</body>', `${injected}</body>`));
      return;
    }
    const file = path.join(webDir, url.pathname.replace(/^\/+/, ''));
    if (!file.startsWith(webDir) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    const types = {
      '.js': 'text/javascript; charset=utf-8',
      '.mjs': 'text/javascript; charset=utf-8',
      '.css': 'text/css; charset=utf-8',
      '.html': 'text/html; charset=utf-8',
      '.svg': 'image/svg+xml',
    };
    res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
    res.end(fs.readFileSync(file));
  });
  server.keepAliveTimeout = 100;
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

const decodeAttribute = (raw) =>
  raw
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&amp;/g, '&');

const attributeOf = (body, name) => {
  const match = body.match(new RegExp(`\\sdata-${name}="([^"]*)"`));
  return match ? decodeAttribute(match[1]) : null;
};

/** 跑一遍页面，把 `<body data-…>` 上的观察与 `expected` 逐条比对。 */
async function runCheck(browser, expected, budget = 20000) {
  const server = await startServer();
  const port = server.address().port;
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'pdf-edit-ui-dom-'));
  let stdout = '';
  let stderr = '';
  const cleanup = () => {
    server.close();
    fs.rmSync(profile, { recursive: true, force: true });
  };
  try {
    await new Promise((resolve, reject) => {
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
        { stdio: ['ignore', 'pipe', 'pipe'] },
      );
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        reject(new Error(`浏览器超时；stderr=${stderr.slice(0, 800)}`));
      }, 60000);
      child.stdout.on('data', (chunk) => {
        stdout += chunk;
      });
      child.stderr.on('data', (chunk) => {
        stderr += chunk;
      });
      child.on('error', reject);
      child.on('close', (code) => {
        clearTimeout(timer);
        if (!stdout) {
          reject(
            new Error(`浏览器没吐出 DOM（code=${code}；stderr=${stderr.slice(0, 800)}）`),
          );
          return;
        }
        resolve();
      });
    });

    const body = stdout.match(/<body[^>]*>/)?.[0] ?? '';
    const scriptError = attributeOf(body, 'error');
    assert.equal(scriptError, null, `页面里的检查脚本报错：${scriptError}`);

    for (const [name, want] of Object.entries(expected)) {
      const got = attributeOf(body, name);
      assert.notEqual(got, null, `页面没写出 data-${name}（body 开头：${body.slice(0, 600)}）`);
      if (want !== null && typeof want === 'object') {
        assert.deepEqual(JSON.parse(got), want, `data-${name} 对不上`);
      } else {
        assert.equal(got, want, `data-${name} 对不上`);
      }
    }
  } finally {
    cleanup();
  }
}

const browser = findBrowser();
if (!browser) {
  console.log(
    'pdf-edit ui-dom 跳过：这台机器上没找到 Chromium / Edge（装一个或设 BROWSER=<浏览器可执行文件> 再跑）',
  );
  process.exit(0);
}

await runCheck(browser, {
  // 1) 上传 → inspect（源是上传回来的 blob）→ render（缺省 144 dpi，不传 dpi）→ 叠框
  upload: '1|sample.pdf',
  inspect1: { path: { $blob: PDF1 } },
  render1: { path: { $blob: PDF1 }, page: 0 },
  imgsrc: '/api/v1/blobs/' + contentId('c'),
  img: '1|true',
  // 叠框：bbox（pt，左上原点）÷ 页尺寸（600×800 pt）→ 图上的百分比位置
  boxes: [
    'line:p0-l0@10.00,10.00,20.00,2.50',
    'line:p0-l1@10.00,47.50,50.00,1.50',
    'field:p0-f0@50.00,12.50,20.00,2.50',
    'field:p0-f1@50.00,20.00,4.00,3.00',
    'field:p0-f2@50.00,27.50,30.00,2.50',
    'image:p0-i0@60.00,50.00,20.00,15.00',
  ].join(' '),
  docmeta: 'sample.pdf|共 2 页|第 1 / 2 页',
  writerootconfigured: 'true',

  // 2) 点框选中 / 点空白取消选中
  selected: {
    boxOn: true,
    listRowOn: true,
    editbar: true,
    target: '文字行 p0-l0',
    text: 'Hello',
    size: '12',
    boldDisabled: false,
    facts: true,
  },
  cleared: { boxOn: 0, editbarHidden: true, emptyShown: true },

  // 3) 预检标红并拦下提交（不发 edit）
  preflight: { rows: 1, why: true, count: '1 条' },
  preflightblock: { edits: 0, tone: 'save-result bad' },

  // 4) 改掉要重排的内容 → 红字消失，草稿原地改（不新开一条）
  preflightfixed: { rows: 1, why: false, summaryText: true, summarySize: true },

  // 5) 单独移除草稿
  afterremove: { rows: 0, emptyShown: true, count: '' },

  // 6) 打回：结构化 errors[] 标红到草稿项（草稿清单 / 叠框 / 对象清单三处），顶部兜底不出现，草稿留着
  errormark: {
    rowBad: true,
    boxBad: true,
    listRowBad: true,
    message: EDIT_ERROR,
    banner: false,
    rows: 1,
    resultBad: true,
    note: true,
  },

  // 7) 保存 = 一次 edit（blob 模式）+ downloadBlob；源换成产出的 blob，草稿清空，重新 inspect
  saveargs: { path: { $blob: PDF1 }, edits: [{ id: 'p0-l0', text: 'Hello!' }], output: 'blob' },
  download: { id: SAVE_BLOB, filename: 'sample.pdf' },
  saveresult: { ok: true, note: true, warningsHidden: true },
  aftersave: { rows: 0, inspectPath: { $blob: SAVE_BLOB }, docName: 'sample.pdf' },

  // 8) 表单字段按 type 出控件；下拉只能从 options 里选；图片只做替换
  fieldcontrols: { text: true, checkbox: false, choice: false, value: 'Ada' },
  choiceoptions: ['r=红', 'g=绿'],
  imagedraft: { rows: 3, kinds: ['field:p0-f0', 'field:p0-f2', 'image:p0-i0'] },

  // 9) 另存 = 一次 edit（file 模式 + out + overwrite）；回显路径、计数与 warnings
  saveasargs: {
    path: { $blob: SAVE_BLOB },
    fields: [
      { id: 'p0-f0', value: 'Grace' },
      { id: 'p0-f2', value: 'g' },
    ],
    images: [{ id: 'p0-i0', path: { $blob: IMG } }],
    output: 'file',
    out: 'edited/out.pdf',
    overwrite: true,
  },
  saveasresult: { ok: true, counts: true, warningsShown: true, warningText: EDIT_WARNING },
  saveassource: OUT_PATH,
  saveasname: 'out.pdf',

  // 10) 旋转页：只警告、不画叠框；清单里仍能选对象
  rotatepage: { warn: true, mentions90: true, boxes: 0, label: '第 2 / 2 页' },
  rotateselect: { editbar: true, target: '文字行 p1-l0', text: 'Rotated' },

  // 11) write_root 未配置 → 顶部提示 + 占位文案说明要填路径；留空另存被页面拦下（不发 edit），
  //     填了路径才另存，out 就是填的那个
  writerootwarn: { visible: true, mentionsWriteRoot: true },
  saveasemptyoutblocked: { edits: 3, tone: 'save-result bad', mentions: true, placeholder: true },
  saveaswithpath: {
    path: { $blob: PDF2 },
    edits: [{ id: 'p0-l0', text: 'Hello there' }],
    output: 'file',
    out: 'second-out.pdf',
  },

  // 12) 整批级失败（`{"ok":false,"message":"…"}`）：原因进结论那行小字，草稿留着但不标红
  batchfailure: { tone: 'save-result bad', mentions: true, marked: 0, rows: 1, bannerHidden: true },
});

console.log('pdf-edit 插件页 DOM 回归通过：上传 / 叠框 / 选中 / 草稿 / 预检 / 标红 / 保存 / 另存 / 旋转页 / write_root / 整批级失败');
