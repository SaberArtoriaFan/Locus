<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { ipcInvoke } from "../services/ipc";
import { locale } from "../i18n";

type Values = Record<string, string | number | boolean>;
type Field = {
  key: string;
  label: string;
  hint?: string;
  type: "select" | "number" | "text" | "boolean";
  min?: number;
  max?: number;
  options?: { value: string; label: string }[];
  when?: { key: string; values: string[] };
};
type Settings = {
  groups: { title: string; fields: Field[] }[];
  values: Values;
  defaults: Values;
  stats?: string[];
  status?: string;
  probe?: boolean;
};
type Unavailable = {
  settingsUnavailable: true;
  pluginEnabled: boolean;
  serverEnabled: boolean;
  serverName: string;
};
const unavailable = ref<Unavailable>();
const props = defineProps<{ pluginId: string }>();
const zh = computed(() => locale.value === "zh");
const panel = ref<Settings>();
const values = ref<Values>({});
const busy = ref(false);
const error = ref("");
const notice = ref("");
const dirty = computed(() => JSON.stringify(values.value) !== JSON.stringify(panel.value?.values));

async function request(action: "get" | "save" | "probe") {
  if (busy.value) return;
  busy.value = true;
  error.value = notice.value = "";
  try {
    const data = await ipcInvoke<Settings | Unavailable | null>("plugin_settings", {
      pluginId: props.pluginId, action, values: action === "save" ? values.value : null,
    });
    unavailable.value = undefined;
    if (data && "settingsUnavailable" in data) {
      unavailable.value = data;
      return;
    }
    if (!data) {
      if (action !== "get") throw Error(zh.value ? "请检查 MCP 连接" : "Check MCP connection");
      return;
    }
    if (action !== "probe" || !dirty.value) values.value = { ...data.values };
    panel.value = data;
    notice.value = data.status || (action === "save" ? (zh.value ? "已保存" : "Saved") : "");
  } catch (e) {
    error.value = (e as Error)?.message || String(e);
  } finally {
    busy.value = false;
  }
}
onMounted(() => request("get"));
</script>

<template>
  <form v-if="panel || error || unavailable" class="plugin-preferences" @submit.prevent="request('save')">
    <div class="heading">
      <strong>{{ zh ? "插件设置" : "Plugin settings" }}</strong>
      <button v-if="panel?.probe" type="button" :disabled="busy" @click="request('probe')">
        {{ zh ? "测试连接" : "Test connection" }}
      </button>
      <button v-if="!panel" type="button" :disabled="busy" @click="request('get')">
        {{ zh ? "重试" : "Retry" }}
      </button>
    </div>
    <div v-if="unavailable" class="hint" role="status">
      <p v-if="!unavailable.pluginEnabled">
        {{ zh ? "此插件已停用。请先在本页启用插件。" : "This plugin is disabled. Enable it on this page." }}
      </p>
      <p v-if="!unavailable.serverEnabled">
        {{ zh ? `请前往「设置 → MCP 服务器」启用 ${unavailable.serverName}，然后重试。`
          : `Enable ${unavailable.serverName} in Settings → MCP Servers, then retry.` }}
      </p>
      <p v-else-if="unavailable.pluginEnabled">
        {{ zh ? `${unavailable.serverName} 尚未连接。请在「设置 → MCP 服务器」检查连接，然后重试。`
          : `${unavailable.serverName} is disconnected. Check Settings → MCP Servers, then retry.` }}
      </p>
    </div>
    <template v-if="panel">
      <div v-if="panel.stats?.length" class="stats">
        <span v-for="stat in panel.stats" :key="stat">{{ stat }}</span>
      </div>
      <fieldset v-for="group in panel.groups" :key="group.title" :disabled="busy">
        <legend>{{ group.title }}</legend>
        <div class="fields">
          <template v-for="field in group.fields" :key="field.key">
            <label v-if="!field.when || field.when.values.includes(String(values[field.when.key]))">
              <span>{{ field.label }}</span>
              <select v-if="field.type === 'select'" v-model="values[field.key]">
                <option v-for="item in field.options" :key="item.value" :value="item.value">{{ item.label }}</option>
              </select>
              <input v-else-if="field.type === 'boolean'" v-model="values[field.key]" type="checkbox" />
              <input v-else-if="field.type === 'number'" v-model.number="values[field.key]" type="number"
                required :min="field.min" :max="field.max" />
              <input v-else-if="field.type === 'text'" v-model.trim="values[field.key]" type="text"
                autocomplete="off" :maxlength="field.max || 128" :list="pluginId + field.key" />
              <datalist v-if="field.type === 'text' && field.options" :id="pluginId + field.key">
                <option v-for="item in field.options" :key="item.value" :value="item.value">{{ item.label }}</option>
              </datalist>
              <small v-if="field.hint">{{ field.hint }}</small>
            </label>
          </template>
        </div>
      </fieldset>
    </template>
    <div v-if="panel || error" class="actions">
      <span role="status" :class="{ error: !!error }">{{ error || notice || (dirty && panel ? (zh ? "尚未保存" : "Unsaved changes") : "") }}</span>
      <template v-if="panel">
        <button type="button" :disabled="busy" @click="values = { ...panel.defaults }; notice = error = ''">
          {{ zh ? "恢复默认" : "Defaults" }}
        </button>
        <button type="submit" class="primary" :disabled="busy || !dirty">{{ zh ? "保存设置" : "Save" }}</button>
      </template>
    </div>
  </form>
</template>

<style scoped>
.plugin-preferences { font-size:12px; color:var(--text-color); border-bottom:1px solid var(--border-color); padding-bottom:14px; }
.heading,.actions,.stats { display:flex; gap:8px; align-items:center; flex-wrap:wrap; }
.hint { color:var(--text-secondary); line-height:1.6; }
.hint p { margin:6px 0 0; }
.heading { justify-content:space-between; font-size:14px; }
.stats { margin:10px 0; color:var(--text-secondary); column-gap:16px; font-variant-numeric:tabular-nums; }
fieldset { min-width:0; padding:0; border:0; margin:16px 0; }
legend { font-weight:600; padding:0; margin-bottom:8px; }
.fields { display:grid; gap:12px 22px; grid-template-columns:repeat(auto-fit,minmax(min(315px,100%),1fr)); }
label { display:grid; grid-template-columns:minmax(0,1fr) 53%; align-items:center; gap:4px 8px; }
small { grid-column:1/-1; line-height:1.5; color:var(--text-secondary); font-size:11px; }
button,select,input { box-sizing:border-box; color:inherit; font:inherit; font-size:12px; background:var(--bg-color); border:1px solid var(--border-color); border-radius:6px; min-width:0; padding:5px 8px; }
button,select,input[type=checkbox] { cursor:pointer; }
input[type=checkbox] { justify-self:end; accent-color:var(--accent-color); width:16px; height:16px; }
button:hover:not(:disabled) { border-color:var(--accent-color); }
button:disabled { opacity:.55; cursor:default; }
.primary { background:var(--accent-color); color:white; }
.actions span { flex:1; min-width:120px; color:var(--text-secondary); overflow-wrap:anywhere; }
.actions .error { color:var(--error-color,#e35e65); }
</style>
