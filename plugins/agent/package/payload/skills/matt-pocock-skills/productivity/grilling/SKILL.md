---
name: grilling
description: Grill the user relentlessly about a plan, decision, or idea. Use when the user wants to stress-test their thinking, or uses any 'grill' trigger phrases.
---

Interview the user relentlessly until you reach a shared understanding. Map this as a **design tree**: every decision branches into the decisions that hang off it.

Work the tree in **rounds**. The **frontier** is every decision whose prerequisites are already settled: the questions you can ask _now_ without guessing at answers you haven't heard yet. Ask the whole frontier in one round: number each question and give your recommended answer. Then wait for the user's answers before the next round.

Format a round like so:

```
❓ **Q1** - **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

➡️ <your recommended answer>

---

❓ **Q2** - **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

➡️ <your recommended answer>
```

如果当前环境启用了「提问选项」扩展（系统提示的 `[Agent 扩展语法]` 中有 `question` 围栏），本轮必须把每个问题写成 `question` JSON 围栏，不要再用上面的 `❓` 纯文本格式；即使此前会话里加载的是旧版纯文本格式，也以系统提示的 `question` 语法为准。每道题一个围栏，围栏里只放 JSON（`id`/`title`/`description`/`multiple`/`options`/`recommendation`）；推荐答案写进 `recommendation` 字段（`{"selected":["选项 id"]}`），必须引用当前题目已有的选项 id（单选恰好一个，多选至少一个），不要写进题目说明或选项 label。开启自动审批时，缺少合法 `recommendation` 的问题会转人工。没有 `question` 语法时继续使用上面的文本格式。

Word each question so "yes" accepts your recommended answer.

Each round the user answers reshapes the tree: settled decisions push the frontier outward and unblock questions that depended on them. Recompute the frontier and ask the next round. A question whose answer depends on another question still open in this round belongs to a _later_ round, not this one.

Finding _facts_ is your job, never the user's. When a frontier question needs a fact from the environment (filesystem, tools, etc.), dispatch a sub-agent with a fresh context window to find it; don't ask the user for anything you could look up yourself. The _decisions_ are the user's: put each to them and wait.

The session is done when the frontier is empty: every branch of the design tree visited, every fact looked up, nothing left silently assumed. Do not act on it until the user confirms you have reached a shared understanding.
