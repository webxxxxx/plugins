/**
 * 汇总 Agent 顶栏“后台任务”的数字与运行状态。
 *
 * `tasks` 是主会话当前回合的状态行，继续在弹窗中单列展示，但不计入后台任务数量；
 * 数量只统计后台 jobs（含已结束/失败/中断，直到用户清空）。
 *
 * @param {unknown[]} tasks 主会话状态行
 * @param {unknown[]} jobs 后台进程作业与自动转后台的调用作业
 * @returns {{statusRows:number,total:number,running:number}}
 */
export function summarizeBackgroundTasks(tasks, jobs) {
  const statusRows = Array.isArray(tasks) ? tasks.length : 0;
  const jobList = Array.isArray(jobs)
    ? jobs.filter((job) => job !== null && job !== undefined)
    : [];
  const running = jobList.filter(
    (job) => job?.status === 'running' || job?.status === 'stopping',
  ).length;
  return { statusRows, total: jobList.length, running };
}
