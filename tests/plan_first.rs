//! A plan before anything is changed, through the real engine and the real
//! actors, with no window.
//!
//! The model is a server of the test's own, and its tools are the engine's,
//! working in a folder made for the test. The rule under test is that
//! nothing is changed before the person agrees. A file that must not be
//! written is the witness.

use std::path::PathBuf;
use std::time::Duration;

use acton_ai::tools::present_plan::GO_AHEAD;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent, Role, ToolCall};
use acton_ai_desktop::engine::{self, Background, Carried, Engine, Opened};
use acton_ai_desktop::plan_first::Guard;
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_testkit::{MockServer, Round, tool_results};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

const PLAN: &str = "# Tidy up\n\n1. Write the list.";

struct Rig {
    model: MockServer,
    data: tempfile::TempDir,
    project: tempfile::TempDir,
}

struct Running {
    engine: Engine,
    bridge: Bridge,
}

impl Rig {
    /// A model that does what `script` says.
    async fn start(script: Vec<Round>) -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start(script).await,
            data: tempfile::tempdir()?,
            project: tempfile::tempdir()?,
        })
    }

    /// An engine with its tools in the project, which goes on with what
    /// was `carried`.
    async fn open(&self, carried: Option<Carried>) -> Fallible<Running> {
        let file = self.data.path().join("config.toml");
        let provider = self.model.provider_toml("local", "small");
        std::fs::write(
            &file,
            format!("default_provider = \"local\"\n\n{provider}\n[sandbox]\nenabled = false\n"),
        )?;
        let own = Candidate {
            origin: Origin::Own,
            file,
        };
        let setup = setup::read(&[own]).map_err(|why| format!("{why:?}"))?;
        let picked = Remembered::default();
        let opened = engine::open_counting(
            Some(setup),
            &picked,
            None,
            Ok(self.project.path().canonicalize()?),
            carried,
            None,
            Background::default(),
        );
        let Opened { engine, bridge, .. } = opened.await.map_err(|why| format!("{why:?}"))?;
        Ok(Running { engine, bridge })
    }

    fn file(&self, name: &str) -> PathBuf {
        self.project.path().join(name)
    }

    /// What the model was sent last.
    fn told(&self) -> Fallible<serde_json::Value> {
        Ok(self.model.requests().pop().ok_or("nothing was sent")?)
    }
}

impl Running {
    fn does(&self, intent: Intent) {
        self.bridge.intents.send(intent);
    }

    fn says(&self, text: &str) {
        self.does(Intent::Submit {
            text: text.to_owned(),
        });
    }

    fn answers(&self, approval: ApprovalId, answer: Answer) {
        self.does(Intent::Answer { approval, answer });
    }

    async fn until(
        &mut self,
        what: &str,
        wanted: impl Fn(&ChatView) -> bool,
    ) -> Fallible<ChatView> {
        let feed = &mut self.bridge.feed;
        let seen = tokio::time::timeout(PATIENCE, async {
            loop {
                let view = feed.latest();
                if wanted(&view) {
                    return Some(view);
                }
                if !feed.changed().await {
                    return None;
                }
            }
        })
        .await;
        match seen {
            Ok(Some(view)) => Ok(view),
            _ => Err(format!("it never came to {what}: {:#?}", feed.latest()).into()),
        }
    }

    async fn held_to(&mut self, guard: Guard) -> Outcome {
        self.does(Intent::Guard { guard });
        self.until("the guard", |view| view.guard == guard).await?;
        Ok(())
    }

    /// The question that takes an answer, once it is about a call of
    /// `tool`.
    async fn asked(&mut self, tool: &str) -> Fallible<Question> {
        let view = self
            .until("a question", |view| {
                question(view).is_some_and(|asked| asked.tool == tool)
            })
            .await?;
        question(&view).ok_or_else(|| "nobody is asked".into())
    }

    async fn rests(&mut self, rows: usize) -> Fallible<ChatView> {
        self.until("the end of the turn", move |view| {
            view.live.is_none() && view.settled.len() == rows
        })
        .await
    }

    async fn stop(self) -> Outcome {
        self.engine.shutdown().await?;
        Ok(())
    }
}

#[derive(Debug)]
struct Question {
    tool: String,
    approval: ApprovalId,
    each_time: bool,
}

fn question(view: &ChatView) -> Option<Question> {
    view.live.as_ref()?.tools.iter().find_map(|call| {
        let Consent::Asking {
            approval,
            open: true,
            each_time,
            ..
        } = &call.consent
        else {
            return None;
        };
        Some(Question {
            tool: call.name.to_string(),
            approval: approval.clone(),
            each_time: *each_time,
        })
    })
}

fn writes(id: &str, file: &str) -> Round {
    let call = json!({ "path": file, "content": "written" });
    Round::tool_call(id, "write_file", call)
}

fn shows_its_plan(id: &str) -> Round {
    Round::tool_call(id, "present_plan", json!({ "plan": PLAN }))
}

