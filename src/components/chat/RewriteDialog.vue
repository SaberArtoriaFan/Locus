<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useWindowSurface } from "../../composables/useWindowSurface";
import { t } from "../../i18n";
import { ipcInvoke } from "../../services/ipc";
import BaseButton from "../ui/BaseButton.vue";
import type { ChatPluginAction } from "./useChatPluginActions";
import {
  defaults, resolveRewrite, rewriteArgs, saveRewriteSettings, supportsRewrite,
  type RewriteContext, type RewriteSettings,
} from "./rewriteSettings";

const props = defineProps<{
  action: ChatPluginAction;
  title: string;
  context: RewriteContext;
  initial: RewriteSettings;
  text: string;
  selection: boolean;
}>();
const emit = defineEmits<{ close: []; apply: [text: string] }>();
const { ownerDocument } = useWindowSurface();
const dialog = ref<HTMLDialogElement>();
const form = ref({ ...props.initial });
const target = computed(() => resolveRewrite(props.context, form.value));
const models = computed(() => props.context.models.filter(supportsRewrite));
const count = computed(() => Array.from(form.value.guidance).length);
const invalid = computed(() => {
  if (!target.value.available) return t("chat.composerAction.model", target.value.model);
  if (!target.value.validEffort) return t("chat.rewrite.invalidEffort");
  if (count.value > 4000 || (form.value.replaceInstruction && !form.value.guidance.trim())) {
    return t("chat.rewrite.invalidInstruction");
  }
  return "";
});
const tooLong = computed(() => Array.from(props.text).length > 32000);
const args = computed(() => rewriteArgs(props.context, props.action, form.value, props.text));
const preview = ref<{ system: string; user: string }>();
const instruction = computed(() => preview.value && JSON.parse(preview.value.user).editing_instruction);
const appended = computed(() => form.value.replaceInstruction ? "" : form.value.guidance.trim());
const instructionBox = ref<HTMLElement>();
watch(instruction, value => {
  const box = instructionBox.value;
  if (value && box) box.scrollTop = appended.value ? box.scrollHeight : 0;
}, { flush: "post" });
const error = ref("");
const result = ref("");
const running = ref(false);
const output = ref<HTMLElement>();

onMounted(() => dialog.value?.showModal());

watch(args, (request, _, onCleanup) => {
  preview.value = undefined;
  result.value = error.value = "";
  if (invalid.value || tooLong.value) return;
  let stale = false;
  const timer = setTimeout(async () => {
    try {
      const messages = await ipcInvoke<{ system: string; user: string }>("composer_rewrite_preview", request);
      if (!stale) preview.value = messages;
    } catch (e) {
      if (!stale) error.value = (e as Error).message || t("chat.rewrite.previewFailed");
    }
  }, 200);
  onCleanup(() => { stale = true; clearTimeout(timer); });
}, { immediate: true });

function changeModel() {
  if (!target.value.validEffort) form.value.effort = "";
}

async function trial() {
  const request = args.value;
  if (running.value || !preview.value || invalid.value || !props.text.trim()) return;
  running.value = true;
  error.value = result.value = "";
  try {
    const response = (await ipcInvoke<string>("composer_rewrite", request)).trim();
    if (request !== args.value) return;
    if (!response) error.value = t("chat.composerAction.failed");
    else {
      result.value = response;
      if (output.value) output.value.scrollTop = 0;
    }
  } catch (e) {
    if (request === args.value) error.value = [t("chat.composerAction.failed"), (e as Error).message].join(" ");
  } finally {
    running.value = false;
  }
}

function save(apply = false) {
  if (running.value || invalid.value) return;
  try {
    saveRewriteSettings(props.action, props.context.workspaceRef, form.value);
    if (apply) emit("apply", result.value);
    else emit("close");
  } catch {
    error.value = t("chat.rewrite.saveFailed");
  }
}
</script>

