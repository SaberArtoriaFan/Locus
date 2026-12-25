//! One budget per user turn. The Codex wire alias only selects model behavior.
//! The runner owns the deadline, the ability to wait, and the normal stop path.
use super::*;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

const BUDGET: Duration = Duration::from_secs(24 * 3600);
const REMINDER_INTERVAL: Duration = Duration::from_secs(60);
pub(super) const SLEEP: &str = "persistent_sleep";
pub(super) const EXPIRED: &str =
    "Persistent mode reached its 24-hour limit. Send a new message to continue.";

pub(super) struct Turn {
    started: Instant,
    cutoff: DateTime<Utc>,
    last_reminder: Instant,
    codex: bool,
    pub instructions: String,
}

fn timestamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Turn {
    pub fn for_agent(agent: &AgentInstance, started: Instant) -> Result<Option<Self>, String> {
        if agent.effort.as_deref() != Some("persistent") {
            return Ok(None);
        }
        let codex = agent.codex_protocol_model();
        let supported = match (&agent.backend, codex) {
            (_, Some(model)) => crate::llm::codex_models::supports_persistent(model),
            (
                LlmBackend::Custom {
                    endpoint,
                    api_model,
                    api_format: crate::commands::ApiFormat::OpenaiResponses,
                    reasoning_param_format:
                        crate::commands::CustomReasoningParamFormat::OpenaiResponsesReasoningEffort,
                    ..
                },
                None,
            ) => responses::supports_persistent(endpoint, api_model),
            _ => false,
        };
        if !supported {
            return Err("Persistent mode is unavailable for this model or endpoint. Choose a supported reasoning effort.".into());
        }
        Ok(Some(Self::new(started, codex.is_some())))
    }

    fn new(started: Instant, codex: bool) -> Self {
        let now = Utc::now();
        let cutoff =
            now + chrono::Duration::from_std(BUDGET.saturating_sub(started.elapsed())).unwrap();
        let instructions = format!(
            "<persistent_mode>\nStart: {}. Deadline: {}. This is an upper bound, not a target.\n\
             Work through the user's requested stages without pausing for routine decisions. \
             Track unfinished requirements, verify the result, and use failures to revise your approach. \
             Incorporate new instructions and resume remaining in-scope work. Preserve approval, plan, \
             and delegation limits. Stop when complete, explicitly stopped, genuinely blocked, or out of time. \
             Report verified results and any remaining issues. Never expand the task to fill the budget.\n\
             For requested monitoring or a known external dependency, use persistent_sleep alone, \
             then check the condition. Avoid busy polling. Leave time to summarize before the deadline.\n\
             </persistent_mode>",
            timestamp(now), timestamp(cutoff),
        );
        Self {
            started,
            cutoff,
            last_reminder: started,
            codex,
            instructions,
        }
    }

    // Count suspend time on platforms whose monotonic clock pauses during sleep.
    fn remaining(&self) -> Duration {
        BUDGET
            .saturating_sub(self.started.elapsed())
            .min((self.cutoff - Utc::now()).to_std().unwrap_or_default())
    }

    pub fn check(&self) -> Result<(), String> {
        if self.remaining().is_zero() {
            Err(EXPIRED.into())
        } else {
            Ok(())
        }
    }

    pub async fn expiration(turn: Option<&Self>) {
        let Some(turn) = turn else {
            return std::future::pending().await;
        };
        loop {
            let remaining = turn.remaining();
            if remaining.is_zero() {
                return;
            }
            tokio::time::sleep(remaining.min(REMINDER_INTERVAL)).await;
        }
    }

    pub fn sleep_tool() -> Value {
        json!({"type":"function","function":{
            "name": SLEEP,
            "description":"Wait for an external condition. Call alone. Immediate user input wakes you early. Returns UTC time and remaining budget.",
            "parameters":{"type":"object","properties":{
                "seconds":{"type":"integer","minimum":1,"maximum":86400}
            },"required":["seconds"],"additionalProperties":false}
        }})
    }

    fn clock(&self) -> String {
        format!(
            "Current UTC time: {}. Persistent time remaining: {} seconds.",
            timestamp(Utc::now()),
            self.remaining().as_secs()
        )
    }

    // Keep the instructions/tools prefix stable. Save time samples with the
    // input history so reconnects replay the same values. Public Responses
    // supplies current_time_reminder itself via its hosted clock.
    pub fn remind(&mut self, store: &SessionStore, session: &str) -> Result<(), String> {
        if self.codex && self.last_reminder.elapsed() >= REMINDER_INTERVAL {
            let reminder = AgentInstance::wrap_system_reminder(&self.clock());
            store.add_message_with_images_asset_refs_signature_and_response(
                session,
                MessageRole::User,
                "",
                None,
                None,
                None,
                None,
                reminder.as_deref(),
                None,
            )?;
            self.last_reminder = Instant::now();
        }
        Ok(())
    }

    pub async fn sleep(
        &self,
        args: &Value,
        mut cancel: tokio::sync::watch::Receiver<bool>,
        wake: impl Fn() -> bool,
    ) -> ExecutedToolResult {
        let Some(seconds) = args["seconds"].as_u64().filter(|n| (1..=86400).contains(n)) else {
            return error("seconds must be an integer between 1 and 86400");
        };
        let start = Instant::now();
        let duration = Duration::from_secs(seconds);
        let reason = loop {
            if *cancel.borrow() {
                return AgentInstance::interrupted_tool_result();
            }
            if wake() {
                break "New input available";
            }
            let remaining = self.remaining();
            if remaining.is_zero() {
                return error(EXPIRED);
            }
            let delay = duration.saturating_sub(start.elapsed());
            if delay.is_zero() {
                break "Wait completed";
            }
            tokio::select! {
                _ = cancel.changed() => return AgentInstance::interrupted_tool_result(),
                _ = tokio::time::sleep(delay.min(remaining).min(Duration::from_millis(500))) => {}
            }
        };
        ExecutedToolResult::from_tool_result(ToolResult {
            output: format!("{reason}. {}", self.clock()),
            is_error: false,
        })
    }
}

