// @vitest-environment jsdom
import { createPinia } from "pinia";
import { createApp } from "vue";
import { expect, it, vi } from "vitest";
import { openUrl } from "@tauri-apps/plugin-opener";
import AboutSettings from "../components/settings/AboutSettings.vue";
import fork from "../fork.json";
import { bootstrapLocale } from "../i18n";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("../services/tauriRuntime", () => ({ hasTauriWindowRuntime: () => true }));
vi.mock("../composables/useSettingsStore", () => ({ settingValue: () => undefined }));
vi.mock("../stores/appUpdate", () => ({
  useAppUpdateStore: () => ({
    currentVersion: "0.9.3",
    updateChannel: "stable",
    ensureCurrentVersion: vi.fn(),
  }),
}));

it.each(["zh", "en"])("credits upstream and opens both repositories in %s", async (language) => {
  bootstrapLocale(language);
  const app = createApp(AboutSettings).use(createPinia());
  const host = document.createElement("div");
  app.mount(host);
  try {
    await vi.waitFor(() => expect(host.textContent).toContain(
      language === "zh" ? "Fork 版本" : "Fork version",
    ));
    for (const text of ["v0.9.3", "FarLocus", "open@farlocus.com", "SaberArtoriaFan fork", fork.version]) {
      expect(host.textContent).toContain(text);
    }
    const links = Array.from(host.querySelectorAll("a"));
    expect(links.map((link) => link.href)).toEqual([
      "https://github.com/r1n7aro/Locus",
      "https://github.com/SaberArtoriaFan/Locus",
    ]);
    for (const link of links) {
      link.click();
      expect(openUrl).toHaveBeenLastCalledWith(link.href);
    }
  } finally {
    app.unmount();
  }
});