fn only_call(view: &ChatView, row: usize) -> &ToolCall {
    let [call] = &*view.settled[row].tools else {
        panic!("there is one call in {:?}", view.settled[row].tools);
    };
    call
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_is_put_to_the_person_and_each_change_is_asked_about_when_they_say_so() -> Outcome {
    let rig = Rig::start(vec![
        shows_its_plan("call_1"),
        writes("call_2", "list.md"),
        Round::text("Done."),
    ])
    .await?;
    let mut chat = rig.open(None).await?;
    chat.does(Intent::Guard {
        guard: Guard::PlanFirst,
    });
    // As the window sends it: the message right behind what holds it.
    chat.says("tidy up");

    let plan = chat.asked("present_plan").await?;
    assert!(!rig.file("list.md").exists());
    chat.answers(plan.approval, Answer::YesAskingEach);

    let write = chat.asked("write_file").await?;
    assert!(write.each_time);
    assert!(!rig.file("list.md").exists());
    // There is no always while each change is asked about.
    chat.answers(write.approval, Answer::Always);
    let view = chat.rests(2).await?;
    assert!(rig.file("list.md").exists());
    assert_eq!(view.guard, Guard::EachChange);
    assert!(view.always.is_empty());
    assert!(!view.plan_in_answer);
    chat.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_wants_changed_goes_to_the_model_and_nothing_is_agreed_to() -> Outcome {
    let rig = Rig::start(vec![
        shows_its_plan("call_1"),
        writes("call_2", "list.md"),
        Round::text("I will ask again."),
    ])
    .await?;
    let mut chat = rig.open(None).await?;
    chat.held_to(Guard::PlanFirst).await?;
    chat.says("tidy up");

    let plan = chat.asked("present_plan").await?;
    let words = Answer::NoSaying("Leave the list alone.".into());
    chat.answers(plan.approval, words);
    let view = chat.rests(2).await?;
    assert_eq!(view.guard, Guard::PlanFirst);
    assert!(!rig.file("list.md").exists());
    let told = rig.told()?;
    let results = tool_results(&told);
    assert!(
        results
            .iter()
            .any(|told| told.contains("Leave the list alone."))
    );
    let calls = &view.settled[1].tools;
    let write = calls.iter().find(|call| &*call.name == "write_file");
    let write = write.ok_or("the write was not tried")?;
    assert_eq!(write.consent, Consent::WaitsForPlan);
    chat.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_always_from_before_waits_until_the_person_agrees_to_the_plan() -> Outcome {
    let rig = Rig::start(vec![
        writes("call_1", "one.md"),
        Round::text("Done."),
        writes("call_2", "two.md"),
        Round::text(PLAN),
        writes("call_3", "three.md"),
        Round::text("Done."),
    ])
    .await?;
    let mut chat = rig.open(None).await?;
    chat.says("write one");
    let first = chat.asked("write_file").await?;
    assert!(!first.each_time);
    chat.answers(first.approval, Answer::Always);
    let view = chat.rests(2).await?;
    assert!(rig.file("one.md").exists());
    assert!(!view.can_go_ahead());

    chat.held_to(Guard::PlanFirst).await?;
    chat.says("write two");
    chat.rests(4).await?;
    let view = chat
        .until("an answer that may be a plan", ChatView::can_go_ahead)
        .await?;
    assert!(!rig.file("two.md").exists());
    assert_ne!(only_call(&view, 3).consent, Consent::AlwaysAllowed);

    // The second press comes too late, and says nothing twice.
    chat.does(Intent::GoAhead { asks: false });
    chat.does(Intent::GoAhead { asks: false });
    let view = chat.rests(6).await?;
    assert_eq!(view.guard, Guard::Nothing);
    assert_eq!(view.settled[4].role, Role::User);
    assert_eq!(&*view.settled[4].text, GO_AHEAD);
    assert_eq!(only_call(&view, 5).consent, Consent::AlwaysAllowed);
    assert!(rig.file("three.md").exists());
    assert_eq!(rig.model.request_count(), 6);
    chat.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_that_came_up_before_the_yes_stays_the_persons_to_answer() -> Outcome {
    let runs = |id: &str, file: &str| {
        let command = format!("echo written > {file}");
        Round::tool_call(id, "bash", json!({ "command": command }))
    };
    let rig = Rig::start(vec![
        runs("call_1", "one.md"),
        Round::text("Done."),
        runs("call_2", "two.md"),
        Round::text("Fine."),
    ])
    .await?;
    let mut chat = rig.open(None).await?;
    chat.says("run one");
    let first = chat.asked("bash").await?;
    chat.answers(first.approval, Answer::Always);
    chat.rests(2).await?;

    chat.held_to(Guard::PlanFirst).await?;
    chat.says("run two");
    let second = chat.asked("bash").await?;
    assert!(second.each_time);
    chat.held_to(Guard::Nothing).await?;
    let still = question(&chat.bridge.feed.latest()).ok_or("the question went away")?;
    assert_eq!(still.approval, second.approval);
    chat.answers(second.approval, Answer::No);
    chat.rests(4).await?;
    assert!(rig.file("one.md").exists());
    assert!(!rig.file("two.md").exists());
    chat.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn there_is_nothing_to_agree_to_without_a_plan() -> Outcome {
    let rig = Rig::start(vec![Round::text("One."), Round::text("Two.")]).await?;
    let mut chat = rig.open(None).await?;
    chat.says("first");
    let view = chat.rests(2).await?;
    assert!(!view.can_go_ahead());
    chat.does(Intent::GoAhead { asks: true });
    chat.says("second");
    let view = chat.rests(4).await?;
    assert_eq!(&*view.settled[2].text, "second");
    assert_eq!(view.guard, Guard::Nothing);
    chat.stop().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_stays_held_to_it_behind_another_engine() -> Outcome {
    let rig = Rig::start(vec![
        writes("call_1", "list.md"),
        Round::text("I may not write yet."),
    ])
    .await?;
    let mut chat = rig.open(None).await?;
    chat.held_to(Guard::PlanFirst).await?;
    let carried = chat.engine.carried();
    chat.stop().await?;

    let mut chat = rig.open(Some(carried)).await?;
    assert_eq!(chat.bridge.feed.latest().guard, Guard::PlanFirst);
    chat.says("tidy up");
    let view = chat.rests(2).await?;
    assert_eq!(view.guard, Guard::PlanFirst);
    assert!(!rig.file("list.md").exists());
    chat.stop().await
}
