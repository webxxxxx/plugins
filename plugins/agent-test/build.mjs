// 独立测试插件 agent-test 的构建脚本。
// 复用 ../agent 的后端二进制、capabilities 与配置，只把 UI 入口指向 agent-test 页面，
// 不修改 agent 的安装包或部署。
import { access, cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");
const agentDir = join(repoRoot, "plugins/agent");
const agentPackage = join(agentDir, "package");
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
if (webxuiRoot !== undefined) {
  const loader = join(webxuiRoot, "node_modules/tsx/dist/loader.mjs");
  const builder = join(agentDir, "webxui/build.mjs");
  if (existsSync(loader) && existsSync(builder)) {
    const result = spawnSync(
      process.execPath,
      ["--import", pathToFileURL(loader).href, builder],
      {
        cwd: repoRoot,
        env: { ...process.env, WEBXUI_ROOT: webxuiRoot },
        stdio: "inherit",
      },
    );
    if (result.status !== 0) throw new Error("Agent WebXUI AOT 构建失败");
  }
}

const cargo = spawnSync("cargo", ["build", "--release", "--target", platform], {
  cwd: agentDir,
  stdio: "inherit",
});
if (cargo.status !== 0) throw new Error("agent 后端编译失败");

const manifestBefore = await readFile(join(testPackage, "manifest.json"), "utf8");
for (const entry of await readdir(testPackage)) {
  await rm(join(testPackage, entry), { recursive: true, force: true });
}
await cp(agentPackage, testPackage, { recursive: true, force: true });
// 二进制由 plugin-tools 从 agent target 复制到 payload/bin，避免带上旧平台的残留。
await rm(join(testPackage, "payload/bin"), { recursive: true, force: true });
await writeFile(join(testPackage, "manifest.json"), manifestBefore, "utf8");

const manifest = JSON.parse(manifestBefore);
const metaPath = join(testPackage, "payload/web/agent-test/meta.json");
if (existsSync(metaPath)) {
  const meta = JSON.parse(await readFile(metaPath, "utf8"));
  meta.name = manifest.name;
  meta.version = manifest.version;
  await writeFile(metaPath, JSON.stringify(meta, null, 2) + "\n", "utf8");
}
console.log("agent-test package 已准备：" + testPackage);