<template>
  <Teleport :to="ownerDocument.body">
    <dialog ref="dialog" class="rewrite-dialog" :aria-label="title" @cancel.prevent="emit('close')" @keydown.stop>
      <header>
        <strong>{{ title }}</strong>
        <span>{{ action.pluginName }} · {{ action.scope === 'app' ? t('chat.rewrite.app') : t('chat.rewrite.project') }}</span>
      </header>
      <div class="columns">
        <section class="controls">
          <label>{{ t('chat.rewrite.model') }}
            <select v-model="form.model" :disabled="running" @change="changeModel">
              <option value="">{{ t('chat.rewrite.follow', context.model) }}</option>
              <option v-if="form.model && !target.available" :value="form.model" disabled>{{ form.model }}</option>
              <option v-for="model in models" :key="model.id" :value="model.id">{{ model.name }} · {{ model.id }}</option>
            </select>
          </label>
          <label>{{ t('chat.rewrite.effort') }}
            <select v-model="form.effort" :disabled="running || (!target.levels.length && !form.effort)">
              <option value="">{{ target.autoEffort ? t(form.model ? 'chat.rewrite.default' : 'chat.rewrite.follow', target.autoEffort) : t('chat.rewrite.auto') }}</option>
              <option v-if="!target.validEffort" :value="form.effort" disabled>{{ form.effort }}</option>
              <option v-for="level in target.levels" :key="level" :value="level">{{ level }} · {{ t('thinking.level.' + level) }}</option>
            </select>
          </label>
          <label>{{ t('chat.rewrite.mode') }}
            <select v-model="form.replaceInstruction" :disabled="running">
              <option :value="false">{{ t('chat.rewrite.append') }}</option>
              <option :value="true">{{ t('chat.rewrite.replace') }}</option>
            </select>
          </label>
          <label>{{ t('chat.rewrite.guidance') }}
            <textarea v-model="form.guidance" rows="6" :disabled="running" :placeholder="t('chat.rewrite.example')" />
          </label>
          <div class="inline">
            <button class="link" type="button" :disabled="running || !!form.guidance.trim()" @click="form.guidance = t('chat.rewrite.example')">{{ t('chat.rewrite.useExample') }}</button>
            <span>{{ count }} / 4000</span>
          </div>
        </section>
        <section ref="output" class="preview">
          <template v-if="result">
            <strong>{{ t('chat.rewrite.result') }}</strong>
            <pre class="result">{{ result }}</pre>
          </template>
          <strong>{{ t(selection ? 'chat.rewrite.selection' : 'chat.rewrite.draft') }}</strong>
          <pre>{{ tooLong ? t('chat.composerAction.long') : text || t('chat.composerAction.empty') }}</pre>
          <strong>{{ t('chat.rewrite.instruction') }}</strong>
          <pre ref="instructionBox"><template v-if="instruction && appended && instruction.endsWith(appended)">{{ instruction.slice(0, -appended.length) }}<mark>{{ appended }}</mark></template><template v-else>{{ instruction || (invalid || error || tooLong ? '—' : '…') }}</template></pre>
          <details v-if="preview">
            <summary>{{ t('chat.rewrite.messages') }}</summary>
            <pre>system{{ '\n' + preview.system + '\n\nuser\n' + preview.user }}</pre>
          </details>
        </section>
      </div>
      <p v-if="invalid || error" role="alert">{{ invalid || error }}</p>
      <p v-else>{{ t('chat.rewrite.privacy', target.model) }}</p>
      <footer>
        <BaseButton :disabled="running" @click="form = defaults()">{{ t('chat.rewrite.reset') }}</BaseButton>
        <BaseButton class="cancel" @click="emit('close')">{{ t('common.cancel') }}</BaseButton>
        <BaseButton :disabled="running || !preview || !!invalid || !text.trim()" @click="trial">{{ t(running ? 'chat.rewrite.running' : 'chat.rewrite.trial') }}</BaseButton>
        <BaseButton :variant="result ? 'neutral' : 'primary'" :disabled="running || !!invalid" @click="save()">{{ t('common.save') }}</BaseButton>
        <BaseButton v-if="result" variant="primary" :disabled="running || !!invalid" @click="save(true)">{{ t('chat.rewrite.apply') }}</BaseButton>
      </footer>
    </dialog>
  </Teleport>
</template>

<style scoped>
.rewrite-dialog {
  width: min(830px, calc(100vw - 40px)); max-height: calc(100vh - 40px); margin: auto; padding: 0;
  border: 1px solid var(--border-color); border-radius: 10px; background: var(--panel-bg);
  color: var(--text-color); font: 13px/1.55 var(--font-ui); box-shadow: 0 16px 50px #0003;
}
.rewrite-dialog::backdrop { background: color-mix(in srgb, var(--bg-color) 60%, transparent); }
header, footer, .inline { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
header, footer { padding: 14px 18px; }
header { border-bottom: 1px solid var(--border-color); justify-content: space-between; }
header strong { font-size: 15px; }
.columns { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.15fr); }
section { padding: 16px 18px; min-width: 0; }
.controls, label { display: grid; gap: 6px; grid-template-columns: minmax(0, 1fr); }
.controls { gap: 12px; }
select, textarea, pre {
  min-width: 0; width: 100%; padding: 7px 9px; box-sizing: border-box; border-radius: 6px;
  background: var(--input-bg, var(--bg-color)); color: inherit; border: 1px solid var(--border-color); font: inherit;
}
textarea { resize: vertical; min-height: 86px; }
select:focus-visible, textarea:focus-visible { outline: 1px solid var(--accent-color); }
.inline { justify-content: space-between; margin-top: -8px; }
.link, summary { cursor: pointer; color: var(--accent-color); font-size: 12px; }
.link { border: none; background: transparent; padding: 0; }
.link:disabled { opacity: .45; cursor: default; }
.preview { border-left: 1px solid var(--border-color); overflow: auto; height: 0; min-height: 100%; box-sizing: border-box; }
pre { white-space: pre-wrap; overflow-wrap: anywhere; overflow: auto; max-height: 200px; margin: 6px 0 16px; user-select: text; }
pre.result { border-color: var(--accent-color); }
mark { background: var(--accent-soft); color: inherit; }
details pre { font: 12px/1.6 var(--font-mono, monospace); }
span, p { color: var(--text-secondary); font-size: 12px; }
p { margin: 0 18px 12px; overflow-wrap: anywhere; }
p[role=alert] { color: var(--status-danger-fg); }
footer { border-top: 1px solid var(--border-color); }
.cancel { margin-left: auto; }
@media (max-width: 680px) {
  .columns { grid-template-columns: minmax(0, 1fr); }
  .preview { border: 0; height: auto; min-height: 0; }
}
</style>
