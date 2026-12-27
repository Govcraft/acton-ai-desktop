//! The rule about calls that can change something, changed on the settings
//! page, through the real engine and the real actors, with no window.
//!
//! The model is a server of the test's own on this machine. In every turn
//! it asks to write a file with the engine's own tool, in a folder made
//! for the test, and then says it is done. Whether the file is there is
//! the witness: a call that was refused wrote nothing.
//!
//! The sandbox is off, because it runs each call in a copy of the program
//! that started it, and a test program cannot be one.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::config::{Caller, ChangeSettings, ConfirmChange, SettingChange, SettingsOutcome};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Feed as ChatFeed;
use acton_ai_desktop::chat::{Answer, ApprovalId, ChatView, Consent, Intent as ChatIntent};
use acton_ai_desktop::engine::{self, Engine, Opened};
use acton_ai_desktop::settings::{
    self, APPROVAL, Entry, Feed, ForEyes, Held, Intent, Intents, Keep, Listing, Offer,
    SettingsView, Standing, Takes, offer,
};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::{Changes, NoFolder, Tools};
use acton_ai_testkit::{MockServer, Round, tool_results};
use acton_reactive::prelude::*;
use serde_json::json;

type Outcome = Result<(), Box<dyn std::error::Error>>;
type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// What the model is told about a call the rule refused.
const BY_MODE: &str = "the approval mode refuses every tool that can change something";

/// Waits until the settings look the way `seen` says.
async fn shown(
    feed: &mut Feed,
    what: &str,
    seen: impl Fn(&SettingsView) -> bool,
) -> Fallible<SettingsView> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    })
    .await;
    match waited {
        Ok(Some(view)) => Ok(view),
        Ok(None) => Err(format!("the settings stopped before {what}").into()),
        Err(_) => Err(format!("the settings never showed {what}").into()),
    }
}

/// Waits until the chat looks the way `seen` says.
async fn said(
    feed: &mut ChatFeed,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> Fallible<ChatView> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !feed.changed().await {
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

fn setting<'a>(view: &'a SettingsView, key: &str) -> Option<&'a Entry> {
    view.entries.iter().find(|entry| &*entry.key == key)
}

/// A model that asks to write `note.txt` in every turn, a setup file that
/// names it, and a folder for its tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start_looping(vec![
                Round::tool_call(
                    "call_1",
                    "write_file",
                    json!({ "path": "note.txt", "content": "written" }),
                ),
                Round::text("Done."),
            ])
            .await,
            config: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        })
    }

    fn file(&self) -> PathBuf {
        self.config.path().join("config.toml")
    }

    /// The file the model asks to write.
    fn note(&self) -> PathBuf {
        self.folder.path().join("note.txt")
    }

    /// Writes the setup file, with `rest` after the model and the sandbox.
    fn write(&self, rest: &str) -> Outcome {
        let text = format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n{rest}",
            self.model.provider_toml("local", "model-a"),
        );
        std::fs::write(self.file(), text)?;
        Ok(())
    }

    fn written(&self) -> Fallible<String> {
        Ok(std::fs::read_to_string(self.file())?)
    }

    /// The rule the app reads from the setup file as it is now.
    fn read(&self, origin: Origin) -> Fallible<Changes> {
        let setup = setup::read(&[Candidate {
            origin,
            file: self.file(),
        }])
        .map_err(|problem| format!("{problem:?}"))?;
        Ok(setup.changes)
    }

    /// The engine on the setup file as it is now, as the file of
    /// `origin`, with tools in the rig's folder, and the ends a window
    /// would hold.
    async fn open(&self, origin: Origin) -> Fallible<Page> {
        let setup = setup::read(&[Candidate {
            origin,
            file: self.file(),
        }])
        .map_err(|problem| format!("{problem:?}"))?;
        let Opened { engine, bridge, .. } = engine::open_signed(
            Some(setup),
            &Remembered::default(),
            None,
            Ok(self.folder.path().canonicalize()?),
            None,
        )
        .await
        .map_err(|problem| format!("{problem:?}"))?;
        let mut settings = engine.settings();
        shown(&mut settings, "the keeper's list", |view| {
            view.listing == Listing::Listed
        })
        .await?;
        Ok(Page {
            changes: engine.settings_intents(),
            settings,
            chat: bridge.intents,
            said: bridge.feed,
            turns: 0,
            engine,
        })
    }
}

