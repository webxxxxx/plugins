// 独立测试插件 agent-test 的构建脚本。
// 前端源码在 webxui/（WebXUI AOT + Agent UI Pack），后端在 src/ 与 core/。
// 只构建自己的前端和后端，不再复制或依赖 ../agent 的 package。
import { existsSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { spawnSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");
const testPackage = join(here, "package");
const platform = process.argv[2];
if (platform === undefined || platform === "") {
  throw new Error("用法：node build.mjs <platform>");
}

async function findWebxuiRoot() {
  const candidates = [
    process.env.WEBXUI_ROOT,
    join(repoRoot, "..", "webxui"),
    join(repoRoot, "webxui"),
  ].filter((value) => typeof value === "string" && value !== "");
  for (const candidate of candidates) {
    if (existsSync(join(candidate, "package.json"))) return resolve(candidate);
  }
  return undefined;
}

const webxuiRoot = await findWebxuiRoot();
if (webxuiRoot === undefined) {
  console.warn("未找到 WebXUI 仓库；跳过 AOT 前端构建，使用 package 里已提交的前端产物。");
} else {
  const loader = join(webxuiRoot, "node_modules/tsx/dist/loader.mjs");
  const builder = join(here, "webxui/build.mjs");
  if (existsSync(loader)) {
    const result = spawnSync(
      process.execPath,
      ["--import", pathToFileURL(loader).href, builder],
      {
        cwd: repoRoot,
        env: { ...process.env, WEBXUI_ROOT: webxuiRoot },
        stdio: "inherit",
      },
    );
    if (result.status !== 0) throw new Error("Agent Test WebXUI AOT 构建失败");
  } else {
    console.warn("WebXUI 缺少 tsx；跳过 AOT 前端构建，使用 package 里已提交的前端产物。");
  }
}

const cargo = spawnSync("cargo", ["build", "--release", "--target", platform], {
  cwd: here,
  stdio: "inherit",
});
if (cargo.status !== 0) throw new Error("agent-test 后端编译失败");

const manifestText = await readFile(join(testPackage, "manifest.json"), "utf8");
const manifest = JSON.parse(manifestText);
const metaPath = join(testPackage, "payload/web/agent-test/meta.json");
if (existsSync(metaPath)) {
  const meta = JSON.parse(await readFile(metaPath, "utf8"));
  meta.name = manifest.name;
  meta.version = manifest.version;
  await writeFile(metaPath, JSON.stringify(meta, null, 2) + "\n", "utf8");
}
console.log("agent-test package 已准备：" + testPackage);
