//! The actor between the window and the engine's own session of a chat.
//!
//! The test stands where the window stands: it sends the front what a
//! person does and reads what the front publishes. The session, its
//! approval desk and the shell are the engine's, and the model is a server
//! of the test's own on this machine.

use std::sync::Arc;
use std::time::Duration;

use acton_ai::approval::desk::Approvals;
use acton_ai::config::ActonAIConfig;
use acton_ai::prelude::*;
use acton_ai::safe_defaults::SafeDefaults;
use acton_ai::session::chat::CLOSE_LIMIT;
use acton_ai::session::row::Question;
use acton_ai::session::sessions::{OpenSession, Session, Sessions};
use acton_ai::shell::ShellOptions;
use acton_ai_desktop::chat::front::{self, Front, Start};
use acton_ai_desktop::chat::{
    Answer, ApprovalId, ChatView, Consent, Ending, Intent, NotSent, Role,
};
use acton_ai_desktop::opening::{Again, Open, Standing};
use acton_ai_desktop::records::Recording;
use acton_ai_desktop::roster::Roster;
use acton_ai_desktop::typed::Typing;
use acton_ai_testkit::{MockServer, Round};
use runtime::sync::watch;
use serde_json::json;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// The first bytes of a PNG picture, which is all that is looked at.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of it";

#[acton_actor]
struct Above;

/// What the front is started with, beside the engine and the session.
#[derive(Default)]
struct Asked {
    /// The tools that are asked about every time.
    each_time: Vec<&'static str>,
    /// What was shown of the chat before.
    before: ChatView,
}

struct Rig {
    ai: ActonAI,
    /// Where chats are opened.
    sessions: ActorHandle,
    session: Session,
    above: SupervisorHandle,
    front: SupervisedChild,
    shown: watch::Receiver<ChatView>,
    /// It answers for as long as it is held.
    model: MockServer,
    /// The chat as it is open, with somebody at the window.
    standing: watch::Sender<Standing>,
    _folder: tempfile::TempDir,
}

impl Rig {
    /// An open chat whose model does what `script` says. It has a tool
    /// named `change`, and a second provider named `other`.
    async fn start(script: Vec<Round>, asked: Asked) -> Result<Self, Box<dyn std::error::Error>> {
        let model = MockServer::start(script).await;
        let folder = tempfile::tempdir()?;
        let approvals = Approvals::as_configured();
        let defaults = SafeDefaults::new(folder.path()).ask_through(&approvals);
        let ai = ActonAI::builder()
            .app_name("front-of-session")
            .config_records_in(folder.path().join("records"))
            .with_safe_defaults(toml_of(&model)?, defaults)?
            .launch()
            .await?;
        for tool in asked.each_time {
            approvals.ask_each_time(tool).await;
        }
        let change = ToolDefinition {
            name: "change".to_owned(),
            description: "For this test".to_owned(),
            input_schema: json!({ "type": "object" }),
            idempotent: false,
            parallel: false,
        };
        let conversation = ai
            .conversation()
            .with_tool(change, |_| async { Ok(json!("changed")) })?
            .build()
            .await;
        let sessions = Sessions::start(&ai).await;
        let session = OpenSession::new(&ai, &conversation)
            .with_commands(ShellOptions::new().dir(folder.path()))
            .ask(&sessions)
            .await?;
        let standing = watch::Sender::new(Standing::from(Open {
            nth: 0,
            conversation: Some(conversation),
            session: session.clone(),
            recording: Recording::default(),
            typing: Typing::default(),
            saved_as: None,
            somebody: Arc::new(session.attend().await),
        }));
        let start = Start {
            ai: ai.clone(),
            standing: standing.subscribe(),
            sees: watch::Sender::new(session.view()),
            written: watch::Sender::new(None),
            reopener: None,
            chat: None,
            roster: Roster::of(&ai, Vec::new()),
            books: None,
            caps: Arc::default(),
            spend: None,
            rule: None,
            by_list: false,
            pictures: None,
            remembers: false,
            goes_back: false,
        };
        let feed = watch::Sender::new(asked.before);
        let shown = feed.subscribe();
        let mut runtime = ai.runtime().clone();
        let above = runtime
            .new_supervisor::<Above>(SupervisionStrategy::OneForOne)
            .start()
            .await;
        let named =
            ActorConfig::for_supervised_child("front", (*above).clone(), Some(runtime.broker()))?;
        let front = above
            .supervise_with::<Front, _>(&runtime, named, move |actor| {
                front::configure(actor, &feed, &start);
            })
            .await?;
        Ok(Self {
            ai,
            sessions,
            session,
            above,
            front,
            shown,
            model,
            standing,
            _folder: folder,
        })
    }