pub(super) fn error(message: &str) -> ExecutedToolResult {
    ExecutedToolResult::from_tool_result(ToolResult {
        output: message.to_owned(),
        is_error: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_time_is_replayable_without_visible_user_messages() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path()).unwrap();
        let id = store
            .create_session("clock", None, None, "chat", None)
            .unwrap();
        let mut turn = Turn::new(Instant::now(), true);
        turn.last_reminder -= REMINDER_INTERVAL;
        turn.remind(&store, &id).unwrap();
        turn.remind(&store, &id).unwrap();
        let messages = store.get_messages_for_prompt(&id).unwrap();
        let prompt = compact::prepare_messages_for_llm(&messages);
        assert_eq!(prompt.len(), 1);
        assert!(prompt[0].content.contains("Persistent time remaining"));
        assert!(store.load_session(&id).unwrap().messages.is_empty());
        let mut hosted = Turn::new(Instant::now(), false);
        hosted.last_reminder -= REMINDER_INTERVAL;
        hosted.remind(&store, &id).unwrap();
        assert_eq!(store.get_messages_for_prompt(&id).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn persistent_deadline_counts_waits_and_does_not_renew() {
        let mut turn = Turn::new(Instant::now(), true);
        assert!(turn.instructions.contains("<persistent_mode>"));
        assert!(turn.remaining() <= BUDGET);
        turn.cutoff = Utc::now() - chrono::Duration::seconds(1);
        assert_eq!(turn.check().unwrap_err(), EXPIRED);
        let (_tx, rx) = tokio::sync::watch::channel(false);
        assert!(
            turn.sleep(&json!({"seconds": 100}), rx, || false)
                .await
                .is_error
        );
        Turn::expiration(Some(&turn)).await;
    }

    #[tokio::test]
    async fn persistent_wait_validates_input_and_wakes_on_steering_or_cancel() {
        let turn = Turn::new(Instant::now(), true);
        let (tx, rx) = tokio::sync::watch::channel(false);
        for seconds in [json!(0), json!(86401), json!(1.5), json!("10")] {
            assert!(
                turn.sleep(&json!({"seconds": seconds}), rx.clone(), || false)
                    .await
                    .is_error
            );
        }
        let args = json!({"seconds": 86400});
        let wake = turn.sleep(&args, rx.clone(), || true).await;
        assert!(!wake.is_error && wake.output.contains("New input"));
        let (result, _) = tokio::join!(turn.sleep(&args, rx, || false), async {
            tokio::task::yield_now().await;
            tx.send(true).unwrap();
        });
        assert_eq!(result.outcome, ToolRunOutcome::Interrupted);
    }
}
