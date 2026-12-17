// @vitest-environment jsdom
import { createApp, defineComponent, h, nextTick, reactive } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ComposerActions from "../components/chat/ComposerActions.vue";
import { useChatPluginActions } from "../components/chat/useChatPluginActions";
import ReplyJumpButton from "../components/chat/ReplyJumpButton.vue";
import type { EffortLevel, ModelOption } from "../types";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(), list: vi.fn(), release: vi.fn(),
  changed: undefined as undefined | (() => Promise<void>),
}));
vi.mock("../services/ipc", () => ({ ipcInvoke: mocks.invoke }));
vi.mock("../services/plugin", () => ({ pluginListInstalled: mocks.list }));
vi.mock("../services/locusRuntime", () => ({
  getLocusRuntime: () => ({
    kind: "tauri",
    subscribe: async (_: string, fn: () => Promise<void>) => {
      mocks.changed = fn;
      return mocks.release;
    },
  }),
}));
vi.mock("../i18n", () => ({ locale: { value: "zh" }, t: (s: string) => s }));

const plugin = {
  id: "test-editor", name: "Test Editor", enabled: true, scope: "app",
  composerActions: [
    { id: "dictate", kind: "voiceTyping", label: "语音输入" },
    { id: "polish", kind: "rewrite", label: "优化提示词" },
  ],
};
const cleanups: Array<() => void> = [];
async function flush() {
  await Promise.resolve();
  await nextTick();
  await nextTick();
}

async function mount() {
  const state = reactive({
    text: "hello 中文 @file", sessionId: "one", model: "openai/gpt-5.4",
    effort: "high" as EffortLevel, effortLevels: ["low", "high", "ultra", "persistent"] as EffortLevel[],
    models: [
      { id: "openai/gpt-5.4", name: "GPT", provider: "openai_codex", supportedEfforts: ["low", "high"] },
      { id: "claude_code/opus", name: "Opus", provider: "claude_code", supportedEfforts: ["medium", "max"] },
      { id: "custom/demo", name: "Demo", provider: "custom" },
    ] as ModelOption[],
    draftKey: "key", workspaceRef: { checkoutId: "project-a" }, disabled: false,
  });
  const el = document.createElement("textarea");
  const host = document.createElement("div");
  document.body.append(el, host);
  el.value = state.text;
  el.addEventListener("input", () => { state.text = el.value; });
  const app = createApp(defineComponent({
    setup() {
      const { editorActions } = useChatPluginActions(() => state.workspaceRef);
      return () => h(ComposerActions, { ...state, actions: editorActions.value, textarea: () => el });
    },
  }));
  app.mount(host);
  cleanups.push(() => { app.unmount(); host.remove(); el.remove(); });
  await flush();
  const buttons = () => Array.from(host.querySelectorAll("button"));
  return { host, el, state, buttons };
}