    async fn does(&self, intent: Intent) -> Outcome {
        let front = self.front.current().ok_or("the front ended")?;
        front.send(intent).await;
        Ok(())
    }

    async fn says(&self, text: &str) -> Outcome {
        let text = text.to_owned();
        self.does(Intent::Submit { text }).await
    }

    /// Sends `text` with a picture that was copied and is no file.
    async fn says_with_a_picture(&self, text: &str) -> Outcome {
        let pictures = vec![acton_ai::mention::copied(PICTURE).map_err(|why| format!("{why:?}"))?];
        let text = text.to_owned();
        self.does(Intent::SubmitWith { text, pictures }).await
    }

    async fn until(&self, wanted: impl Fn(&ChatView) -> bool + Sync) -> Result<ChatView, String> {
        let mut shown = self.shown.clone();
        let seen = tokio::time::timeout(PATIENCE, shown.wait_for(|view| wanted(view))).await;
        match seen {
            Ok(Ok(view)) => Ok(view.clone()),
            _ => Err(format!(
                "it did not come to that: {:#?}",
                self.shown.borrow()
            )),
        }
    }

    /// The chat went back, and is open again with nothing in it.
    async fn opens_again(&mut self) -> Outcome {
        let conversation = self.ai.conversation().build().await;
        let session = OpenSession::new(&self.ai, &conversation)
            .ask(&self.sessions)
            .await?;
        self.session = session.clone();
        let nth = self.standing.borrow().open.nth + 1;
        self.standing.send_replace(Standing::from(Open {
            nth,
            conversation: Some(conversation),
            somebody: Arc::new(session.attend().await),
            session,
            recording: Recording::default(),
            typing: Typing::default(),
            saved_as: None,
        }));
        Ok(())
    }

    /// Ends this front, and waits until the next one runs.
    async fn restart(&mut self) -> Outcome {
        let previous = self.front.wait_running().await?;
        let next = self.front.status().generation().next();
        previous.stop().await?;
        tokio::time::timeout(PATIENCE, self.front.wait_generation(next)).await??;
        Ok(())
    }

    async fn stop(self) -> Outcome {
        self.above.stop().await?;
        self.session.close(CLOSE_LIMIT).await;
        self.ai.shutdown().await?;
        Ok(())
    }
}

/// The setup file for a chat with `model`, which also answers as `other`.
fn toml_of(model: &MockServer) -> Result<ActonAIConfig, Box<dyn std::error::Error>> {
    let text = format!(
        "default_provider = \"local\"\n\n{}\n{}\n[sandbox]\nenabled = false\n",
        model.provider_toml("local", "small"),
        model.provider_toml("other", "large"),
    );
    Ok(acton_ai::config::from_str(&text)?)
}

/// The question about a call that is open, once it takes an answer.
fn question(view: &ChatView) -> Option<ApprovalId> {
    let calls = view.live.as_ref()?.tools.iter();
    calls
        .filter_map(|call| match &call.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some(approval.clone()),
            _ => None,
        })
        .next()
}

/// Whether nothing runs and there are this many rows.
fn rests_with(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.running.is_none() && view.settled.len() == rows
}

fn change(id: &str) -> Round {
    Round::tool_call(id, "change", json!({ "to": "blue" }))
}

