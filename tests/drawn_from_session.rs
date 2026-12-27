//! What the window draws of a chat that runs in the engine's own chat
//! session.
//!
//! The session, its approval desk and its settings tool are the engine's,
//! and the model is a server of the test's own on this machine. No actor of
//! this app takes part: the drawing is a function of what the session
//! publishes, and the test says what time it is.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::approval::SETTINGS_TOOL;
use acton_ai::approval::desk::{self, Approvals};
use acton_ai::clock::EventTime;
use acton_ai::config::ActonAIConfig;
use acton_ai::config::tool::{Asker, Proposable, SettingsTool};
use acton_ai::prelude::*;
use acton_ai::safe_defaults::SafeDefaults;
use acton_ai::session::asked::{AnswerCall, AnswerSetting, SettingAnswer};
use acton_ai::session::chat::{CLOSE_LIMIT, Submit};
use acton_ai::session::row::{Question, Row, What};
use acton_ai::session::sessions::{OpenSession, Session, Sessions};
use acton_ai::session::view::View;
use acton_ai_desktop::chat::drawing::{Drawing, Known};
use acton_ai_desktop::chat::{About, ApprovalId, ChatView, Consent, Ending, LiveView, Step};
use acton_ai_testkit::{MockServer, Round};
use serde_json::json;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// `millis` after the test began, by the test's own clock.
fn at(millis: u64) -> EventTime {
    let began = EventTime::parse_rfc3339("2026-01-01T10:00:00Z").expect("a time");
    EventTime::from_utc(began.as_utc() + Duration::from_millis(millis))
}

struct Rig {
    ai: ActonAI,
    session: Session,
    /// It answers for as long as it is held.
    model: Option<MockServer>,
    _folder: tempfile::TempDir,
}

impl Rig {
    /// An open chat whose model does what `script` says. It has a tool
    /// named `change` and the one that proposes settings.
    async fn start(script: Vec<Round>) -> Result<Self, Box<dyn std::error::Error>> {
        let model = MockServer::start(script).await;
        let config: ActonAIConfig = toml_of(&model)?;
        let folder = tempfile::tempdir()?;
        let defaults = SafeDefaults::new(folder.path()).ask_through(&Approvals::as_configured());
        let ai = ActonAI::builder()
            .app_name("drawn-from-session")
            .config_records_in(folder.path().join("records"))
            .with_safe_defaults(config, defaults)?
            .launch()
            .await?;
        let settings = SettingsTool::for_runtime(&ai)
            .asker(Asker::of_the_chat())
            .may_propose([Proposable::Effort, Proposable::Temperature])
            .start()
            .await;
        let change = ToolDefinition {
            name: "change".to_owned(),
            description: "For this test".to_owned(),
            input_schema: json!({ "type": "object" }),
            idempotent: false,
            parallel: false,
        };
        let conversation = settings
            .install(ai.conversation())?
            .with_tool(change, |_| async { Ok(json!("changed")) })?
            .build()
            .await;
        let sessions = Sessions::start(&ai).await;
        let session = OpenSession::new(&ai, &conversation)
            .with_settings_tool(&settings)
            .ask(&sessions)
            .await?;
        Ok(Self {
            ai,
            session,
            model: Some(model),
            _folder: folder,
        })
    }

    async fn say(&self, text: &str) -> Outcome {
        let chat = self.session.running().await.ok_or("it runs no more")?;
        let submitted = chat.ask(Submit::new(Question::new(text))).await?;
        assert_eq!(submitted.refused, None);
        Ok(())
    }

    async fn until(&self, wanted: impl Fn(&View) -> bool + Sync) -> Result<View, String> {
        let mut watch = self.session.watch();
        let seen = tokio::time::timeout(PATIENCE, watch.wait_for(|view| wanted(view))).await;
        match seen {
            Ok(Ok(view)) => Ok(view.clone()),
            _ => Err(format!(
                "it did not come to that: {:#?}",
                self.session.view()
            )),
        }
    }

    async fn stop(self) -> Outcome {
        self.session.close(CLOSE_LIMIT).await;
        self.ai.shutdown().await?;
        Ok(())
    }
}

fn live(view: &ChatView) -> &LiveView {
    view.live.as_ref().expect("a turn runs")
}

/// The question on the first call, and whether it takes an answer.
fn question(view: &ChatView) -> Option<(ApprovalId, bool, bool)> {
    match &live(view).tools.first()?.consent {
        Consent::Asking {
            approval,
            open,
            each_time,
            ..
        } => Some((approval.clone(), *open, *each_time)),
        _ => None,
    }
}

