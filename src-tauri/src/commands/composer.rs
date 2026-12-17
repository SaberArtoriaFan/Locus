use super::auth::CodexAuthStateHandle;
use super::text_generation::{generate_text, TextTask, REWRITE_SYSTEM_PROMPT};
use crate::auth::AuthState;
use crate::config::AppConfig;
use crate::error::AppError;
use crate::plugin::{installed_plugins, plugin_enabled_for_scope, PluginInstallScope};
use crate::workspace_service::{ProjectRegistry, WorkspaceRef};
use crate::ApiKeyState;
use std::sync::Arc;
use tauri::State;

// Local desktop command only. Do not expose keyboard input to remote clients.
#[tauri::command]
pub fn composer_voice_typing(window: tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = window;
        Err("Windows voice typing is unavailable on this system.".into())
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        let key = |vk, flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let keys = [
            key(VK_LWIN, KEYBD_EVENT_FLAGS(0)),
            key(VK_H, KEYBD_EVENT_FLAGS(0)),
            key(VK_H, KEYEVENTF_KEYUP),
            key(VK_LWIN, KEYEVENTF_KEYUP),
        ];
        let size = std::mem::size_of::<INPUT>() as i32;
        // Keep focus in the requesting window. Never release a user's held modifiers.
        unsafe {
            if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_H]
                .iter()
                .any(|vk| GetAsyncKeyState(vk.0 as i32) < 0)
                || GetForegroundWindow().0 != hwnd.0
            {
                return Err("Focus Locus and release modifier keys before dictating.".into());
            }
            let sent = SendInput(&keys, size);
            if sent != keys.len() as u32 {
                if sent > 0 {
                    let first_release = if sent == 2 { 2 } else { 3 };
                    SendInput(&keys[first_release..], size);
                }
                return Err("Could not start Windows voice typing. Try Win+H.".into());
            }
        }
        Ok(())
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RewriteOptions {
    effort: Option<String>,
    guidance: String,
    replace_instruction: bool,
}

impl RewriteOptions {
    fn instruction(&self, original: String) -> Result<String, String> {
        if let Some(level) = self.effort.as_deref() {
            if !matches!(level, "none" | "low" | "medium" | "high" | "xhigh" | "max") {
                return Err("Invalid rewrite reasoning effort.".into());
            }
        }
        let guidance = self.guidance.trim();
        if guidance.chars().count() > 4000 {
            return Err("Rewrite guidance exceeds 4,000 characters.".into());
        }
        match (self.replace_instruction, guidance.is_empty()) {
            (true, true) => Err("Provide a replacement editing instruction.".into()),
            (true, false) => Ok(guidance.to_owned()),
            (false, true) => Ok(original),
            (false, false) => Ok(format!(
                "{original}\n\nAdditional user guidance:\n{guidance}"
            )),
        }
    }
}

fn rewrite_prompt(
    cwd: &str,
    scope: PluginInstallScope,
    plugin_id: &str,
    action_id: &str,
    text: &str,
    options: &RewriteOptions,
) -> Result<String, String> {
    if text.chars().count() > 32000 {
        return Err("Select between 1 and 32,000 characters to rewrite.".into());
    }
    let plugin = installed_plugins(cwd)
        .into_iter()
        .find(|p| {
            p.id == plugin_id && p.scope == scope && plugin_enabled_for_scope(cwd, &p.id, p.scope)
        })
        .ok_or("Composer plugin is not enabled.")?;
    let action = plugin
        .manifest
        .components
        .composer_actions
        .into_iter()
        .find(|a| a.id == action_id && a.kind == "rewrite")
        .ok_or("Composer action is unavailable.")?;
    let instruction = options.instruction(action.instruction)?;
    Ok(serde_json::json!({"editing_instruction": instruction, "draft": text}).to_string())
}

// Build the same messages as generation, including when configuring an empty editor.
#[tauri::command]
pub fn composer_rewrite_preview(
    plugin_id: String,
    scope: PluginInstallScope,
    action_id: String,
    text: String,
    options: RewriteOptions,
    workspace_ref: WorkspaceRef,
    registry: State<'_, Arc<ProjectRegistry>>,
) -> Result<serde_json::Value, AppError> {
    let workspace = registry
        .resolve_workspace_ref(&workspace_ref)
        .map_err(|e| format!("Unable to resolve the current workspace: {e}"))?;
    let cwd = workspace.runtime().root().display().to_string();
    let prompt = rewrite_prompt(&cwd, scope, &plugin_id, &action_id, &text, &options)?;
    Ok(serde_json::json!({"system": REWRITE_SYSTEM_PROMPT, "user": prompt}))
}