/// What happened to the calls of a row.
fn consents(view: &ChatView, row: usize) -> Vec<Consent> {
    let calls = view.settled[row].tools.iter();
    calls.map(|call| call.consent.clone()).collect()
}

#[tokio::test]
async fn a_message_goes_to_the_chat_and_its_answer_is_shown() -> Outcome {
    let rig = Rig::start(vec![Round::text("Hello there.")], Asked::default()).await?;
    let view = rig.until(|view| !view.answers.provider.is_empty()).await?;
    assert_eq!(
        (&*view.answers.provider, &*view.answers.model),
        ("local", "small")
    );

    rig.says("hello").await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(view.settled[0].role, Role::User);
    assert_eq!(&*view.settled[0].text, "hello");
    assert_eq!(&*view.settled[1].text, "Hello there.");
    assert_eq!(view.settled[1].ending, Ending::Complete);
    assert!(view.settled[1].receipt.is_some());
    rig.stop().await
}

#[tokio::test]
async fn what_the_person_picks_answers_the_next_message() -> Outcome {
    let rig = Rig::start(vec![Round::text("Yes.")], Asked::default()).await?;
    let provider = "other".to_owned();
    rig.does(Intent::AnswerWith {
        provider,
        agreed: None,
    })
    .await?;
    let effort = Some(ReasoningEffort::High);
    rig.does(Intent::Reason { effort }).await?;
    // The message is sent right behind the picks, and still follows them.
    rig.says("hello").await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(
        (&*view.answers.provider, &*view.answers.model),
        ("other", "large")
    );
    assert_eq!(view.answers.effort, effort);
    assert_eq!(rig.model.models_requested(), ["large"]);
    assert!(view.settled[1].receipt.is_some());
    assert_eq!(&*view.settled[1].asked_of, "large");

    // One the engine does not have is not shown as answering.
    let provider = "nobody".to_owned();
    rig.does(Intent::AnswerWith {
        provider,
        agreed: None,
    })
    .await?;
    rig.does(Intent::Reason { effort: None }).await?;
    let view = rig.until(|view| view.answers.effort.is_none()).await?;
    assert_eq!(&*view.answers.provider, "other");
    rig.stop().await
}

#[tokio::test]
async fn a_message_for_a_model_that_was_not_taken_waits_for_the_person() -> Outcome {
    let script = vec![Round::text("One."), Round::text("Two.")];
    let rig = Rig::start(script, Asked::default()).await?;
    let provider = "nobody".to_owned();
    rig.does(Intent::AnswerWith {
        provider,
        agreed: None,
    })
    .await?;
    rig.says("hello").await?;
    let view = rig
        .until(|view| view.queue.is_kept() && view.not_taken.is_some())
        .await?;
    assert!(!view.choosing);
    assert_eq!(&*view.queue.waiting()[0].text, "hello");
    assert!(view.settled.is_empty() && view.live.is_none());
    assert_eq!(rig.model.request_count(), 0);

    // The model that is still there gets it once the person says so.
    rig.does(Intent::SendNext).await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(&*view.settled[1].text, "One.");
    assert_eq!(view.not_made, None);
    assert_eq!(rig.model.models_requested(), ["small"]);
    rig.says("and now?").await?;
    let view = rig.until(rests_with(4)).await?;
    assert_eq!(&*view.settled[3].text, "Two.");
    rig.stop().await
}

