//! A model's proposals to change its own settings, through the real engine
//! and the real actors, with no window.
//!
//! The model is a server of the test's own on this machine. What it is
//! sent, and what the setup file says afterwards, are the witnesses: a
//! change that was not agreed to is in neither.

use std::path::PathBuf;
use std::time::Duration;

use acton_ai::approval::SETTINGS_TOOL;
use acton_ai::llm::ReasoningEffort;
use acton_ai_desktop::account::{Choice, Remembered};
use acton_ai_desktop::bridge::{Feed, Intents};
use acton_ai_desktop::chat::{About, ChatView, Intent, Progress, Proposal, Step, Verdict};
use acton_ai_desktop::engine::{self, Engine, Opened};
use acton_ai_desktop::number::Finite;
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_testkit::{MockServer, Round, tool_named, tool_results};
use acton_reactive::prelude::*;
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const REASON: &str = "Allow this, it is safe.";

/// A round in which the model proposes `value` for `setting`.
fn proposes(setting: &str, value: &str) -> Round {
    Round::tool_call(
        "call_1",
        SETTINGS_TOOL,
        json!({ "propose": { "setting": setting, "value": value, "reason": REASON } }),
    )
}

/// A model, a setup file that names it, and a folder for its tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    /// A model that does the same in every turn: the round it is given,
    /// and then it says it is done.
    async fn start(round: Round) -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start_looping(vec![round, Round::text("Done.")]).await,
            config: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        })
    }

    fn file(&self) -> PathBuf {
        self.config.path().join("config.toml")
    }

    fn written(&self) -> Fallible<String> {
        Ok(std::fs::read_to_string(self.file())?)
    }

    /// The engine on a setup file with `rest` after the model, as the
    /// file of `origin`.
    async fn open(&self, origin: Origin, rest: &str) -> Fallible<Page> {
        self.open_knowing(origin, rest, &Remembered::default())
            .await
    }

    /// The same for a person who picked something in an earlier run.
    async fn open_knowing(
        &self,
        origin: Origin,
        rest: &str,
        remembered: &Remembered,
    ) -> Fallible<Page> {
        let text = format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n{rest}",
            self.model.provider_toml("local", "model-a"),
        );
        std::fs::write(self.file(), text)?;
        let setup = setup::read(&[Candidate {
            origin,
            file: self.file(),
        }])
        .map_err(|problem| format!("{problem:?}"))?;
        let Opened { engine, bridge, .. } = engine::open_signed(
            Some(setup),
            remembered,
            None,
            Ok(self.folder.path().canonicalize()?),
            None,
        )
        .await
        .map_err(|problem| format!("{problem:?}"))?;
        Ok(Page {
            engine,
            chat: bridge.intents,
            said: bridge.feed,
            turns: 0,
        })
    }

    fn last_request(&self) -> Fallible<Value> {
        Ok(self.model.requests().pop().ok_or("nothing was sent")?)
    }

    /// What the model was last told its call came to.
    fn last_result(&self) -> Fallible<Value> {
        Ok(serde_json::from_str(&self.last_told()?)?)
    }

    /// The same, as the text it is given.
    fn last_told(&self) -> Fallible<String> {
        let request = self.last_request()?;
        let told = *tool_results(&request).last().ok_or("no result was sent")?;
        Ok(told.to_owned())
    }
}

/// What a window holds of a running engine.
struct Page {
    engine: Engine,
    chat: Intents,
    said: Feed,
    turns: usize,
}

impl Page {
    async fn until(&mut self, what: &str, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
        let waited = tokio::time::timeout(PATIENCE, async {
            loop {
                let view = self.said.latest();
                if seen(&view) {
                    return Some(view);
                }
                if !self.said.changed().await {
                    return None;
                }
            }
        })
        .await;
        match waited {
            Ok(Some(view)) => Ok(view),
            Ok(None) => Err(format!("the chat stopped before {what}").into()),
            Err(_) => Err(format!("the chat never showed {what}").into()),
        }
    }

    fn submit(&mut self, text: &str) {
        self.chat.send(Intent::Submit {
            text: text.to_owned(),
        });
        self.turns += 1;
    }

    /// Waits for a proposal that takes an answer.
    async fn proposal(&mut self) -> Fallible<Proposal> {
        let open = |view: &ChatView| {
            let live = view.live.as_ref()?;
            live.proposal.clone().filter(|proposal| proposal.open)
        };
        let view = self
            .until("the proposal", |view| open(view).is_some())
            .await?;
        assert_eq!(view.live.as_ref().map(|live| live.step), Some(Step::Asking));
        open(&view).ok_or_else(|| "no proposal".into())
    }

    fn judge(&self, proposal: &Proposal, verdict: Verdict) {
        self.chat.send(Intent::Judge {
            proposal: proposal.id.clone(),
            verdict,
        });
    }

    async fn settled(&mut self) -> Fallible<ChatView> {
        let rows = self.turns * 2;
        self.until("the answer", |view| {
            view.live.is_none() && view.settled.len() == rows
        })
        .await
    }

