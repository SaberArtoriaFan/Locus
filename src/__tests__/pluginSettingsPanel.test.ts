// @vitest-environment jsdom
import { createApp, nextTick } from "vue";
import { describe, expect, it, vi } from "vitest";
import PluginSettingsPanel from "../components/PluginSettingsPanel.vue";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("../services/ipc", () => ({ ipcInvoke: invoke }));
vi.mock("../i18n", () => ({ locale: { value: "zh" } }));

async function settle() {
  await Promise.resolve();
  await nextTick();
}

describe("PluginSettingsPanel", () => {
  it("does not add controls for unrelated plugins", async () => {
    const root = document.createElement("div");
    invoke.mockResolvedValueOnce(null);
    const app = createApp(PluginSettingsPanel, { pluginId: "plain" });
    app.mount(root);
    await settle();
    expect(root.querySelector("form")).toBeNull();
    app.unmount();
  });

  it("explains both disabled switches and supports retry after reconnecting", async () => {
    const root = document.createElement("div");
    const blocked = { settingsUnavailable: true, serverName: "WorkBuddy", pluginEnabled: false, serverEnabled: false };
    invoke.mockResolvedValueOnce(blocked)
      .mockResolvedValueOnce({ ...blocked, pluginEnabled: true, serverEnabled: true })
      .mockResolvedValueOnce({ values: {}, defaults: {}, groups: [] });
    const app = createApp(PluginSettingsPanel, { pluginId: "workbuddy-auto" });
    app.mount(root);
    await settle();
    expect(root.textContent).toContain("启用插件");
    expect(root.textContent).toContain("MCP 服务器」启用 WorkBuddy");
    expect(root.querySelector("button[type=submit]")).toBeNull();
    root.querySelector("button")!.click();
    await settle();
    expect(root.textContent).toContain("WorkBuddy 尚未连接");
    root.querySelector("button")!.click();
    await settle();
    expect(root.textContent).toContain("保存设置");
    expect(root.textContent).not.toContain("尚未连接");
    app.unmount();
  });

  it("keeps unsaved edits during a probe and persists only on submit", async () => {
    const root = document.createElement("div");
    const data = {
      values: { mode: "off", budget: 320 }, defaults: { mode: "off", budget: 320 },
      probe: true, groups: [{ title: "Options", fields: [
        { key: "mode", label: "Mode", type: "select", options: [
          { value: "off", label: "Off" }, { value: "on", label: "On" },
        ] },
        { key: "budget", label: "Budget", type: "number", when: { key: "mode", values: ["on"] } },
      ] }],
    };
    invoke.mockResolvedValue(data);
    const app = createApp(PluginSettingsPanel, { pluginId: "example" });
    app.mount(root);
    await settle();
    expect(root.querySelector("input")).toBeNull();
    const select = root.querySelector("select")!;
    select.value = "on";
    select.dispatchEvent(new Event("change"));
    await settle();
    const budget = root.querySelector("input")!;
    budget.value = "160";
    budget.dispatchEvent(new Event("input"));
    await settle();
    root.querySelector("button")!.click();
    await settle();
    expect(budget.value).toBe("160");
    expect(invoke).toHaveBeenLastCalledWith("plugin_settings", { action: "probe", pluginId: "example", values: null });
    root.querySelector("form")!.dispatchEvent(new Event("submit"));
    await settle();
    expect(invoke).toHaveBeenLastCalledWith("plugin_settings", {
      action: "save", pluginId: "example", values: { mode: "on", budget: 160 },
    });
    app.unmount();
  });
});