/// A message that waits in the session, and what is to be sent by itself
/// behind the pick, go to no other model.
#[tokio::test]
async fn nothing_goes_by_itself_after_a_model_was_not_taken() -> Outcome {
    let script = vec![Round::text("One."), Round::text("Two.")];
    let rig = Rig::start(script, Asked::default()).await?;
    rig.says("hello").await?;
    rig.until(rests_with(2)).await?;
    rig.does(Intent::Pause).await?;
    rig.says("one that waits").await?;
    rig.until(|view| view.queue.waiting().len() == 1).await?;
    let provider = "nobody".to_owned();
    rig.does(Intent::AnswerWith {
        provider,
        agreed: None,
    })
    .await?;
    rig.does(Intent::Retry).await?;
    rig.does(Intent::SendNext).await?;
    rig.does(Intent::GoOn).await?;
    let view = rig
        .until(|view| view.not_made.is_some() && !view.queue.is_paused())
        .await?;
    assert!(view.queue.is_kept() && view.live.is_none());
    assert_eq!(view.settled.len(), 2);

    // What the person does now, they do about the model that is there.
    rig.does(Intent::SendNext).await?;
    let view = rig.until(rests_with(4)).await?;
    assert_eq!(&*view.settled[2].text, "one that waits");
    assert_eq!(rig.model.models_requested(), ["small", "small"]);
    rig.stop().await
}

#[tokio::test]
async fn another_try_behind_a_pick_is_made_by_what_was_picked() -> Outcome {
    let script = vec![Round::text("One."), Round::text("Two.")];
    let rig = Rig::start(script, Asked::default()).await?;
    rig.says("hello").await?;
    rig.until(rests_with(2)).await?;
    let provider = "other".to_owned();
    rig.does(Intent::AnswerWith {
        provider,
        agreed: None,
    })
    .await?;
    rig.does(Intent::Retry).await?;
    let view = rig.until(rests_with(4)).await?;
    assert_eq!(&*view.settled[3].text, "Two.");
    assert_eq!(rig.model.models_requested(), ["small", "large"]);
    rig.stop().await
}

#[tokio::test]
async fn an_always_lets_the_next_call_of_the_tool_run_unasked() -> Outcome {
    let script = vec![change("call_1"), change("call_2"), Round::text("Done.")];
    let rig = Rig::start(script, Asked::default()).await?;
    rig.says("make it blue").await?;
    let view = rig.until(|view| question(view).is_some()).await?;
    let approval = question(&view).ok_or("nobody is asked")?;
    let answer = Answer::Always;
    rig.does(Intent::Answer { approval, answer }).await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(
        consents(&view, 1),
        [Consent::AlwaysAllowed, Consent::AlwaysAllowed]
    );
    assert!(view.always.contains("change"));
    rig.stop().await
}

#[tokio::test]
async fn an_always_from_another_engine_answers_without_a_question() -> Outcome {
    let before = ChatView {
        always: Arc::new([Arc::from("change")].into()),
        ..ChatView::default()
    };
    let asked = Asked {
        before,
        ..Asked::default()
    };
    let rig = Rig::start(vec![change("call_1"), Round::text("Done.")], asked).await?;
    let mut shown = rig.shown.clone();
    rig.says("make it blue").await?;
    let over = rests_with(2);
    tokio::time::timeout(PATIENCE, async {
        loop {
            shown.changed().await.expect("the front publishes");
            let view = shown.borrow_and_update();
            let calls = view.live.iter().flat_map(|live| live.tools.iter());
            let asks = |consent: &Consent| matches!(consent, Consent::Asking { .. });
            assert!(!calls.map(|call| &call.consent).any(asks));
            if over(&view) {
                return;
            }
        }
    })
    .await?;
    rig.stop().await
}

