//! What the window draws of a chat that runs in the engine's own chat
//! session.
//!
//! The session, its approval desk and its settings tool are the engine's,
//! and the model is a server of the test's own on this machine. No actor of
//! this app takes part: the drawing is a function of what the session
//! publishes, and the test says what time it is.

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
use acton_ai::session::note::Agents;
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
    approvals: Approvals,
    /// It answers for as long as it is held.
    model: Option<MockServer>,
    _folder: tempfile::TempDir,
}

impl Rig {
    /// An open chat whose model does what `script` says. It has a tool
    /// named `change` and the one that proposes settings.
    async fn start(script: Vec<Round>) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with(script, false).await
    }

    /// The same. With a `scout` the model can also hand work to an agent of
    /// that name, whose one tool is `edit`.
    async fn start_with(
        script: Vec<Round>,
        scout: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let model = MockServer::start(script).await;
        let config: ActonAIConfig = toml_of(&model)?;
        let folder = tempfile::tempdir()?;
        let approvals = Approvals::as_configured();
        let defaults = SafeDefaults::new(folder.path()).ask_through(&approvals);
        let ai = ActonAI::builder()
            .app_name("drawn-from-session")
            .config_records_in(folder.path().join("records"))
            .with_safe_defaults(config, defaults)?
            .with_tool(for_this_test("edit"), |_| async { Ok(json!("edited")) })
            .launch()
            .await?;
        let settings = SettingsTool::for_runtime(&ai)
            .asker(Asker::of_the_chat())
            .may_propose([Proposable::Effort, Proposable::Temperature])
            .start()
            .await;
        let mut conversation = settings
            .install(ai.conversation())?
            .with_tool(for_this_test("change"), |_| async { Ok(json!("changed")) })?;
        if scout {
            let config = AgentConfig::new("You are the scout.").with_name("scout");
            let agent = Agent::create(&ai, config.with_tools(&["edit"]))?;
            let agent = agent.start().await;
            let to_scout = Delegate::new("ask_scout", "Ask the scout.", &agent);
            conversation = conversation.with_delegate(to_scout)?;
        }
        let conversation = conversation.build().await;
        let sessions = Sessions::start(&ai).await;
        let session = OpenSession::new(&ai, &conversation)
            .with_settings_tool(&settings)
            .ask(&sessions)
            .await?;
        Ok(Self {
            ai,
            session,
            approvals,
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

fn for_this_test(name: &str) -> ToolDefinition {
    ToolDefinition {
        name: name.to_owned(),
        description: "For this test".to_owned(),
        input_schema: json!({ "type": "object" }),
        idempotent: false,
        parallel: false,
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
    rig.approvals.ask_each_time("change").await;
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
    let known = Known::default();
    let drawn = drawing.draw(&view, &known, at(0));
    // It is the call the answer shows, and not a second one.
    assert_eq!(live(&drawn).tools.len(), 1);
    assert_eq!(*live(&drawn).tools[0].arguments, json!({ "to": "blue" }));
    assert_eq!(live(&drawn).step, Step::Asking);
    let (approval, open, each_time) = question(&drawn).ok_or("nobody is asked")?;
    assert_eq!((open, each_time), (false, true));
    assert_eq!(drawing.ticket(&approval, at(499)), None);
    // Leaving now would stop the answer and leave the question open.
    let leaving = drawn.leaving.ok_or("something runs")?;
    assert!(leaving.turn.is_some());
    assert_eq!((leaving.calls.len(), leaving.questions), (0, 1));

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
    assert_eq!(drawn.leaving, None);
    let answer = &drawn.settled[1];
    assert_eq!(answer.ending, Ending::Complete);
    assert_eq!(&*answer.text, "It is blue.");
    assert_eq!(answer.tools[0].consent, Consent::Allowed);
    rig.stop().await
}

#[tokio::test]
async fn what_an_agent_asks_is_drawn_in_the_answer_it_works_for() -> Outcome {
    let script = vec![
        Round::tool_call("call_1", "ask_scout", json!({ "task": "Make it blue." })),
        Round::tool_call("call_2", "edit", json!({ "to": "blue" })),
        Round::text("I changed it."),
        Round::text("The scout is done."),
    ];
    let rig = Rig::start_with(script, true).await?;
    let _window = rig.session.attend().await;
    rig.say("send the scout").await?;
    // The chat's own model asks first, to hand the work on.
    let view = rig.until(|view| !view.asked_calls.is_empty()).await?;
    let chat = rig.session.running().await.ok_or("it runs no more")?;
    let handed_on = AnswerCall::new(view.asked_calls[0].ticket, desk::Answer::Yes);
    assert!(chat.ask(handed_on).await?.taken);
    let scouts = |view: &View| view.asked_calls.iter().any(|asked| asked.agent.is_some());
    let view = rig.until(scouts).await?;

    let (mut drawing, known) = (Drawing::default(), Known::default());
    drawing.draw(&view, &known, at(0));
    let drawn = drawing.draw(&view, &known, at(500));
    assert_eq!((live(&drawn).step, drawn.alone.len()), (Step::Asking, 0));
    assert_eq!(live(&drawn).for_agents.len(), 1);
    let call = &live(&drawn).for_agents[0];
    assert_eq!(
        (&*call.name, call.agent.as_deref()),
        ("edit", Some("scout"))
    );
    assert_eq!(*call.arguments, json!({ "to": "blue" }));
    let approval = call.asking().ok_or("nobody is asked")?;
    let ticket = drawing.ticket(approval, at(500)).ok_or("it is open")?;

    let taken = chat.ask(AnswerCall::new(ticket, desk::Answer::Yes)).await?;
    assert!(taken.taken);
    let view = rig.until(|view| view.rows.len() == 2).await?;
    let drawn = drawing.draw(&view, &known, at(900));
    let answer = &drawn.settled[1];
    assert_eq!(&*answer.text, "The scout is done.");
    assert_eq!(answer.for_agents.len(), 1);
    assert_eq!(answer.for_agents[0].consent, Consent::Allowed);
    // Its own call is the one that sent the agent.
    assert_eq!(&*answer.tools[0].name, "ask_scout");
    // This chat keeps no records, so nobody can add up what the agent used.
    let receipt = answer.receipt.as_ref().ok_or("it has a receipt")?;
    assert_eq!(receipt.agents, Agents::LeftOut);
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
    assert!(drawn.sent_nothing);

    // The next question stands behind it.
    let mut later = view.clone();
    let next = Row::new(What::Question(Question::new("hello?")));
    later.rows = view.rows.iter().cloned().chain([next]).collect();
    let drawn = drawing.draw(&later, &known, at(10));
    assert!(drawn.remedies.is_empty());
    assert!(!drawn.sent_nothing);
    rig.stop().await
}

#[tokio::test]
async fn a_turn_the_model_got_and_failed_at_is_not_said_to_have_sent_nothing() -> Outcome {
    let rig = Rig::start(vec![Round::refused(404, "no such model")]).await?;
    rig.say("hello").await?;
    let view = rig.until(|view| view.rows.len() == 2).await?;
    let drawn = Drawing::default().draw(&view, &Known::default(), at(0));
    assert!(matches!(drawn.settled[1].ending, Ending::Failed(_)));
    assert!(!drawn.sent_nothing);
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