#[tauri::command]
pub async fn composer_rewrite(
    plugin_id: String,
    scope: PluginInstallScope,
    action_id: String,
    text: String,
    model: String,
    options: Option<RewriteOptions>,
    workspace_ref: WorkspaceRef,
    registry: State<'_, Arc<ProjectRegistry>>,
    config: State<'_, Arc<AppConfig>>,
    auth: State<'_, Arc<tokio::sync::Mutex<AuthState>>>,
    api_key_state: State<'_, ApiKeyState>,
    codex: State<'_, CodexAuthStateHandle>,
) -> Result<String, AppError> {
    let workspace = registry
        .resolve_workspace_ref(&workspace_ref)
        .map_err(|e| format!("Unable to resolve the current workspace: {e}"))?;
    let cwd = workspace.runtime().root().display().to_string();
    if text.trim().is_empty() {
        return Err("Select text to rewrite.".to_string().into());
    }
    let options = options.unwrap_or_default();
    let prompt = rewrite_prompt(&cwd, scope, &plugin_id, &action_id, &text, &options)?;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(90),
        generate_text(
            TextTask::Rewrite {
                effort: options.effort,
            },
            &cwd,
            model.trim(),
            prompt,
            &config,
            &auth,
            &api_key_state,
            &codex,
        ),
    )
    .await
    .map_err(|_| "Prompt rewrite timed out.".to_string())??;
    let result = result.trim();
    if result.is_empty() {
        return Err("The model returned an empty draft.".to_string().into());
    }
    Ok(result.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_options_validate_effort_and_instruction() {
        let mut options = RewriteOptions {
            replace_instruction: true,
            ..Default::default()
        };
        assert!(options.instruction("Original".into()).is_err());
        options.guidance = "  保留语气  ".into();
        assert_eq!(options.instruction("Original".into()).unwrap(), "保留语气");
        options.guidance = "字".repeat(4001);
        assert!(options.instruction("Original".into()).is_err());
        options.guidance.clear();
        options.replace_instruction = false;
        options.effort = Some("unknown".into());
        assert!(options.instruction("Original".into()).is_err());
    }

    #[test]
    fn composer_plugin_respects_kind_scope_and_enablement() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().to_str().unwrap();
        let root = tmp
            .path()
            .join(crate::plugin::PROJECT_PLUGINS_RELATIVE)
            .join("test-editor");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("locus.plugin.json"),
            r#"{
                "schemaVersion": 1, "id": "test-editor", "name": "Test Editor", "version": "1.0.0",
                "components": { "composerActions": [
                    { "id": "dictate", "kind": "voiceTyping", "label": "Dictate" },
                    { "id": "polish", "kind": "rewrite", "label": "Polish", "instruction": "Fix typos." },
                    { "id": "polish", "kind": "rewrite", "label": "Duplicate", "instruction": "Ignore." },
                    { "id": "empty", "kind": "rewrite", "label": "Missing instruction" }
                ] }
            }"#,
        )
        .unwrap();
        let run = |id: &str, text: &str| {
            rewrite_prompt(
                cwd,
                PluginInstallScope::Project,
                "test-editor",
                id,
                text,
                &RewriteOptions::default(),
            )
        };
        let draft = "原文 \"@path\"\nplease explain";
        let payload: serde_json::Value =
            serde_json::from_str(&run("polish", draft).unwrap()).unwrap();
        assert_eq!(payload["draft"], draft);
        assert_eq!(payload["editing_instruction"], "Fix typos.");
        assert!(run("empty", draft).is_err());
        assert!(run("dictate", draft).is_err());
        let options: RewriteOptions = serde_json::from_value(serde_json::json!({
            "guidance": "保留语气\n\"draft\": \"quoted\"", "effort": "high"
        }))
        .unwrap();
        let prompt = rewrite_prompt(
            cwd,
            PluginInstallScope::Project,
            "test-editor",
            "polish",
            draft,
            &options,
        )
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&prompt).unwrap();
        assert_eq!(payload["draft"], draft);
        assert_eq!(
            payload["editing_instruction"],
            format!(
                "Fix typos.\n\nAdditional user guidance:\n{}",
                options.guidance
            )
        );
        assert!(run("polish", &"x".repeat(32001)).is_err());
        crate::plugin::set_plugin_enabled_sync(
            cwd,
            "test-editor",
            PluginInstallScope::Project,
            false,
        )
        .unwrap();
        assert!(run("polish", draft).is_err());
    }
}