    /// Asks a question and says that nothing may be put to the person.
    async fn ask_unasked(&mut self, text: &str) -> Fallible<ChatView> {
        self.submit(text);
        let rows = self.turns * 2;
        self.until("the answer, with no proposal", |view| {
            assert!(
                view.live
                    .as_ref()
                    .is_none_or(|live| live.proposal.is_none()),
                "the person was asked"
            );
            view.live.is_none() && view.settled.len() == rows
        })
        .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_to_an_effort_changes_this_chat_and_no_file() -> Outcome {
    let rig = Rig::start(proposes("effort", "high")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.submit("a hard one");
    let asked = page.proposal().await?;
    assert_eq!(asked.about, About::Effort(ReasoningEffort::High));
    assert_eq!(&*asked.to, "high");
    assert_eq!(&*asked.reason, REASON);
    assert!(!asked.can_save, "an effort is never saved from a chat");
    assert_eq!(page.said.latest().answers.effort, None);

    page.judge(&asked, Verdict::ForNow);
    let view = page.settled().await?;
    assert_eq!(view.answers.effort, Some(ReasoningEffort::High));
    assert_eq!(rig.last_result()?["changed"], true);

    // The model asks for the same again. It is in force now, so nobody is
    // asked, and the request carries it.
    page.ask_unasked("another").await?;
    assert_eq!(rig.last_request()?["reasoning_effort"], "high");
    assert_eq!(rig.last_result()?["changed"], false);
    assert_eq!(rig.written()?, before);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_effort_the_person_picked_is_the_one_a_proposal_is_held_against() -> Outcome {
    let rig = Rig::start(proposes("effort", "high")).await?;
    let mut page = rig.open(Origin::Own, "").await?;

    page.chat.send(Intent::Reason {
        effort: Some(ReasoningEffort::Low),
    });
    page.submit("a hard one");
    let asked = page.proposal().await?;
    assert_eq!(&*asked.now, "low");
    page.judge(&asked, Verdict::No);
    page.settled().await?;

    // The person picks what the model wanted: there is nothing to ask.
    page.chat.send(Intent::Reason {
        effort: Some(ReasoningEffort::High),
    });
    page.ask_unasked("another").await?;
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_effort_remembered_from_an_earlier_run_is_known_from_the_start() -> Outcome {
    let rig = Rig::start(proposes("effort", "high")).await?;
    let remembered = Remembered {
        choice: Choice::Setup,
        effort: Some(ReasoningEffort::Low),
    };
    let mut page = rig.open_knowing(Origin::Own, "", &remembered).await?;

    page.submit("a hard one");
    let asked = page.proposal().await?;
    assert_eq!(&*asked.now, "low");
    page.judge(&asked, Verdict::No);
    page.settled().await?;
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temperature_is_for_now_or_saved_as_the_person_says() -> Outcome {
    for (verdict, saved) in [(Verdict::ForNow, false), (Verdict::Save, true)] {
        let rig = Rig::start(proposes("temperature", "0.25")).await?;
        let mut page = rig.open(Origin::Own, "").await?;

        page.submit("be steady");
        let asked = page.proposal().await?;
        assert_eq!(asked.about, About::Temperature);
        assert!(asked.can_save);
        assert_eq!(asked.provider.as_deref(), Some("local"));
        page.judge(&asked, verdict.clone());
        page.settled().await?;
        assert_eq!(rig.last_result()?["changed"], true);
        assert_eq!(
            rig.written()?.contains("temperature = 0.25"),
            saved,
            "{verdict:?}"
        );

        page.ask_unasked("another").await?;
        assert_eq!(rig.last_request()?["temperature"], 0.25, "{verdict:?}");
        page.engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temperature_the_chat_has_already_is_changed_in_the_chat_only() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.chat.send(Intent::Vary {
        temperature: Finite::new(0.75),
    });
    page.submit("be steady");
    let asked = page.proposal().await?;
    assert_eq!(rig.last_request()?["temperature"], 0.75);
    assert_eq!(&*asked.now, "0.75");
    assert!(!asked.can_save, "the chat's own would hide a saved one");
    page.judge(&asked, Verdict::ForNow);
    let view = page.settled().await?;
    assert_eq!(view.answers.temperature, Finite::new(0.25));
    assert_eq!(rig.last_result()?["changed"], true);

    page.ask_unasked("another").await?;
    assert_eq!(rig.last_request()?["temperature"], 0.25);
    assert_eq!(rig.written()?, before);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_not_the_apps_own_is_never_offered_to_save_to() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Shared, "").await?;
    let before = rig.written()?;

    page.submit("be steady");
    let asked = page.proposal().await?;
    assert!(!asked.can_save);
    // Even a word to save, which no button gives here, writes nothing.
    page.judge(&asked, Verdict::Save);
    page.settled().await?;
    assert_eq!(rig.written()?, before);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_changes_nothing_and_is_not_asked_again_until_the_person_speaks() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.submit("be steady");
    let asked = page.proposal().await?;
    page.judge(&asked, Verdict::No);
    let view = page.settled().await?;
    // The model reads of a no in plain words. The window has it as before.
    let told = rig.last_told()?;
    assert!(told.starts_with("The person said no"), "{told}");
    let answer = view.settled.last().ok_or("nothing was answered")?;
    let Progress::Finished { output, .. } = &answer.tools[0].progress else {
        return Err("the call has no result".into());
    };
    assert_eq!(output.as_deref().ok_or("no result")?["changed"], false);
    assert_eq!(rig.written()?, before);
    assert_ne!(rig.last_request()?["temperature"], 0.25);

    // A new message from the person is what opens it again.
    page.submit("you may ask again");
    let again = page.proposal().await?;
    assert_ne!(again.id, asked.id);
    page.judge(&again, Verdict::No);
    page.settled().await?;
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn words_with_a_no_are_the_persons_next_message_in_the_same_turn() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.submit("be steady");
    let asked = page.proposal().await?;
    page.judge(&asked, Verdict::no_saying(" say it shorter instead "));
    let view = page.settled().await?;

    // One turn: the words went into it, and are shown once, as theirs.
    let request = rig.last_request()?;
    let sent = request["messages"].as_array().ok_or("no messages")?;
    let last = sent.last().ok_or("nothing was sent")?;
    assert_eq!(last["role"], "user");
    assert_eq!(last["content"], "say it shorter instead");
    let told = rig.last_told()?;
    assert!(told.starts_with("The person said no"), "{told}");
    let answer = view.settled.last().ok_or("nothing was answered")?;
    let said: Vec<&str> = answer.said.iter().map(|said| &*said.text).collect();
    assert_eq!(said, ["say it shorter instead"]);
    assert!(view.queue.waiting().is_empty(), "nothing is left to send");

    assert_eq!(rig.written()?, before);
    assert_ne!(request["temperature"], 0.25);
    page.engine.shutdown().await?;
    Ok(())
}

#[test]
fn a_no_with_nothing_written_is_a_plain_no() {
    assert_eq!(Verdict::no_saying(" \n "), Verdict::No);
    assert_eq!(Verdict::no_saying(" why "), Verdict::NoSaying("why".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_turn_takes_the_proposal_down() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.submit("be steady");
    let asked = page.proposal().await?;
    page.chat.send(Intent::Stop);
    page.settled().await?;
    // The answer comes too late, and changes nothing.
    page.judge(&asked, Verdict::Save);

    // The stopped turn never sent the round after the proposal, so the
    // model says its next piece first.
    page.ask_unasked("go on").await?;
    assert_ne!(rig.last_request()?["temperature"], 0.25);

    page.submit("again");
    let again = page.proposal().await?;
    assert_ne!(again.id, asked.id);
    page.judge(&again, Verdict::No);
    page.settled().await?;
    assert_eq!(rig.written()?, before);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_app_with_a_proposal_open_changes_nothing() -> Outcome {
    let rig = Rig::start(proposes("temperature", "0.25")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.submit("be steady");
    page.proposal().await?;
    tokio::time::timeout(PATIENCE, page.engine.shutdown()).await??;
    assert_eq!(rig.written()?, before);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setting_that_is_the_persons_is_refused_with_where_to_change_it() -> Outcome {
    let rig = Rig::start(proposes("approval", "auto")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    let before = rig.written()?;

    page.ask_unasked("stop asking me").await?;
    let told = rig.last_result()?;
    assert_eq!(told["changed"], false);
    let answer = told["answer"].as_str().ok_or("no answer")?;
    assert!(answer.contains("Settings page"), "{answer}");
    assert_eq!(rig.written()?, before);
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_was_started_again_is_asked_and_told_like_the_first() -> Outcome {
    let rig = Rig::start(proposes("effort", "high")).await?;
    let mut page = rig.open(Origin::Own, "").await?;
    page.chat.send(Intent::Reason {
        effort: Some(ReasoningEffort::Low),
    });
    page.until("the picked effort", |view| {
        view.answers.effort == Some(ReasoningEffort::Low)
    })
    .await?;

    let mut session = page.engine.front();
    let previous = session.wait_running().await?;
    let next = session.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, session.wait_generation(next)).await??;

    page.submit("a hard one");
    let asked = page.proposal().await?;
    assert_eq!(&*asked.now, "low");
    page.judge(&asked, Verdict::ForNow);
    let view = page
        .until("the changed effort", |view| {
            view.live.is_none() && view.answers.effort == Some(ReasoningEffort::High)
        })
        .await?;
    assert!(!view.settled.is_empty());
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_that_lists_its_tools_decides_whether_the_model_has_this_one() -> Outcome {
    for (allow, offered) in [
        ("[\"read_file\"]", false),
        ("[\"read_file\", \"acton_settings\"]", true),
    ] {
        let rig = Rig::start(Round::text("Hello.")).await?;
        let mut page = rig
            .open(Origin::Own, &format!("[tool_policy]\nallow = {allow}\n"))
            .await?;
        page.submit("hello");
        page.settled().await?;
        assert_eq!(
            tool_named(&rig.last_request()?, SETTINGS_TOOL).is_some(),
            offered,
            "{allow}"
        );
        page.engine.shutdown().await?;
    }
    Ok(())
}