beforeEach(() => {
  localStorage.clear();
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true, value(this: HTMLDialogElement) { this.open = true; },
  });
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Windows NT 10.0");
  mocks.invoke.mockReset();
  mocks.list.mockReset().mockResolvedValue([plugin]);
});
afterEach(() => {
  vi.useRealTimers();
  for (const cleanup of cleanups.splice(0)) cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("composer actions", () => {
  it("keeps reply navigation outside the editor and follows plugin enablement", async () => {
    vi.stubGlobal("CSS", { escape: (s: string) => s });
    const installed = {
      id: "test-navigation", name: "Test Navigation", enabled: true, scope: "app",
      composerActions: [{ id: "start", kind: "jumpToReply", label: "回到本次回复开头" }],
    };
    mocks.list.mockResolvedValue([installed, plugin]);
    const el = document.createElement("div");
    const host = document.createElement("div");
    el.innerHTML = '<div><div data-render-part-scope="history" data-render-part-kind="text" data-render-part-key="answer"></div></div>';
    document.body.append(el, host);
    Object.defineProperty(el, "clientHeight", { value: 500 });
    el.getBoundingClientRect = () => new DOMRect(0, 100, 600, 500);
    const reply = el.querySelector<HTMLElement>("[data-render-part-key]")!;
    reply.getBoundingClientRect = () => new DOMRect(0, 300 - el.scrollTop, 570, 900);
    const jump = vi.fn((top: number) => { el.scrollTop = top; });
    const app = createApp(defineComponent({
      setup() {
        const { replyAction, editorActions } = useChatPluginActions(() => ({ checkoutId: "a" }));
        return () => h("div", { "data-editor-count": editorActions.value.length }, [
          replyAction.value && h(ReplyJumpButton, {
            action: replyAction.value, scrollElement: el, partKey: "answer", onJump: jump,
          }),
        ]);
      },
    }));
    app.mount(host);
    cleanups.push(() => { app.unmount(); host.remove(); el.remove(); });
    await flush();
    const button = () => host.querySelector("button");
    expect(host.firstElementChild?.getAttribute("data-editor-count")).toBe("2");
    expect(button()).toBeNull();
    el.scrollTop = 600;
    el.dispatchEvent(new Event("scroll"));
    await flush();
    expect(button()?.title).toBe("回到本次回复开头");
    button()!.click();
    await flush();
    expect(jump).toHaveBeenCalledWith(184);
    expect(button()).toBeNull();
    el.scrollTop = 500;
    el.dispatchEvent(new Event("scroll"));
    await flush();
    expect(button()).not.toBeNull();
    mocks.list.mockResolvedValue([{ ...installed, enabled: false }, plugin]);
    await mocks.changed!();
    await flush();
    expect(button()).toBeNull();
    expect(host.firstElementChild?.getAttribute("data-editor-count")).toBe("2");
    expect(mocks.invoke).not.toHaveBeenCalled();
  });

  it("loads only enabled actions and follows plugin events", async () => {
    const { buttons } = await mount();
    expect(buttons().map(b => b.getAttribute("aria-label"))).toEqual(["语音输入", "优化提示词", "chat.rewrite.settings"]);
    mocks.list.mockResolvedValue([{ ...plugin, enabled: false }]);
    await mocks.changed!();
    await flush();
    expect(buttons()).toHaveLength(0);
    expect(mocks.invoke).not.toHaveBeenCalled();
  });

  it("targets the existing input and preserves its caret before calling Windows", async () => {
    const { el, buttons } = await mount();
    el.setSelectionRange(2, 2);
    mocks.invoke.mockImplementationOnce(async () => {
      expect(document.activeElement).toBe(el);
      expect(el.selectionStart).toBe(2);
    });
    buttons()[0]!.click();
    expect(mocks.invoke).toHaveBeenCalledWith("composer_voice_typing");
  });

  it("sends only the selected text, preserves surrounding content and supports undo", async () => {
    const { el, state, buttons } = await mount();
    el.setSelectionRange(6, 8);
    mocks.invoke.mockResolvedValue("中文示例");
    buttons()[1]!.click();
    await flush();
    expect(mocks.invoke).toHaveBeenCalledWith("composer_rewrite", {
      workspaceRef: state.workspaceRef, model: state.model, scope: "app",
      pluginId: "test-editor", actionId: "polish", text: "中文",
      options: { effort: "high", guidance: "", replaceInstruction: false },
    });
    expect(state.text).toBe("hello 中文示例 @file");
    buttons()[0]!.click();
    await flush();
    expect(state.text).toBe("hello 中文 @file");
    expect([el.selectionStart, el.selectionEnd]).toEqual([6, 8]);
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
  });

  it.each(["session", "workspace", "draft", "typing", "model", "effort", "cancel", "plugin"])(
    "discards late responses after a change to %s", async change => {
      const { state, el, buttons } = await mount();
      let resolve!: (s: string) => void;
      mocks.invoke.mockImplementation(() => new Promise<string>(r => { resolve = r; }));
      buttons()[1]!.click();
      await flush();
      expect(mocks.invoke).toHaveBeenCalledWith("composer_rewrite", expect.objectContaining({ text: state.text }));
      if (change === "session") state.sessionId = "other";
      if (change === "workspace") state.workspaceRef.checkoutId = "project-b";
      if (change === "draft") state.draftKey = "new";
      if (change === "typing") el.value = state.text = "updated";
      if (change === "model") state.model = "openai/other";
      if (change === "effort") state.effort = "low";
      if (change === "cancel") buttons()[1]!.click();
      if (change === "plugin") await mocks.changed!();
      await flush();
      resolve("stale");
      await flush();
      expect(el.value).toBe(change === "typing" ? "updated" : "hello 中文 @file");
    });

  it("previews and tries the same selection and settings, then applies once with undo", async () => {
    vi.useFakeTimers();
    const { el, buttons, state } = await mount();
    el.setSelectionRange(6, 8);
    buttons()[2]!.click();
    await flush();
    const dialog = document.querySelector("dialog")!;
    const [model, effort, mode] = dialog.querySelectorAll("select");
    const button = (key: string) => Array.from(dialog.querySelectorAll("button"))
      .find(b => b.textContent === "chat.rewrite." + key)!;
    expect(Array.from(model!.options, o => o.value)).toEqual(["", "openai/gpt-5.4", "claude_code/opus"]);
    expect(Array.from(effort!.options, o => o.value)).toEqual(["", "low", "high"]);
    model!.value = "claude_code/opus";
    model!.dispatchEvent(new Event("change"));
    await flush();
    expect(Array.from(effort!.options, o => o.value)).toEqual(["", "medium", "max"]);
    effort!.value = "max";
    effort!.dispatchEvent(new Event("change"));
    mode!.selectedIndex = 1;
    mode!.dispatchEvent(new Event("change"));
    await flush();
    expect(button("trial").disabled).toBe(true);
    const guidance = dialog.querySelector("textarea")!;
    guidance.value = "仅纠正错别字";
    guidance.dispatchEvent(new Event("input"));
    const expected = {
      workspaceRef: state.workspaceRef, scope: "app", pluginId: "test-editor", actionId: "polish",
      model: "claude_code/opus", text: "中文",
      options: { guidance: guidance.value, effort: "max", replaceInstruction: true },
    };
    mocks.invoke.mockResolvedValueOnce({
      system: "Edit only", user: JSON.stringify({ editing_instruction: guidance.value, draft: "中文" }),
    }).mockResolvedValue("中文示例");
    await flush();
    await vi.advanceTimersByTimeAsync(210);
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledWith("composer_rewrite_preview", expected);
    expect(dialog.querySelector("details")!.textContent).toContain("Edit only");
    expect(dialog.textContent).not.toContain("@file");
    button("trial").click();
    await flush();
    expect(mocks.invoke).toHaveBeenCalledWith("composer_rewrite", expected);
    expect(el.value).toBe("hello 中文 @file");
    expect(dialog.querySelector(".result")?.textContent).toBe("中文示例");
    button("apply").click();
    await flush();
    expect(el.value).toBe("hello 中文示例 @file");
    expect(state.model).toBe("openai/gpt-5.4");
    expect(state.effort).toBe("high");
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    buttons()[0]!.click();
    await flush();
    expect(el.value).toBe("hello 中文 @file");
    expect(JSON.stringify(localStorage)).not.toContain("中文");
    const other = await mount();
    other.state.model = "custom/demo";
    await flush();
    other.buttons()[1]!.click();
    expect(mocks.invoke).toHaveBeenLastCalledWith("composer_rewrite", { ...expected, text: other.el.value });
    await flush();
    other.state.models = other.state.models.filter(m => m.id !== "claude_code/opus");
    await flush();
    expect(other.host.querySelector<HTMLButtonElement>('[aria-label="优化提示词"]')!.disabled).toBe(true);
  });

  it("ignores superseded previews, clears trial results after edits and discards unsaved settings", async () => {
    vi.useFakeTimers();
    const { el, buttons } = await mount();
    let finish!: (preview: unknown) => void;
    mocks.invoke.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
      .mockResolvedValueOnce({ system: "system", user: '{"editing_instruction":"updated"}' })
      .mockResolvedValueOnce("test result");
    buttons()[2]!.click();
    await flush();
    await vi.advanceTimersByTimeAsync(220);
    const dialog = document.querySelector("dialog")!;
    const guidance = dialog.querySelector("textarea")!;
    guidance.value = "updated";
    guidance.dispatchEvent(new Event("input"));
    await flush();
    await vi.advanceTimersByTimeAsync(220);
    finish({ system: "system", user: '{"editing_instruction":"outdated"}' });
    await flush();
    expect(dialog.querySelector("mark")?.textContent).toBe("updated");
    const button = (key: string) => Array.from(dialog.querySelectorAll("button")).find(b => b.textContent === key)!;
    button("chat.rewrite.trial").click();
    await flush();
    expect(dialog.querySelector(".result")?.textContent).toBe("test result");
    button("chat.rewrite.reset").click();
    await flush();
    expect(dialog.querySelector(".result")).toBeNull();
    expect(guidance.value).toBe("");
    expect(button("chat.rewrite.trial").disabled).toBe(true);
    button("common.cancel").click();
    await flush();
    expect(document.querySelector("dialog")).toBeNull();
    expect(el.value).toBe("hello 中文 @file");
    expect(localStorage.length).toBe(0);
  });

  it("isolates project rules and lets users configure with an empty draft", async () => {
    mocks.list.mockResolvedValue([{ ...plugin, scope: "project" }]);
    const { state, el, buttons } = await mount();
    state.text = el.value = "";
    await flush();
    expect(buttons()[1]!.disabled).toBe(true);
    buttons()[2]!.click();
    await flush();
    const dialog = document.querySelector("dialog")!;
    const guidance = dialog.querySelector("textarea")!;
    guidance.value = "项目 A";
    guidance.dispatchEvent(new Event("input"));
    await flush();
    Array.from(dialog.querySelectorAll("button")).find(b => b.textContent === "common.save")!.click();
    await flush();
    expect(mocks.invoke).not.toHaveBeenCalled();
    state.workspaceRef.checkoutId = "project-b";
    state.text = el.value = "new draft";
    await flush();
    mocks.invoke.mockResolvedValueOnce("new");
    buttons()[1]!.click();
    expect(mocks.invoke).toHaveBeenCalledWith("composer_rewrite", expect.objectContaining({
      options: { guidance: "", effort: "high", replaceInstruction: false },
    }));
  });

  it("never clears the draft on failure or empty output", async () => {
    const { el, buttons, host } = await mount();
    mocks.invoke.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce("  ");
    for (let i = 0; i < 2; ++i) {
      buttons()[1]!.click();
      await flush();
      expect(el.value).toBe("hello 中文 @file");
      expect(host.querySelector("[role=status]")?.textContent).toContain("failed");
    }
  });
});
