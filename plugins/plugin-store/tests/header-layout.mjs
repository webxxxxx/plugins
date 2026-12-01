// The store header is identity + one meta line; the refresh action belongs
// with the list controls, and inside the console's plugin window the page
// drops its own title block because the window chrome already names the
// plugin (#40).
//
//   node plugins/plugin-store/tests/header-layout.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const page = readFileSync(join(here, '..', 'package', 'payload', 'web', 'index.html'), 'utf8');

let failures = 0;
function check(name, condition) {
  if (condition) {
    console.log('ok   ' + name);
  } else {
    failures += 1;
    console.log('FAIL ' + name);
  }
}

check('the header keeps one meta line', /<p class="sub meta">/.test(page));
check('the old two-line sub block is gone', !page.includes('只显示当前设备可用的包 · 安装由 svcd'));
check('the header has no lone actions block', !page.includes('class="actions"') && !page.includes('.actions {'));
check('refresh sits between the toolbar and the list', (() => {
  const toolbar = page.indexOf('<div class="toolbar">');
  const refresh = page.indexOf('id="refresh"');
  const panel = page.indexOf('<section class="panel"');
  return toolbar >= 0 && refresh > toolbar && refresh < panel;
})());
check('inside a frame the page title is hidden', page.includes('body.framed main > header { display: none; }'));
check('the note moved into the footer',
  page.includes('<footer class="store-foot">只显示当前设备可用的包；安装由 svcd 校验签名与平台。</footer>'));
check('the frame flag is separate from the embedded detail',
  page.includes("if (FRAMED && !EMBEDDED) document.body.classList.add('framed');"));
check('the meta no longer prints an empty device', !page.includes("'device 未配置'"));

if (failures > 0) {
  console.log(failures + ' check(s) failed');
  process.exit(1);
}
console.log('header layout: ok');