/// What a window holds of a running engine.
struct Page {
    engine: Engine,
    changes: Intents,
    settings: Feed,
    chat: acton_ai_desktop::bridge::Intents,
    said: ChatFeed,
    turns: usize,
}

impl Page {
    /// The person picks `word` for the rule and keeps it so.
    fn choose(&self, word: &str, keep: Keep) {
        self.changes.send(Intent::Change {
            key: Arc::from(APPROVAL),
            written: Arc::from(word),
            keep,
        });
    }

    /// Waits until the keeper has answered the change that was asked for.
    async fn answered(&mut self) -> Fallible<Standing> {
        let view = shown(&mut self.settings, "the keeper's answer", |view| {
            view.asked
                .as_ref()
                .is_some_and(|asked| asked.standing != Standing::Asking)
        })
        .await?;
        Ok(view.asked.ok_or("nothing was asked")?.standing)
    }

    /// Picks `word` and waits for the keeper to hold the change for the
    /// person's word.
    async fn held(&mut self, word: &str, keep: Keep) -> Fallible<Held> {
        self.choose(word, keep);
        let view = shown(&mut self.settings, "the change held", |view| {
            view.asked
                .as_ref()
                .is_some_and(|asked| matches!(asked.standing, Standing::Held(_)))
        })
        .await?;
        match view.asked.map(|asked| asked.standing) {
            Some(Standing::Held(held)) => Ok(held),
            other => Err(format!("the change was not held: {other:?}").into()),
        }
    }

    /// The person types what the engine shows for `held` and goes ahead.
    async fn go_ahead(&mut self, held: &Held) -> Fallible<Standing> {
        self.changes.send(Intent::Confirm {
            typed: ForEyes::new(Arc::clone(held.word.shown())),
        });
        let view = shown(&mut self.settings, "the answer to the word", |view| {
            view.asked.as_ref().is_some_and(|asked| {
                !matches!(asked.standing, Standing::Asking | Standing::Held(_))
            })
        })
        .await?;
        Ok(view.asked.ok_or("nothing was asked")?.standing)
    }

    /// The rule's line on the page.
    fn rule(&mut self) -> Fallible<Entry> {
        Ok(setting(&self.settings.latest(), APPROVAL)
            .ok_or("the rule is not listed")?
            .clone())
    }

    /// Waits until the chat goes by `changes`, and until the keeper's
    /// own list after the change shows the engine holding `written` for
    /// the rule. The page has the new value before that list: how the
    /// value reads is the keeper's to say, and tells the two apart.
    async fn goes_by(&mut self, changes: Changes, written: &str) -> Outcome {
        said(&mut self.said, "the changed rule", |view| {
            view.changes == Some(changes)
        })
        .await?;
        shown(&mut self.settings, "the changed value", |view| {
            setting(view, APPROVAL).is_some_and(|entry| {
                entry.value.as_deref() == Some(written) && *entry.shown == *changes.label()
            })
        })
        .await?;
        Ok(())
    }

    fn submit(&mut self, text: &str) {
        self.chat.send(ChatIntent::Submit {
            text: text.to_owned(),
        });
        self.turns += 1;
    }

    /// Waits for the turn that was asked for to end.
    async fn settled(&mut self) -> Fallible<ChatView> {
        let turns = self.turns;
        said(&mut self.said, "the answer", |view| {
            view.live.is_none() && view.settled.len() == turns * 2
        })
        .await
    }

    /// Asks the chat a question and waits for the turn to end with no
    /// question having been put to the person.
    async fn ask_unasked(&mut self, text: &str) -> Fallible<ChatView> {
        self.submit(text);
        let turns = self.turns;
        said(&mut self.said, "the answer, with no question", |view| {
            assert!(
                question(view).is_none(),
                "the person was asked where changes are refused"
            );
            view.live.is_none() && view.settled.len() == turns * 2
        })
        .await
    }

    /// Asks the chat a question and waits until the model's call is put
    /// to the person.
    async fn ask_until_asked(&mut self, text: &str) -> Fallible<ApprovalId> {
        self.submit(text);
        let view = said(&mut self.said, "the question about the call", |view| {
            question(view).is_some()
        })
        .await?;
        question(&view).ok_or_else(|| "no question".into())
    }

    fn reply(&self, approval: &ApprovalId, answer: Answer) {
        self.chat.send(ChatIntent::Answer {
            approval: approval.clone(),
            answer,
        });
    }

