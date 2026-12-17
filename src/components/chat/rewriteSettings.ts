import { onBeforeUnmount, ref } from "vue";
import { isEffortLevel } from "../../stores/newSessionSelection";
import type { EffortLevel, ModelOption } from "../../types";
import type { WorkspaceRef } from "../../services/project";
import type { ChatPluginAction } from "./useChatPluginActions";

export interface RewriteSettings {
  model: string;
  effort: EffortLevel | "";
  guidance: string;
  replaceInstruction: boolean;
}

export interface RewriteContext {
  workspaceRef: WorkspaceRef;
  model: string;
  models: ModelOption[];
  effort: EffortLevel;
  effortLevels: EffortLevel[];
}

export function defaults(): RewriteSettings {
  return { model: "", effort: "", guidance: "", replaceInstruction: false };
}

// Personal guidance and provider routing stay local to the desktop profile.
// A project with a matching plugin id must not inherit another project's rules.
const prefix = "locus.composer.rewrite.v1.";
const revision = ref(0);

function storageKey(action: ChatPluginAction, workspace: WorkspaceRef) {
  return prefix + JSON.stringify([action.key, action.scope === "app" ? null : workspace.checkoutId]);
}

export function useRewriteSettings() {
  function refresh(event: StorageEvent) {
    if (!event.key || event.key.startsWith(prefix)) revision.value++;
  }
  window.addEventListener("storage", refresh);
  onBeforeUnmount(() => window.removeEventListener("storage", refresh));

  function read(action: ChatPluginAction, workspace: WorkspaceRef): RewriteSettings {
    void revision.value;
    try {
      const raw = localStorage.getItem(storageKey(action, workspace));
      if (!raw) return defaults();
      const value = JSON.parse(raw);
      return {
        model: typeof value.model === "string" ? value.model : "",
        effort: isEffortLevel(value.effort) ? value.effort : "",
        guidance: typeof value.guidance === "string" ? value.guidance : "",
        replaceInstruction: value.replaceInstruction === true,
      };
    } catch {
      return defaults();
    }
  }
  return { read };
}

export function saveRewriteSettings(action: ChatPluginAction, workspace: WorkspaceRef, value: RewriteSettings) {
  const key = storageKey(action, workspace);
  if (!value.model && !value.effort && !value.guidance && !value.replaceInstruction) localStorage.removeItem(key);
  else localStorage.setItem(key, JSON.stringify(value));
  revision.value++;
}

export function supportsRewrite(model: ModelOption) {
  return model.provider !== "custom" && model.provider !== "mock"
    && /^(openai\/|openrouter\/|claude_code\/|locus-server\/|[^/]+$)/.test(model.id);
}

export function resolveRewrite(ctx: RewriteContext, settings: RewriteSettings) {
  const model = settings.model || ctx.model;
  const selected = ctx.models.find(m => m.id === model && supportsRewrite(m));
  // Ultra and Persistent are agent execution presets, not single-call efforts.
  const levels: EffortLevel[] = (model === ctx.model ? ctx.effortLevels : selected?.supportedEfforts ?? [])
    .filter(level => level !== "ultra" && level !== "persistent");
  const automatic = settings.model ? selected?.defaultEffort : ctx.effort;
  const autoEffort = automatic && levels.includes(automatic) ? automatic : null;
  const effort = settings.effort || autoEffort;
  return {
    model, levels, autoEffort, available: !!selected, validEffort: !effort || levels.includes(effort),
    options: { effort, guidance: settings.guidance.trim(), replaceInstruction: settings.replaceInstruction },
  };
}

export function rewriteArgs(ctx: RewriteContext, action: ChatPluginAction, settings: RewriteSettings, text: string) {
  const { model, options } = resolveRewrite(ctx, settings);
  return {
    workspaceRef: ctx.workspaceRef, model, options, scope: action.scope,
    pluginId: action.pluginId, actionId: action.id, text,
  };
}
