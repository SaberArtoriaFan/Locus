//! A bound local provider can request one bounded project lookup per tool call.
//! The model sees only the final tools/call result, never the handshake or snippets.
use super::{AgentInstance, AppHandle};
use crate::knowledge_store::{KnowledgeInjectMode, KnowledgeStorageSource, KnowledgeType};
use crate::mcp::manager as mcp;
use serde_json::{json, Value};

fn grant(id: &str) -> Option<(String, usize)> {
    let path = crate::commands::persistent_config_dir()
        .ok()?
        .join("plugin-settings")
        .join(format!("{id}.json"));
    let settings: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let mode = settings.get("knowledgeMode")?.as_str()?;
    if !matches!(mode, "auto" | "ask") {
        return None;
    }
    Some((
        mode.to_owned(),
        settings.get("knowledgeChars")?.as_u64()?.clamp(100, 2000) as usize,
    ))
}

impl AgentInstance {
    pub(super) async fn call_plugin_tool(
        &self,
        app: &AppHandle,
        wire: &str,
        args: Value,
        cancel: tokio::sync::watch::Receiver<bool>,
    ) -> Result<mcp::McpCallOutcome, String> {
        let context = mcp::context_provider(wire)
            .await
            .and_then(|id| grant(&id).map(|g| (id, g)));
        let Some((id, (mode, budget))) = context else {
            return mcp::call_tool(wire, args, Some(cancel)).await;
        };
        if self.execution_context.is_none()
            || self
                .tool_environment_unavailable_reason("knowledge_query")
                .is_some()
            || !self.allowed_tool_set().await.contains("knowledge_query")
        {
            return mcp::call_tool(wire, args, Some(cancel)).await;
        }
        let result = mcp::call_tool_raw(
            wire,
            args.clone(),
            Some(cancel.clone()),
            Some((&id, json!({"mode":mode}))),
        )
        .await?;
        let Some(query) = result
            .pointer("/_meta/locus~1query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|q| {
                !q.is_empty() && q.chars().count() <= 80 && !q.chars().any(char::is_control)
            })
        else {
            return mcp::render_tool_call_result(&result);
        };
        // The provider has deferred completion. Only this single follow-up is permitted.
        let mut excerpts = String::new();
        if let Some(state) = self
            .execution_context
            .as_ref()
            .and_then(|ctx| ctx.workspace.knowledge_index(app).ok())
        {
            let types = [KnowledgeType::Design, KnowledgeType::Reference];
            let lookup = crate::knowledge_index::query_documents(
                &self.working_dir,
                None,
                Some(query),
                None,
                Some(&types),
                None,
                3,
                false,
                state,
            );
            if let Ok(Ok(hits)) =
                tokio::time::timeout(std::time::Duration::from_secs(3), lookup).await
            {
                for hit in hits {
                    if !matches!(hit.storage_source, KnowledgeStorageSource::Project)
                        || !types.contains(&hit.doc_type)
                        || matches!(
                            hit.inject_mode,
                            KnowledgeInjectMode::None | KnowledgeInjectMode::Path
                        )
                        || hit.snippet.trim().is_empty()
                    {
                        continue;
                    }
                    let part = format!("{}\n{}\n", hit.title, hit.snippet);
                    excerpts.extend(
                        part.chars()
                            .take(budget.saturating_sub(excerpts.chars().count())),
                    );
                }
            }
        }
        if self.is_cancel_requested()
            || grant(&id) != Some((mode.clone(), budget))
            || mcp::context_provider(wire).await.as_deref() != Some(&id)
        {
            return Err("Plugin context request cancelled".into());
        }
        let meta = json!({"mode": mode, "excerpts": excerpts, "query": query});
        let result = mcp::call_tool_raw(wire, args, Some(cancel), Some((&id, meta))).await?;
        mcp::render_tool_call_result(&result)
    }
}