    /// Waits until everyone who listens to the engine has been told of
    /// what the keeper announced so far.
    async fn told(&self) -> Outcome {
        let broker = self
            .engine
            .config_keeper()
            .broker()
            .cloned()
            .ok_or("the engine's actors have a broker")?;
        broker.ask_with_timeout(FlushBroadcasts, PATIENCE).await?;
        Ok(())
    }
}

/// The question that is up and takes an answer.
fn question(view: &ChatView) -> Option<ApprovalId> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .find_map(|tool| match &tool.consent {
            Consent::Asking {
                approval,
                open: true,
                ..
            } => Some(approval.clone()),
            _ => None,
        })
}

/// What the model was last told about its calls.
fn last_results(model: &MockServer) -> Vec<String> {
    model
        .requests()
        .last()
        .map(|request| {
            tool_results(request)
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_is_told_the_windows_rule_and_never_the_files() -> Outcome {
    // What the file says, what the engine is told, and what the window does.
    for (in_file, told, does) in [
        ("", "\"ask\"", Changes::Ask),
        ("approval = \"ask\"\n", "\"ask\"", Changes::Ask),
        // A file that says auto is handed on as ask: the window asks.
        ("approval = \"auto\"\n", "\"ask\"", Changes::Ask),
        ("approval = \"deny\"\n", "\"deny\"", Changes::Refuse),
    ] {
        let rig = Rig::start().await?;
        // Another of the command's settings stands beside it in the file.
        rig.write(&format!("[cli]\n{in_file}agents_md = false\n"))?;
        let mut page = rig.open(Origin::Own).await?;

        let rule = page.rule()?;
        assert_eq!(rule.value.as_deref(), Some(told), "{in_file:?}");
        assert_eq!(page.said.latest().changes, Some(does), "{in_file:?}");
        assert!(
            matches!(page.engine.tools(), Tools::On { changes, .. } if changes == does),
            "{in_file:?}: {:?}",
            page.engine.tools()
        );
        // The window offers to change it, to ask or deny and nothing else.
        assert_eq!(
            offer(&rule, &page.said.latest().answers, &page.engine.tools()),
            Offer::Choose
        );
        let Takes::OneOf(choices) = &rule.takes else {
            return Err(format!("the rule takes {:?}", rule.takes).into());
        };
        let words: Vec<&str> = choices.iter().map(|choice| &*choice.word).collect();
        assert_eq!(words, ["ask", "deny"]);
        assert!(choices.iter().all(|choice| !choice.means.is_empty()));
        // What the file says and what the window does are the same at the
        // next start as now, so no next start is named.
        assert_eq!(rule.next, None, "{in_file:?}");
        // The rest of the command's settings stays out of the engine: it
        // lists its default for one the file sets.
        let agents = setting(&page.settings.latest(), "cli.agents_md")
            .ok_or("cli.agents_md is not listed")?
            .clone();
        assert_eq!(&*agents.source, "default", "{agents:?}");
        assert!(
            settings::here(&agents, &page.said.latest().answers, &page.engine.tools()).is_some()
        );

        page.engine.shutdown().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn deny_from_the_page_refuses_the_next_call_and_asks_nobody() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("")?;
    let before = rig.written()?;
    let mut page = rig.open(Origin::Own).await?;

    // Stricter needs no word.
    page.choose("deny", Keep::ThisRun);
    assert_eq!(page.answered().await?, Standing::Made { note: None });
    page.goes_by(Changes::Refuse, "\"deny\"").await?;

    page.ask_unasked("Write the note.").await?;

    assert!(!rig.note().exists(), "a refused call wrote the file");
    let results = last_results(&rig.model);
    assert!(
        results.iter().any(|result| result.contains(BY_MODE)),
        "{results:?}"
    );
    // For this chat only: the file is as it was, and the page says what
    // the next start has.
    assert_eq!(rig.written()?, before);
    let next = page.rule()?.next.ok_or("no next start is named")?;
    assert_eq!(&*next.shown, "asks before changes");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn going_back_to_asking_waits_for_the_word_the_person_types() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("[cli]\napproval = \"deny\"\n")?;
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(page.said.latest().changes, Some(Changes::Refuse));

    // Looser is held, and nothing changes while it is.
    let held = page.held("ask", Keep::ThisRun).await?;
    assert!(!held.means.shown().is_empty());
    page.told().await?;
    assert_eq!(page.said.latest().changes, Some(Changes::Refuse));
    assert_eq!(page.rule()?.value.as_deref(), Some("\"deny\""));

    assert_eq!(page.go_ahead(&held).await?, Standing::Made { note: None });
    page.goes_by(Changes::Ask, "\"ask\"").await?;

    // The window asks, and a yes lets the call run.
    let approval = page.ask_until_asked("Write the note.").await?;
    assert!(!rig.note().exists(), "the call ran before the answer");
    page.reply(&approval, Answer::Yes);
    page.settled().await?;
    assert_eq!(std::fs::read_to_string(rig.note())?, "written");
    // For this chat only: the file still refuses, and the page says so.
    assert_eq!(rig.read(Origin::Own)?, Changes::Refuse);
    let next = page.rule()?.next.ok_or("no next start is named")?;
    assert_eq!(&*next.shown, "refuses changes");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_auto_that_reaches_the_engine_by_another_road_still_asks() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("")?;
    let mut page = rig.open(Origin::Own).await?;
    let keeper = page.engine.config_keeper().clone();
    let auto =
        |by| ChangeSettings::for_this_run([SettingChange::set(["cli", "approval"], "auto")], by);

    // The page itself never asks for it.
    page.choose("auto", Keep::ThisRun);
    assert!(matches!(page.answered().await?, Standing::Refused(_)));
    assert_eq!(page.rule()?.value.as_deref(), Some("\"ask\""));

    // Another front end, in a person's name, with the keeper's word.
    let outcome = keeper
        .ask_with_timeout(auto(Caller::Person), PATIENCE)
        .await?;
    let SettingsOutcome::Held { ticket, word, .. } = outcome else {
        return Err(format!("the keeper did not hold auto: {outcome:?}").into());
    };
    let outcome = keeper
        .ask_with_timeout(ConfirmChange { ticket, word }, PATIENCE)
        .await?;
    assert!(
        matches!(outcome, SettingsOutcome::Changed { .. }),
        "{outcome:?}"
    );
    shown(&mut page.settings, "auto in the engine's list", |view| {
        setting(view, APPROVAL).is_some_and(|entry| entry.value.as_deref() == Some("\"auto\""))
    })
    .await?;
    page.told().await?;

    // The engine holds auto. The window asks all the same, and says so.
    assert_eq!(page.said.latest().changes, Some(Changes::Ask));
    let rule = page.rule()?;
    let here = settings::here(&rule, &page.said.latest().answers, &page.engine.tools())
        .ok_or("nothing said")?;
    assert!(here.contains("auto is not followed here"), "{here}");
    let approval = page.ask_until_asked("Write the note.").await?;
    assert!(!rig.note().exists(), "the call ran without a question");
    page.reply(&approval, Answer::No);
    page.settled().await?;
    assert!(!rig.note().exists());

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_on_screen_stays_for_the_person_when_deny_arrives() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("")?;
    let mut page = rig.open(Origin::Own).await?;

    let approval = page.ask_until_asked("Write the note.").await?;

    page.choose("deny", Keep::ThisRun);
    assert_eq!(page.answered().await?, Standing::Made { note: None });
    page.goes_by(Changes::Refuse, "\"deny\"").await?;

    // The question is still theirs, and their yes still counts.
    assert_eq!(question(&page.said.latest()), Some(approval.clone()));
    page.reply(&approval, Answer::Yes);
    page.settled().await?;
    assert_eq!(std::fs::read_to_string(rig.note())?, "written");

    // The next call is refused without a question.
    std::fs::remove_file(rig.note())?;
    page.ask_unasked("Write it again.").await?;
    assert!(!rig.note().exists(), "a refused call wrote the file");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_deny_is_what_the_next_start_reads() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("[cli]\nagents_md = false\n")?;
    let mut page = rig.open(Origin::Own).await?;

    page.choose("deny", Keep::Saved);
    assert_eq!(page.answered().await?, Standing::Made { note: None });
    page.goes_by(Changes::Refuse, "\"deny\"").await?;
    // Now and at the next start are the same, so none is named.
    assert_eq!(page.rule()?.next, None);
    page.engine.shutdown().await?;

    // The app's own file has it, next to what was there.
    let written = rig.written()?;
    assert!(written.contains("approval = \"deny\""), "{written}");
    assert!(written.contains("agents_md = false"), "{written}");
    assert_eq!(rig.read(Origin::Own)?, Changes::Refuse);

    // The next start refuses from its first call on.
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(page.said.latest().changes, Some(Changes::Refuse));
    assert_eq!(page.rule()?.value.as_deref(), Some("\"deny\""));
    page.ask_unasked("Write the note.").await?;
    assert!(!rig.note().exists(), "a refused call wrote the file");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_that_refuses_changes_refuses_the_tools_it_lists_too() -> Outcome {
    // The list alone would run `write_file` without a question.
    let rig = Rig::start().await?;
    rig.write("[tool_policy]\nallow = [\"write_file\"]\n\n[cli]\napproval = \"deny\"\n")?;
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(page.said.latest().changes, Some(Changes::Refuse));

    page.ask_unasked("Write the note.").await?;
    assert!(!rig.note().exists(), "a refused call wrote the file");
    let told = last_results(&rig.model);
    assert!(
        told.iter().any(|result| result.contains(BY_MODE)),
        "{told:?}"
    );
    page.engine.shutdown().await?;

    // Without the refusal, the list is the person's yes in writing.
    rig.write("[tool_policy]\nallow = [\"write_file\"]\n")?;
    let mut page = rig.open(Origin::Own).await?;
    assert_eq!(page.said.latest().changes, Some(Changes::AsListed));
    page.ask_unasked("Write the note.").await?;
    assert!(rig.note().exists(), "a listed tool did not run");
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_began_with_a_refusal_goes_over_to_the_setups_list() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("[tool_policy]\nallow = [\"write_file\"]\n\n[cli]\napproval = \"deny\"\n")?;
    let mut page = rig.open(Origin::Own).await?;
    let held = page.held("ask", Keep::ThisRun).await?;
    assert_eq!(page.go_ahead(&held).await?, Standing::Made { note: None });

    // The window says what the engine does now: the list is the person's
    // yes in writing.
    said(&mut page.said, "the changed rule", |view| {
        view.changes == Some(Changes::AsListed)
    })
    .await?;
    page.ask_unasked("Write the note.").await?;
    assert_eq!(std::fs::read_to_string(rig.note())?, "written");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_starts_again_goes_on_refusing() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("")?;
    let mut page = rig.open(Origin::Own).await?;
    page.choose("deny", Keep::ThisRun);
    assert_eq!(page.answered().await?, Standing::Made { note: None });
    page.goes_by(Changes::Refuse, "\"deny\"").await?;

    // The session ends, and its supervisor starts another.
    let mut session = page.engine.session();
    let previous = session.wait_running().await?;
    let next = session.status().generation().next();
    previous.stop().await?;
    tokio::time::timeout(PATIENCE, session.wait_generation(next)).await??;
    session.wait_running().await?;

    assert_eq!(page.said.latest().changes, Some(Changes::Refuse));
    page.ask_unasked("Write the note.").await?;
    assert!(!rig.note().exists(), "a refused call wrote the file");

    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_set_in_the_window_holds_for_the_tools_the_setup_lists() -> Outcome {
    let rig = Rig::start().await?;
    rig.write("[tool_policy]\nallow = [\"write_file\"]\n")?;
    let mut page = rig.open(Origin::Own).await?;
    let rule = page.rule()?;
    assert!(matches!(&rule.takes, Takes::OneOf(choices) if choices.len() == 2));
    assert_eq!(
        offer(&rule, &page.said.latest().answers, &page.engine.tools()),
        Offer::Choose
    );

    // The list alone runs the tool without a question.
    page.ask_unasked("Write the note.").await?;
    assert_eq!(std::fs::read_to_string(rig.note())?, "written");
    std::fs::remove_file(rig.note())?;

    page.choose("deny", Keep::ThisRun);
    assert_eq!(page.answered().await?, Standing::Made { note: None });
    page.goes_by(Changes::Refuse, "\"deny\"").await?;
    page.ask_unasked("Write it again.").await?;
    assert!(!rig.note().exists(), "a refused call wrote the file");
    page.engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rule_is_not_offered_where_the_model_has_no_tools() -> Outcome {
    // Nothing would be seen to count.
    let rig = Rig::start().await?;
    rig.write("")?;
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file: rig.file(),
    }])
    .map_err(|problem| format!("{problem:?}"))?;
    let Opened {
        engine, mut bridge, ..
    } = engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    let mut feed = engine.settings();
    let view = shown(&mut feed, "the keeper's list", |view| {
        view.listing == Listing::Listed
    })
    .await?;
    let rule = setting(&view, APPROVAL).ok_or("the rule is not listed")?;
    assert_eq!(
        offer(rule, &bridge.feed.latest().answers, &engine.tools()),
        Offer::Nothing
    );
    assert_eq!(bridge.feed.latest().changes, None);
    engine.shutdown().await?;
    Ok(())
}
