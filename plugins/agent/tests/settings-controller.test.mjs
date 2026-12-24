import assert from "node:assert/strict";
import { test } from "node:test";
import { createSettingsController } from "../webxui/client/controller/settings.mjs";

function createController() {
  return createSettingsController({
    invoke: async (capability) => {
      throw new Error(`unexpected invoke ${capability}`);
    },
    publish: () => {},
    isDisposed: () => false,
    refresh: async () => "",
    refreshProjectState: async () => "",
    onExtensionsChanged: () => {},
    setExtensionState: async () => {},
  });
}

test("settings errors auto dismiss and clear on tab switch", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const controller = createController();
  const failed = await controller.handle("settingsPresetSave", { name: "" });
  assert.equal(failed.accepted, false);
  assert.equal(controller.snapshot().error, "缺少预设名称");
  await controller.handle("settingsTabSelect", { tab: "mcp" });
  assert.equal(controller.snapshot().error, "");
  await controller.handle("settingsPresetSave", { name: "" });
  assert.equal(controller.snapshot().error, "缺少预设名称");
  t.mock.timers.tick(3999);
  assert.equal(controller.snapshot().error, "缺少预设名称");
  t.mock.timers.tick(1);
  assert.equal(controller.snapshot().error, "");
});

test("settings close clears error and cancels auto dismissal", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const controller = createController();
  await controller.handle("settingsPresetSave", { name: "" });
  assert.equal(controller.snapshot().error, "缺少预设名称");
  await controller.handle("settingsClose", {});
  assert.equal(controller.snapshot().error, "");
  t.mock.timers.tick(4000);
  assert.equal(controller.snapshot().error, "");
});

test("a newer settings error restarts the toast timer", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const controller = createController();
  await controller.handle("settingsPresetSave", { name: "" });
  t.mock.timers.tick(3000);
  await controller.handle("settingsPresetSave", { name: "" });
  t.mock.timers.tick(1001);
  assert.equal(controller.snapshot().error, "缺少预设名称");
  t.mock.timers.tick(2999);
  assert.equal(controller.snapshot().error, "");
});
