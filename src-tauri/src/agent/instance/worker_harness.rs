//! Only a bound, opted-in worker can participate. Never redirect arbitrary MCP
//! calls, reuse a provider's approval for another tool, or replay a submission.
use super::*;
use serde_json::{json, Value};

pub(super) const WIRE: &str = "mcp__workbuddy__delegate";
const PLUGIN: &str = "workbuddy-auto";

fn present(args: &Value, key: &str) -> bool {
    args.get(key)
        .is_some_and(|v| !v.is_null() && !matches!(v.as_str(), Some(s) if s.trim().is_empty()))
}

pub(super) fn candidate(name: &str, args: &Value) -> bool {
    name == WIRE
        && !present(args, "action")
        && !present(args, "job")
        && crate::mcp::manager::resolve_wire_tool(name).is_some_and(|t| {
            t.server_id == "workbuddy"
                && t.tool_name == "delegate"
                && t.input_schema.pointer("/properties/executor").is_some()
        })
}

#[derive(Debug, PartialEq)]
pub(super) enum Route {
    Native(Value),
    Worker,
}

#[derive(Default)]
struct History {
    n: u32,
    passed: u32,
    avg_ms: i64,
}

// Use only completed observations, never task text or work products.
fn history(mode: &str) -> History {
    let read = || -> Option<History> {
        let path = crate::commands::persistent_config_dir()
            .ok()?
            .join("plugin-settings")
            .join("workbuddy-auto.usage.db");
        let db =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()?;
        db.busy_timeout(Duration::from_millis(40)).ok()?;
        db.query_row(
            "SELECT count(*),coalesce(sum(ok),0),coalesce(cast(avg(elapsed) as integer),0)
          FROM (SELECT ok,elapsed FROM workflows WHERE mode=?1 ORDER BY rowid DESC LIMIT 20)",
            [mode],
            |r| {
                Ok(History {
                    n: r.get(0)?,
                    passed: r.get(1)?,
                    avg_ms: r.get(2)?,
                })
            },
        )
        .ok()
    };
    read().unwrap_or_default()
}

fn decide(args: &Value, native: Option<&str>, stats: History) -> Result<Route, String> {
    let string = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let mode = string("mode");
    let task = string("task");
    let requested = string("executor");
    if !matches!(requested, "" | "auto" | "native" | "workbuddy")
        || task.is_empty()
        || task.chars().count() > 4000
        || !matches!(mode, "" | "code" | "test" | "review" | "pair")
    {
        return Err("Invalid worker request. Local operations require action.".into());
    }
    if !matches!(string("coupling"), "" | "live" | "independent") || args["cancel"] == true {
        return Err("Invalid worker routing parameters".into());
    }
    if string("coupling") == "live" && !matches!(requested, "auto" | "native") {
        return Err("Live work requires native delegation".into());
    }
    if requested == "" || requested == "workbuddy" {
        return Ok(Route::Worker);
    }
    let pinned = mode == "pair"
        || [
            "parent",
            "file",
            "sources",
            "knowledgeQuery",
            "target",
            "verify",
        ]
        .iter()
        .any(|k| present(args, k));
    let slow = stats.n >= 5
        && (u64::from(stats.passed) * 10 < u64::from(stats.n) * 7 || stats.avg_ms > 180_000);
    let coupled = string("coupling") == "live";
    let small = mode == "" && task.chars().count() < 200;
    let choose_native = requested == "native" || coupled || (!pinned && (small || slow));
    if !choose_native {
        return Ok(Route::Worker);
    }
    if pinned {
        return Err("Native routing cannot carry a WorkBuddy artifact, pair, verification or parent. Split the task.".into());
    }
    let agent = native.ok_or("No eligible read-only native agent. No task was sent.")?;
    Ok(Route::Native(json!({
        "subagent_type":agent, "description":format!("{} · {}",agent,if mode.is_empty(){"task"}else{mode}),
        "prompt":format!("Read-only {} assignment. Return evidence or the requested implementation as text. Do not edit files or delegate.\n{}",mode,task),
        "async":"notify"
    })))
}

