import assert from "node:assert/strict";
import { summarizeBackgroundTasks } from "../package/payload/web/agent-task-summary.js";

const mainTurn = { id: "main-turn", kind: "session", status: "running" };
const runningJob = { id: "job-running", status: "running" };
const stoppingJob = { id: "job-stopping", status: "stopping" };
const settledJob = { id: "job-settled", status: "settled" };
const interruptedJob = { id: "job-interrupted", status: "interrupted" };

assert.deepEqual(summarizeBackgroundTasks([], []), {
  statusRows: 0,
  total: 0,
  running: 0,
});

assert.deepEqual(
  summarizeBackgroundTasks([mainTurn], []),
  { statusRows: 1, total: 0, running: 0 },
  "主会话当前回合运行不应被算成一个后台任务",
);

const tasks = [mainTurn];
const jobs = [runningJob, stoppingJob, settledJob, interruptedJob];
assert.deepEqual(
  summarizeBackgroundTasks(tasks, jobs),
  { statusRows: 1, total: 4, running: 2 },
  "数字固定为后台 jobs 总数，running/stopping 只决定运行中状态",
);
assert.equal(tasks.length, 1);
assert.equal(jobs.length, 4);

assert.deepEqual(
  summarizeBackgroundTasks(undefined, [settledJob]),
  { statusRows: 0, total: 1, running: 0 },
  "仅有已结束作业时仍显示总数但无运行中状态",
);
assert.deepEqual(summarizeBackgroundTasks(null, null), {
  statusRows: 0,
  total: 0,
  running: 0,
});
assert.deepEqual(summarizeBackgroundTasks([mainTurn], [null, runningJob, undefined]), {
  statusRows: 1,
  total: 1,
  running: 1,
});

console.log("task-summary tests passed");