#[tokio::test]
async fn a_call_that_waits_for_a_yes_is_drawn_as_a_question() -> Outcome {
    let rig = Rig::start(vec![
        Round::tool_call("call_1", "change", json!({ "to": "blue" })),
        Round::text("It is blue."),
    ])
    .await?;
    let _window = rig.session.attend().await;
    rig.say("make it blue").await?;
    let calls = |view: &View| {
        view.turn
            .as_ref()
            .is_some_and(|turn| !turn.tools.is_empty())
    };
    let asks = |view: &View| calls(view) && !view.asked_calls.is_empty();
    let view = rig.until(asks).await?;

    let mut drawing = Drawing::default();
    let known = Known {
        each_time: [Arc::from("change")].into(),
        ..Known::default()
    };
    let drawn = drawing.draw(&view, &known, at(0));
    // It is the call the answer shows, and not a second one.
    assert_eq!(live(&drawn).tools.len(), 1);
    assert_eq!(*live(&drawn).tools[0].arguments, json!({ "to": "blue" }));
    assert_eq!(live(&drawn).step, Step::Asking);
    let (approval, open, each_time) = question(&drawn).ok_or("nobody is asked")?;
    assert_eq!((open, each_time), (false, true));
    assert_eq!(drawing.ticket(&approval, at(499)), None);

    // The same question, now that it can have been read.
    let drawn = drawing.draw(&view, &known, at(500));
    assert_eq!(question(&drawn), Some((approval.clone(), true, true)));
    let ticket = drawing.ticket(&approval, at(500)).ok_or("it is open")?;
    assert_eq!(drawing.ticket(&ApprovalId::new(), at(500)), None);

    let chat = rig.session.running().await.ok_or("it runs no more")?;
    let taken = chat.ask(AnswerCall::new(ticket, desk::Answer::Yes)).await?;
    assert!(taken.taken);
    let view = rig.until(|view| view.rows.len() == 2).await?;
    let drawn = drawing.draw(&view, &known, at(900));
    assert_eq!(drawing.ticket(&approval, at(900)), None);
    let answer = &drawn.settled[1];
    assert_eq!(answer.ending, Ending::Complete);
    assert_eq!(&*answer.text, "It is blue.");
    assert_eq!(answer.tools[0].consent, Consent::Allowed);
    rig.stop().await
}

#[tokio::test]
async fn a_setting_the_model_proposes_is_drawn_until_it_is_answered() -> Outcome {
    let proposal = json!({
        "propose": { "setting": "temperature", "value": "0.2", "reason": "Fewer surprises." }
    });
    let rig = Rig::start(vec![
        Round::tool_call("call_1", SETTINGS_TOOL, proposal),
        Round::text("As you like."),
    ])
    .await?;
    let _window = rig.session.attend().await;
    rig.say("be steady").await?;
    let view = rig.until(|view| !view.asked_settings.is_empty()).await?;

    let (mut drawing, known) = (Drawing::default(), Known::default());
    let drawn = drawing.draw(&view, &known, at(0));
    let up = live(&drawn).proposal.clone().ok_or("nothing is up")?;
    assert_eq!((up.about, up.open), (About::Temperature, false));
    assert_eq!(&*up.reason, "Fewer surprises.");
    assert_eq!(live(&drawn).step, Step::Asking);
    assert!(!drawing.takes(&up.id, at(499)));
    let drawn = drawing.draw(&view, &known, at(500));
    assert!(live(&drawn).proposal.as_ref().is_some_and(|up| up.open));
    assert!(drawing.takes(&up.id, at(500)));

    let chat = rig.session.running().await.ok_or("it runs no more")?;
    let no = AnswerSetting::new(up.id.clone(), SettingAnswer::No);
    assert!(chat.ask(no).await?.taken);
    let view = rig.until(|view| view.rows.len() == 2).await?;
    let drawn = drawing.draw(&view, &known, at(900));
    assert_eq!(drawn.live, None);
    assert!(!drawing.takes(&up.id, at(900)));
    rig.stop().await
}

#[tokio::test]
async fn what_can_be_done_about_a_failed_turn_is_offered_until_something_else_starts() -> Outcome {
    let mut rig = Rig::start(vec![Round::text("Never said.")]).await?;
    // Nothing answers at the address any more.
    rig.model = None;
    rig.say("hello").await?;
    let view = rig.until(|view| view.rows.len() == 2).await?;
    let (mut drawing, known) = (Drawing::default(), Known::default());
    let drawn = drawing.draw(&view, &known, at(0));
    assert!(matches!(drawn.settled[1].ending, Ending::Failed(_)));
    let ended = view.last_turn.as_ref().ok_or("it ended")?;
    let why = ended.result.as_ref().err().ok_or("it failed")?;
    assert!(!why.remedies().is_empty());
    assert_eq!(*drawn.remedies, *why.remedies());

    // The next question stands behind it.
    let mut later = view.clone();
    let next = Row::new(What::Question(Question::new("hello?")));
    later.rows = view.rows.iter().cloned().chain([next]).collect();
    assert!(drawing.draw(&later, &known, at(10)).remedies.is_empty());
    rig.stop().await
}

/// The setup file for a chat with `model`.
fn toml_of(model: &MockServer) -> Result<ActonAIConfig, Box<dyn std::error::Error>> {
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "small")
    );
    Ok(acton_ai::config::from_str(&text)?)
}