impl AgentInstance {
    pub(super) async fn worker_route(&self, args: &Value) -> Result<Route, String> {
        if !self.multi_agent_enabled || self.subagent_tool_suppressed {
            return Err("Delegation unavailable at this depth or Multi-Agent is disabled.".into());
        }
        if crate::mcp::manager::context_provider(WIRE).await.as_deref() != Some(PLUGIN) {
            return Err("Worker plugin disabled or binding changed.".into());
        }
        if let Some(path) = args
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let canonical = |p: &str| {
                std::fs::canonicalize(p).map_err(|_| "Cannot verify worker workspace".to_string())
            };
            if canonical(path)? != canonical(&self.working_dir)? {
                return Err("Worker workspace differs from the current checkout.".into());
            }
        }
        let agents = self
            .registry
            .list_subagent_descriptions_for_project_type(self.workspace_project_type());
        let native = ["researcher", "explorer"]
            .into_iter()
            .find(|id| agents.iter().any(|(name, _)| name == *id));
        let stats = if args["executor"] == "auto" {
            history(args["mode"].as_str().unwrap_or("text"))
        } else {
            History::default()
        };
        decide(args, native, stats)
    }

    pub(super) async fn run_worker(
        &self,
        app: &AppHandle,
        mut args: Value,
        progress: crate::async_tasks::TaskProgressReporter,
    ) -> ExecutedToolResult {
        let fail = |output: String| {
            ExecutedToolResult::from_tool_result(ToolResult {
                output,
                is_error: true,
            })
        };
        let (depth, limit) = app
            .try_state::<Arc<crate::config::AppConfig>>()
            .map(|c| (c.subagent_max_depth(), c.subagent_max_concurrent()))
            .unwrap_or((
                crate::config::DEFAULT_SUBAGENT_MAX_DEPTH,
                crate::config::DEFAULT_SUBAGENT_MAX_CONCURRENT,
            ));
        if self.subagent_depth >= depth
            || !candidate(WIRE, &args)
            || crate::mcp::manager::context_provider(WIRE).await.as_deref() != Some(PLUGIN)
        {
            return fail("Worker is no longer eligible. Nothing submitted.".into());
        }
        let count = if args["mode"] == "pair" { 2 } else { 1 };
        let mut slots = Vec::new();
        for _ in 0..count {
            let Some(slot) = SubagentSlotGuard::try_acquire(&self.subagent_active, limit) else {
                return fail("Worker concurrency limit reached. Nothing submitted.".into());
            };
            slots.push(slot);
        }
        if self.is_cancel_requested() {
            return Self::interrupted_tool_result();
        }
        // One cancellable RPC owns every phase. The plugin must await the final
        // result and cannot return a background job as a successful delivery.
        args["background"] = json!(false);
        args["executor"] = json!("workbuddy");
        progress(format!(
            "WorkBuddy · {}",
            args["mode"].as_str().unwrap_or("text")
        ));
        match crate::mcp::manager::with_progress(
            "workbuddy",
            progress,
            self.call_plugin_tool(app, WIRE, args, self.cancel_waiter()),
        )
        .await
        {
            Ok(out) if out.text.starts_with("pending job=") => fail(format!(
                "Unexpected deferred result. Do not resubmit. {}",
                out.text
            )),
            Ok(out) => ExecutedToolResult::from_tool_result(ToolResult {
                output: out.text,
                is_error: false,
            }),
            Err(e) if e == crate::mcp::types::MCP_CALL_CANCELLED => Self::interrupted_tool_result(),
            Err(output) => fail(output),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_preserves_contracts_and_uses_history() {
        let mut a = json!({"task":"inspect","mode":"review","executor":"auto"});
        let route = |v: &Value, s| decide(v, Some("researcher"), s).unwrap();
        assert_eq!(route(&a, History::default()), Route::Worker);
        let poor = || History {
            n: 10,
            passed: 4,
            avg_ms: 120,
        };
        assert!(matches!(route(&a, poor()), Route::Native(_)));
        a["target"] = json!("a.js");
        assert_eq!(route(&a, poor()), Route::Worker);
        a["executor"] = json!("native");
        assert!(decide(&a, None, poor()).is_err());
    }
    #[test]
    fn auto_pins_private_context_and_acceptance_contracts() {
        for field in [
            "file",
            "parent",
            "sources",
            "target",
            "verify",
            "knowledgeQuery",
        ] {
            let mut a = json!({"task":"review","executor":"auto"});
            a[field] = json!("present");
            assert_eq!(decide(&a, None, History::default()), Ok(Route::Worker));
            a["coupling"] = json!("live");
            assert!(decide(&a, Some("researcher"), History::default()).is_err());
        }
        let a = json!({"task":"review","executor":"auto","mode":"review"});
        let history = |n| History {
            n,
            passed: n,
            avg_ms: 181_000,
        };
        assert_eq!(
            decide(&a, Some("researcher"), history(4)),
            Ok(Route::Worker)
        );
        assert!(matches!(
            decide(&a, Some("researcher"), history(5)),
            Ok(Route::Native(_))
        ));
    }
    #[test]
    fn live_work_never_silently_leaves_the_session() {
        let a = json!({"task":"check","mode":"review","executor":"auto","coupling":"live"});
        assert!(decide(&a, None, History::default()).is_err());
        let Route::Native(v) = decide(&a, Some("explorer"), History::default()).unwrap() else {
            panic!()
        };
        assert_eq!(v["async"], "notify");
        assert_eq!(v["subagent_type"], "explorer");
    }
}
