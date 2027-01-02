---
id: 09-deckcraft
title: deckcraft安装后启动失败
status: closed
type: bug
labels: [bug]
blocked_by: []
---

# deckcraft安装后启动失败

## Comments

### comment 1
<!-- deck:at_ms=1798892245504 -->

已修复：根因是 manifest 声明 protocol: 3 而入口用协议 1 的行式 serve，宿主按协议 3 发二进制 svcd.ping 帧，插件的行读取等不到换行 → 不回就绪探测 → 宿主日志 start timed out waiting for ready（连续 5 次后 failed）。修法：src/main.rs 改 svcd_plugin::multiplex::serve，src/plugin.rs 为 DeckCraft 实现 multiplex::RawPlugin（不开 /raw，收到 raw 帧关闭该流，spec 钉住的 protocol: 3 不动）。验证：新增 tests/protocol_contract.rs 起真二进制按协议 3 帧跑 svcd.ping / tools/call ping / 未知能力 / svcd.shutdown（修前 4 红，修后 5 绿，0.06s）；cargo test 147 passed / 0 failed；cargo build --release --target x86_64-pc-windows-msvc 通过且 release 二进制实测回 {"id":1,"jsonrpc":"2.0","result":{"ok":true}} 并正常退出；python -m unittest discover -s scripts/tests -p "test_*.py" Ran 72 tests OK。提交 b121fdd。未验证：宿主控制台里重装 .spk 后真实启动（本机无控制台，需重出包复核）。