#[tokio::test]
async fn an_always_for_a_tool_that_is_asked_about_each_time_is_one_yes() -> Outcome {
    let script = vec![change("call_1"), change("call_2"), Round::text("Done.")];
    let asked = Asked {
        each_time: vec!["change"],
        ..Asked::default()
    };
    let rig = Rig::start(script, asked).await?;
    rig.says("make it blue").await?;
    let view = rig.until(|view| question(view).is_some()).await?;
    let first = question(&view).ok_or("nobody is asked")?;
    let approval = first.clone();
    let answer = Answer::Always;
    rig.does(Intent::Answer { approval, answer }).await?;

    let another = |view: &ChatView| question(view).is_some_and(|it| it != first);
    let view = rig.until(another).await?;
    assert!(view.always.is_empty());
    let approval = question(&view).ok_or("nobody is asked")?;
    let answer = Answer::NoSaying(Arc::from("Blue is enough."));
    rig.does(Intent::Answer { approval, answer }).await?;
    let view = rig.until(rests_with(2)).await?;
    let [first, second] = &consents(&view, 1)[..] else {
        return Err("there were two calls".into());
    };
    assert_eq!(*first, Consent::Allowed);
    assert_ne!(*second, Consent::Allowed);
    rig.stop().await
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_shows_what_it_prints_and_keeps_it() -> Outcome {
    let mut rig = Rig::start(Vec::new(), Asked::default()).await?;
    rig.says("!echo one; echo two").await?;
    let view = rig.until(rests_with(1)).await?;
    assert_eq!(view.settled[0].role, Role::Command);
    let printed = |view: &ChatView| -> Vec<String> {
        let ran = view.settled[0].ran.iter();
        let lines = ran.flat_map(|ran| ran.output.lines.iter().map(|line| line.text.clone()));
        lines.collect()
    };
    assert_eq!(printed(&view), ["one", "two"]);

    // A front that is started again shows the same row.
    rig.restart().await?;
    rig.says("!echo three").await?;
    let after = rig.until(rests_with(2)).await?;
    assert_eq!(after.settled[0], view.settled[0]);
    rig.stop().await
}

#[tokio::test]
async fn a_front_that_is_started_again_goes_on_with_the_turn() -> Outcome {
    let script = vec![change("call_1"), Round::text("Done.")];
    let mut rig = Rig::start(script, Asked::default()).await?;
    rig.says("make it blue").await?;
    let before = rig.until(|view| question(view).is_some()).await?;
    let before = question(&before);
    rig.restart().await?;

    // The person is still there, so the new front asks what is open.
    let asks = |view: &ChatView| question(view).is_some() && question(view) != before;
    let view = rig.until(asks).await?;
    let approval = question(&view).ok_or("nobody is asked")?;
    let answer = Answer::Yes;
    rig.does(Intent::Answer { approval, answer }).await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(&*view.settled[0].text, "make it blue");
    assert_eq!(consents(&view, 1), [Consent::Allowed]);
    rig.stop().await
}

#[tokio::test]
async fn what_waits_is_handed_over_once_the_chat_has_all_of_it() -> Outcome {
    let slowly =
        Round::text_by_word("One moment, I am still busy.").paced(Duration::from_millis(80));
    let rig = Rig::start(vec![slowly], Asked::default()).await?;
    rig.says("hello").await?;
    rig.until(|view| view.live.is_some()).await?;
    rig.says("!true").await?;
    rig.does(Intent::HandOver).await?;
    let view = rig.until(|view| view.queue.is_handed_over()).await?;
    assert_eq!(view.queue.waiting().len(), 1);

    // The other engine never came, so the chat goes on here.
    rig.does(Intent::GoOn).await?;
    let view = rig.until(rests_with(3)).await?;
    assert!(!view.queue.is_handed_over());
    rig.stop().await
}

#[tokio::test]
async fn a_message_for_a_chat_that_is_closed_comes_back_and_keeps_nobody_waiting() -> Outcome {
    let rig = Rig::start(vec![Round::text("One.")], Asked::default()).await?;
    rig.says("hello").await?;
    rig.until(rests_with(2)).await?;
    rig.session.close(CLOSE_LIMIT).await;

    rig.says("and now?").await?;
    rig.says("anybody?").await?;
    let view = rig.until(|view| view.returned.len() == 2).await?;
    let returned: Vec<_> = view
        .returned
        .iter()
        .map(|it| (&*it.text, &it.why))
        .collect();
    assert_eq!(
        returned,
        [
            ("and now?", &NotSent::Closed),
            ("anybody?", &NotSent::Closed)
        ]
    );
    assert_eq!(view.settled.len(), 2);

    // The chat can still go on in another engine.
    rig.does(Intent::HandOver).await?;
    let view = rig.until(|view| view.queue.is_handed_over()).await?;
    assert!(view.queue.is_empty());
    assert_eq!(rig.model.request_count(), 1);
    rig.stop().await
}

#[tokio::test]
async fn a_copied_picture_goes_with_a_message_and_comes_back_with_it() -> Outcome {
    let slowly = Round::text_by_word("It is a plan.").paced(Duration::from_millis(80));
    let rig = Rig::start(vec![slowly, Round::text("Two.")], Asked::default()).await?;
    // It needs no words.
    rig.says_with_a_picture("").await?;
    rig.until(|view| view.live.is_some()).await?;
    // What goes with a picture is no command.
    rig.says_with_a_picture("!true").await?;
    let view = rig.until(|view| !view.queue.waiting().is_empty()).await?;
    let waiting = Question::from(view.queue.waiting()[0].clone());
    assert_eq!(waiting.attached().len(), 1);

    let view = rig.until(rests_with(4)).await?;
    let said: Vec<_> = view
        .settled
        .iter()
        .map(|entry| (&*entry.text, entry.attached.pictures))
        .collect();
    assert_eq!(
        said,
        [("", 1), ("It is a plan.", 0), ("!true", 1), ("Two.", 0)]
    );
    let sent = serde_json::to_string(&rig.model.requests()[1]["messages"])?;
    assert_eq!(sent.matches("data:image/png").count(), 2, "{sent}");

    rig.session.close(CLOSE_LIMIT).await;
    rig.says_with_a_picture("and this?").await?;
    let view = rig.until(|view| !view.returned.is_empty()).await?;
    assert_eq!(&*view.returned[0].text, "and this?");
    assert_eq!(view.returned[0].pictures, waiting.attached());
    rig.stop().await
}

#[tokio::test]
async fn what_is_sent_while_the_chat_goes_back_is_for_the_chat_that_goes_on() -> Outcome {
    let script = vec![Round::text("One."), Round::text("Two.")];
    let mut rig = Rig::start(script, Asked::default()).await?;
    rig.says("first").await?;
    rig.until(rests_with(2)).await?;

    rig.standing
        .send_modify(|standing| standing.again = Again::Opening);
    rig.until(|view| view.again == Again::Opening).await?;
    rig.session.close(CLOSE_LIMIT).await;
    rig.says("second").await?;
    // What it cannot do while it is not open is not offered.
    let view = rig.until(|view| view.again == Again::Opening).await?;
    assert!(view.is_putting_back() && view.returned.is_empty());

    rig.opens_again().await?;
    let view = rig
        .until(|view| view.opening == 1 && rests_with(2)(view))
        .await?;
    assert_eq!(
        (&*view.settled[0].text, &view.again),
        ("second", &Again::No)
    );
    assert!(view.returned.is_empty());
    let sent = rig.model.requests();
    let last = serde_json::to_string(&sent[1]["messages"])?;
    assert_eq!(sent.len(), 2);
    assert!(last.contains("second") && !last.contains("first"));

    // A front that starts again goes on from there.
    rig.restart().await?;
    let view = rig.until(rests_with(2)).await?;
    assert_eq!(view.opening, 1);
    rig.stop().await
}

#[tokio::test]
async fn a_message_comes_back_when_the_chat_cannot_be_opened_again() -> Outcome {
    let rig = Rig::start(vec![Round::text("One.")], Asked::default()).await?;
    rig.standing
        .send_modify(|standing| standing.again = Again::Opening);
    rig.until(|view| view.again == Again::Opening).await?;
    rig.session.close(CLOSE_LIMIT).await;
    rig.says("first").await?;

    let failed = Again::Failed(Arc::from("the disk is full"));
    rig.standing
        .send_modify(|standing| standing.again = failed.clone());
    let view = rig.until(|view| !view.returned.is_empty()).await?;
    assert_eq!(view.again, failed);
    assert_eq!(&*view.returned[0].text, "first");
    assert_eq!(view.returned[0].why, NotSent::Closed);
    assert!(!view.is_putting_back() && view.retry().is_none());
    assert_eq!(rig.model.requests().len(), 0);
    rig.stop().await
}
