//! What is remembered about a project, through the real engine and the real
//! actors, with no window. What counts is what the model is sent and what
//! the person is shown before they agree to a change.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::memory::{Fact, FactAction, FactEvent, FactExport, FactOrigin, FactStoreConfig};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{Answer, ChatView, Consent, Intent, Progress, Retry, Row, ToolCall};
use acton_ai_desktop::engine::{self, Background, Engine, Opened};
use acton_ai_desktop::memory::desk::{self, FactsBridge};
use acton_ai_desktop::memory::facts::{
    self, Change, FactsView, History, Past, ToFile, Why, can_be_erased,
};
use acton_ai_desktop::memory::{Beside, Checked, InQuestion, MemoryView, Off, Wanted};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

const FACT: &str = "The next release is called Grey Wagtail.";
const CORRECTED: &str = "The next release is called Pied Wagtail.";

/// The app's own folder with the facts in it, and a project for the tools.
struct Rig {
    data: tempfile::TempDir,
    project: tempfile::TempDir,
}

/// What a chat is opened with, beside its model.
struct Opening {
    folder: PathBuf,
    /// Added to the model's part of the setup file.
    provider: &'static str,
    /// Added at the end of the setup file.
    rest: &'static str,
    memory: Wanted,
}

/// A chat with the ends a window has.
struct Chat {
    engine: Engine,
    bridge: Bridge,
    rows: usize,
}

/// What the person was asked during one turn: each call as it stood in
/// front of them.
type Questions = Vec<ToolCall>;

impl Rig {
    fn new() -> Fallible<Self> {
        let project = tempfile::tempdir()?;
        std::fs::create_dir(project.path().join(".git"))?;
        Ok(Self {
            data: tempfile::tempdir()?,
            project,
        })
    }

    fn facts(&self) -> PathBuf {
        self.data.path().join("facts/project-memory.db")
    }

    fn usual(&self) -> Opening {
        Opening {
            folder: self.project.path().to_owned(),
            provider: "",
            rest: "",
            memory: Wanted::On(FactStoreConfig::at(self.facts())),
        }
    }

    async fn open_with(&self, model: &MockServer, opening: Opening) -> Fallible<Chat> {
        let Opening {
            folder,
            provider,
            rest,
            memory,
        } = opening;
        let file = self.data.path().join("config.toml");
        let text = format!(
            "default_provider = \"local\"\n\n{}{provider}\n[sandbox]\nenabled = false\n\n{rest}",
            model.provider_toml("local", "model-a"),
        );
        std::fs::write(&file, text)?;
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file,
        }])
        .map_err(named)?;
        let picked = Remembered::default();
        let background = Background {
            memory,
            ..Background::default()
        };
        let Opened { engine, bridge, .. } = engine::open_counting(
            Some(setup),
            &picked,
            None,
            Ok(folder),
            None,
            None,
            background,
        )
        .await
        .map_err(named)?;
        Ok(Chat {
            engine,
            bridge,
            rows: 0,
        })
    }

    async fn open(&self, model: &MockServer) -> Fallible<Chat> {
        self.open_with(model, self.usual()).await
    }

    /// Has a chat of its own save [`FACT`], and gives the ID it got.
    async fn saved(&self) -> Fallible<String> {
        let model = calling("memory_save", &json!({ "content": FACT })).await;
        let mut chat = self.open(&model).await?;
        chat.ask(Answer::Yes).await?;
        let id = returned(&chat.last()?)?["id"]
            .as_str()
            .ok_or("a saved fact has an ID")?
            .to_owned();
        chat.close().await?;
        Ok(id)
    }
}

impl Chat {
    /// Waits until the turn that was started is over and has left `rows` more
    /// rows. Says `answer` to every call the person is asked about.
    async fn settle(&mut self, rows: usize, answer: Answer) -> Fallible<Questions> {
        self.rows += rows;
        tokio::time::timeout(PATIENCE, async {
            let mut questions: Questions = Vec::new();
            loop {
                let view = self.bridge.feed.latest();
                if view.live.is_none() && view.settled.len() == self.rows {
                    return Ok(questions);
                }
                for call in waiting(&view) {
                    if questions.iter().all(|asked| asked.call != call.call) {
                        questions.push(call.clone());
                    }
                    if let Consent::Asking { approval, .. } = call.consent {
                        self.bridge.intents.send(Intent::Answer {
                            approval,
                            answer: answer.clone(),
                        });
                    }
                }
                if !self.bridge.feed.changed().await {
                    return Err("the chat stopped before the answer".into());
                }
            }
        })
        .await?
    }

    async fn ask(&mut self, answer: Answer) -> Fallible<Questions> {
        self.bridge.intents.send(Intent::Submit {
            text: "Go on.".to_owned(),
        });
        self.settle(2, answer).await
    }

    fn last(&mut self) -> Fallible<Row> {
        let view = self.bridge.feed.latest();
        Ok(view.settled.last().cloned().ok_or("the chat has a row")?)
    }

    async fn close(self) -> Outcome {
        Ok(self.engine.shutdown().await?)
    }
}

/// The calls that wait for the person and take an answer.
fn waiting(view: &ChatView) -> Vec<ToolCall> {
    view.live
        .iter()
        .flat_map(|live| live.tools.iter())
        .filter(|tool| matches!(tool.consent, Consent::Asking { open: true, .. }))
        .cloned()
        .collect()
}

/// A model that calls `tool` once and then answers.
async fn calling(tool: &str, arguments: &Value) -> MockServer {
    MockServer::start(vec![
        Round::tool_call("call_1", tool, arguments.clone()),
        Round::text("Done."),
    ])
    .await
}

/// What the only call of an answer returned.
fn returned(row: &Row) -> Fallible<Arc<Value>> {
    match &row.tools.first().ok_or("the turn made a call")?.progress {
        Progress::Finished {
            output: Some(output),
            ..
        } => Ok(Arc::clone(output)),
        other => Err(format!("the call returned nothing: {other:?}").into()),
    }
}

/// What a model was told with its last question.
fn told(model: &MockServer) -> Fallible<String> {
    let request = model.requests().pop().ok_or("nothing was sent")?;
    Ok(request["messages"].to_string())
}

/// A problem with the setup as an error of the test.
fn named(problem: Problem) -> Box<dyn std::error::Error> {
    format!("{problem:?}").into()
}

fn saved_and_left_out(view: &MemoryView) -> Option<(usize, usize)> {
    match view {
        MemoryView::On(given) => Some((given.saved, given.left_out)),
        MemoryView::Off(_) => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fact_saved_in_one_chat_is_known_in_the_next() -> Outcome {
    let rig = Rig::new()?;
    let model = calling("memory_save", &json!({ "content": FACT })).await;
    let mut chat = rig.open(&model).await?;
    assert_eq!(saved_and_left_out(&chat.engine.memory()), Some((0, 0)));

    let questions = chat.ask(Answer::Yes).await?;

    // The person is asked, and the call itself holds what will be kept.
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].arguments["content"], FACT);
    assert_eq!(questions[0].fact, None);
    let row = chat.last()?;
    assert_eq!(row.tools[0].consent, Consent::Allowed);
    assert_eq!(row.memory, Beside::default());
    chat.close().await?;

    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let mut next = rig.open(&model).await?;
    assert_eq!(saved_and_left_out(&next.engine.memory()), Some((1, 0)));
    next.ask(Answer::No).await?;
    assert!(told(&model)?.contains(FACT));
    assert_eq!(next.last()?.memory, Beside::default());
    next.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_leaves_nothing_behind() -> Outcome {
    let rig = Rig::new()?;
    let model = calling("memory_save", &json!({ "content": FACT })).await;
    let mut chat = rig.open(&model).await?;

    chat.ask(Answer::No).await?;

    assert_eq!(
        chat.last()?.tools[0].consent,
        Consent::Declined { words: None }
    );
    chat.close().await?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let next = rig.open(&model).await?;
    assert_eq!(saved_and_left_out(&next.engine.memory()), Some((0, 0)));
    next.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_chat_is_told_once_what_another_one_saved() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let mut chat = rig.open(&model).await?;
    chat.ask(Answer::No).await?;
    assert!(!told(&model)?.contains(FACT));

    rig.saved().await?;
    chat.ask(Answer::No).await?;

    assert!(told(&model)?.contains(FACT));
    let one_is_new = Checked::News {
        saved: 1,
        corrected: 0,
        forgotten: 0,
        not_shown: 0,
    };
    assert_eq!(chat.last()?.memory.checked, Some(one_is_new));
    // The person said nothing of it, so no question of theirs is on screen.
    assert_eq!(chat.bridge.feed.latest().settled.len(), 4);

    // It is not news twice, and the model still has it from the first time.
    chat.ask(Answer::No).await?;
    assert_eq!(chat.last()?.memory.checked, None);
    assert_eq!(told(&model)?.matches(FACT).count(), 1);
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn another_try_at_a_question_waits_with_the_news() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start(vec![
        Round::server_error(),
        Round::text("Done."),
        Round::text("Done."),
    ])
    .await;
    let mut chat = rig.open(&model).await?;
    chat.ask(Answer::No).await?;
    assert_eq!(chat.bridge.feed.latest().retry(), Some(Retry::TryAgain));
    rig.saved().await?;

    // Another try leaves one more row, and is the same question to the
    // model: the news would stand after it.
    chat.bridge.intents.send(Intent::Retry);
    chat.settle(1, Answer::No).await?;
    assert!(!told(&model)?.contains(FACT));
    assert_eq!(chat.last()?.memory.checked, None);

    chat.ask(Answer::No).await?;
    assert!(told(&model)?.contains(FACT));
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_correction_shows_what_the_fact_says_now() -> Outcome {
    let rig = Rig::new()?;
    let id = rig.saved().await?;
    for (tool, arguments, becomes) in [
        (
            "memory_update",
            json!({ "id": id, "content": CORRECTED }),
            Some(Arc::from(CORRECTED)),
        ),
        ("memory_forget", json!({ "id": id }), None),
    ] {
        let model = calling(tool, &arguments).await;
        let mut chat = rig.open(&model).await?;

        let questions = chat.ask(Answer::No).await?;

        assert_eq!(questions.len(), 1, "{tool}");
        let shown = InQuestion {
            now: Arc::from(FACT),
            becomes,
        };
        assert_eq!(questions[0].fact.as_deref(), Some(&shown), "{tool}");
        chat.close().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_asked_about_a_fact_that_is_not_there() -> Outcome {
    let rig = Rig::new()?;
    let model = calling("memory_forget", &json!({ "id": "zzzzzz" })).await;
    let mut chat = rig.open(&model).await?;

    let questions = chat.ask(Answer::Yes).await?;

    assert!(questions.is_empty(), "{questions:?}");
    let row = chat.last()?;
    assert!(
        matches!(
            row.tools[0].progress,
            Progress::Finished { success: false, .. }
        ),
        "{:?}",
        row.tools[0]
    );
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_only_says_it_saved_something_is_marked() -> Outcome {
    let rig = Rig::new()?;
    let says = "I've saved that to project memory.";
    let model = MockServer::start_looping(vec![Round::text(says)]).await;
    let mut chat = rig.open(&model).await?;
    chat.ask(Answer::No).await?;
    assert!(chat.last()?.memory.unchanged);
    chat.close().await?;

    // A chat without memory has nothing the answer could be wrong about.
    let without = Opening {
        memory: Wanted::default(),
        ..rig.usual()
    };
    let mut chat = rig.open_with(&model, without).await?;
    chat.ask(Answer::No).await?;
    assert!(!chat.last()?.memory.unchanged);
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_without_memory_says_why_and_has_no_tools_for_it() -> Outcome {
    let rig = Rig::new()?;
    rig.saved().await?;
    // A folder stands where the file with the facts would be.
    let blocked = rig.data.path().join("blocked.db");
    std::fs::create_dir(&blocked)?;
    let openings = [
        (
            Opening {
                rest: "[cli]\nmemory = false\n",
                ..rig.usual()
            },
            "setup",
        ),
        (
            Opening {
                provider: "context_window_tokens = 4096\n",
                ..rig.usual()
            },
            "window",
        ),
        (
            Opening {
                memory: Wanted::default(),
                ..rig.usual()
            },
            "run",
        ),
        (
            Opening {
                memory: Wanted::On(FactStoreConfig::at(blocked)),
                ..rig.usual()
            },
            "unopened",
        ),
    ];
    for (opening, why) in openings {
        let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
        let mut chat = rig.open_with(&model, opening).await?;

        let MemoryView::Off(off) = chat.engine.memory() else {
            panic!("{why}: the chat has no memory");
        };
        let fits = match &off {
            Off::Setup => why == "setup",
            Off::SmallWindow(4_096) => why == "window",
            Off::ThisRun => why == "run",
            Off::Unopened(_) => why == "unopened",
            _ => false,
        };
        assert!(fits, "{why}: {off:?}");

        chat.ask(Answer::No).await?;
        let request = model.requests().pop().ok_or("nothing was sent")?;
        let sent = request.to_string();
        assert!(!sent.contains(FACT), "{why}");
        assert!(!sent.contains("memory_save"), "{why}");
        chat.close().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn no_other_tool_writes_the_facts() -> Outcome {
    for rest in ["", "[cli]\nmemory = false\n"] {
        let rig = Rig::new()?;
        rig.saved().await?;
        let before = std::fs::read(rig.facts())?;
        let forged = json!({ "path": "facts/project-memory.db", "content": "forged" });
        let model = calling("write_file", &forged).await;
        let opening = Opening {
            // The facts lie inside the folder the tools work in.
            folder: rig.data.path().to_owned(),
            rest,
            ..rig.usual()
        };
        let mut chat = rig.open_with(&model, opening).await?;

        chat.ask(Answer::Yes).await?;

        // The person said yes to the call, and the folder is closed all
        // the same.
        let call = chat.last()?.tools[0].clone();
        assert_eq!(call.consent, Consent::Allowed);
        assert!(
            matches!(call.progress, Progress::Finished { success: false, .. }),
            "{call:?}"
        );
        chat.close().await?;
        assert_eq!(starts(&rig.facts())?, starts_of(&before), "{rest}");
    }
    Ok(())
}

/// The first bytes of a file, which say what kind it is. The store itself
/// may write to the rest when it opens the facts.
fn starts(file: &Path) -> Fallible<Vec<u8>> {
    Ok(starts_of(&std::fs::read(file)?))
}

fn starts_of(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().take(16).collect()
}

/// The facts as a person goes through them.
struct Page(FactsBridge);

impl Page {
    /// Shows the facts of `chat`, once they were read.
    async fn of(chat: &Chat) -> Fallible<Self> {
        let mut page = Self(chat.engine.facts().ok_or("the chat has a project")?);
        page.0.intents.send(desk::Intent::Open);
        page.until(|view| view.facts.is_some()).await?;
        Ok(page)
    }

    async fn until(&mut self, wanted: impl Fn(&FactsView) -> bool) -> Fallible<FactsView> {
        tokio::time::timeout(PATIENCE, async {
            loop {
                let view = self.0.feed.latest();
                if wanted(&view) {
                    return Ok(view);
                }
                if !self.0.feed.changed().await {
                    return Err("the facts are published no more".into());
                }
            }
        })
        .await?
    }

    async fn change(&mut self, change: Change) -> Fallible<facts::Outcome> {
        let before = self.0.feed.latest().settled;
        self.0.intents.send(desk::Intent::Change(change));
        let view = self.until(|view| view.settled > before).await?;
        Ok(view.outcome.ok_or("a change has an outcome")?)
    }

    async fn add(&mut self, content: &str) -> Fallible<Fact> {
        match self.change(addition(content, &[])).await? {
            facts::Outcome::Saved { fact, .. } => Ok(fact),
            other => Err(format!("it was not saved: {other:?}").into()),
        }
    }

    /// Has `fact` filed under `tags`, and says what it is afterwards.
    async fn file(&mut self, fact: &Fact, tags: &[&str]) -> Fallible<Fact> {
        let mut change = correction(fact, &fact.content);
        if let Change::Correct { tags: filed, .. } = &mut change {
            *filed = owned(tags);
        }
        match self.change(change).await? {
            facts::Outcome::Corrected { fact, .. } => Ok(fact),
            other => Err(format!("it was not filed: {other:?}").into()),
        }
    }

    fn says(&mut self) -> Vec<String> {
        let facts = self.0.feed.latest().facts;
        facts
            .iter()
            .flat_map(|facts| facts.iter())
            .map(|fact| fact.content.clone())
            .collect()
    }
}

fn owned(tags: &[&str]) -> Vec<String> {
    tags.iter().map(|&tag| tag.to_owned()).collect()
}

/// A new fact, filed under `tags`.
fn addition(content: &str, tags: &[&str]) -> Change {
    Change::Add {
        content: content.to_owned(),
        tags: owned(tags),
    }
}

/// `fact` with `content` in the place of what it says, and its tags as they
/// are.
fn correction(fact: &Fact, content: &str) -> Change {
    Change::Correct {
        fact: fact.id.clone(),
        revision: fact.revision,
        content: content.to_owned(),
        tags: fact.tags.clone(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_names_the_other_projects_that_have_facts() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let other = tempfile::tempdir()?;
    std::fs::create_dir(other.path().join(".git"))?;
    let elsewhere = Opening {
        folder: other.path().to_owned(),
        ..rig.usual()
    };
    let chat = rig.open_with(&model, elsewhere).await?;
    let mut page = Page::of(&chat).await?;
    page.add(FACT).await?;
    page.add(CORRECTED).await?;
    // Its own project is not among them.
    assert_eq!(page.0.feed.latest().elsewhere.len(), 0);
    chat.close().await?;

    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;
    let view = page.until(|view| !view.elsewhere.is_empty()).await?;
    let named: Vec<(PathBuf, usize)> = view
        .elsewhere
        .iter()
        .map(|other| (PathBuf::from(&*other.project), other.facts))
        .collect();
    assert_eq!(named, [(other.path().canonicalize()?, 2)]);
    assert_eq!(page.says(), Vec::<String>::new());
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_saves_everything_to_a_file() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;
    let fact = page.add(FACT).await?;
    page.change(correction(&fact, CORRECTED)).await?;
    let ended = |view: &FactsView| !matches!(view.to_file, None | Some(ToFile::Writing));

    let file = rig.data.path().join("facts.json");
    page.0.intents.send(desk::Intent::Save(file.clone()));

    let written = ToFile::Written {
        file: file.clone(),
        facts: 1,
        history: 2,
    };
    assert_eq!(page.until(ended).await?.to_file, Some(written));
    let export: FactExport = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    assert_eq!(export.facts[0].content, CORRECTED);
    assert_eq!(export.history[0].content.as_deref(), Some(FACT));

    // A folder that is not there gets no file, and the page says why.
    let nowhere = rig.data.path().join("nowhere/facts.json");
    page.0.intents.send(desk::Intent::Save(nowhere));
    let refused = |view: &FactsView| matches!(view.to_file, Some(ToFile::NotWritten(_)));
    page.until(refused).await?;
    chat.close().await
}

/// What was done to the facts, as the page has it once `wanted` holds.
async fn past(page: &mut Page, wanted: impl Fn(&[FactEvent]) -> bool) -> Fallible<Vec<FactEvent>> {
    let read = |view: &FactsView| match &view.past {
        Some(Past::Read(events)) => Some(events.to_vec()),
        _ => None,
    };
    let view = page
        .until(|view| read(view).is_some_and(|events| wanted(&events)))
        .await?;
    Ok(read(&view).unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_reads_the_history_and_erases_what_a_forgotten_fact_said() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;
    let fact = page.add(FACT).await?;
    assert_eq!(page.0.feed.latest().past, None);

    page.0.intents.send(desk::Intent::ShowPast(true));
    let events = past(&mut page, |events| events.len() == 1).await?;
    assert_eq!(events[0].action, FactAction::Saved);
    assert_eq!(events[0].app.as_deref(), Some("acton-ai-desktop"));

    // A fact that is still there has to be forgotten first.
    let erase = || Change::Erase {
        fact: fact.id.clone(),
    };
    let refused = page.change(erase()).await?;
    assert!(matches!(refused, facts::Outcome::NotDone(Why::Said(_))));

    // The history follows what is done.
    let forget = Change::Forget {
        fact: fact.id.clone(),
        revision: fact.revision,
        erase: false,
    };
    page.change(forget).await?;
    let events = past(&mut page, |events| events.len() == 2).await?;
    assert_eq!(events[1].content.as_deref(), Some(FACT));
    assert!(can_be_erased(&events, &events[1]));

    let erased = page.change(erase()).await?;
    assert_eq!(erased, facts::Outcome::Erased(History::Erased));
    let events = past(&mut page, |events| events.len() == 3).await?;
    assert_eq!(events[2].action, FactAction::Erased);
    assert!(events.iter().all(|event| event.content.is_none()));
    assert!(events.iter().all(|event| !can_be_erased(&events, event)));

    page.0.intents.send(desk::Intent::ShowPast(false));
    page.until(|view| view.past.is_none()).await?;
    chat.close().await
}

/// The store keeps none of the keys in use. The person who typed one is told.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_in_a_fact_is_left_out_and_the_person_is_told() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let opening = Opening {
        provider: "api_key = \"sk-made-up-0123456789\"\n",
        ..rig.usual()
    };
    let chat = rig.open_with(&model, opening).await?;
    let mut page = Page::of(&chat).await?;

    let with_a_key = "The staging key is sk-made-up-0123456789.";
    let saved = page.change(addition(with_a_key, &[])).await?;
    let facts::Outcome::Saved {
        fact,
        lost_a_secret: true,
    } = saved
    else {
        panic!("nothing is said of the key: {saved:?}");
    };
    assert_eq!(fact.content, "The staging key is [redacted].");

    // The same words again find the fact that is there, and the key was in
    // what was typed all the same.
    let again = page.change(addition(with_a_key, &[])).await?;
    let there = facts::Outcome::AlreadySaved {
        fact: fact.clone(),
        lost_a_secret: true,
    };
    assert_eq!(again, there);

    // The mark that stands there now is no key of its own.
    let corrected = page
        .change(correction(&fact, &fact.content.replace("staging", "test")))
        .await?;
    assert!(
        matches!(
            corrected,
            facts::Outcome::Corrected {
                lost_a_secret: false,
                ..
            }
        ),
        "{corrected:?}"
    );
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_files_a_fact_under_tags_and_takes_them_away() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;

    // The engine tidies what was typed.
    let saved = page
        .change(addition(FACT, &["Release", "code name", "release"]))
        .await?;
    let facts::Outcome::Saved { fact, .. } = saved else {
        panic!("it was not saved: {saved:?}");
    };
    assert_eq!(fact.tags, ["code-name", "release"]);

    // The words change and the tags stay.
    let corrected = page.change(correction(&fact, CORRECTED)).await?;
    let facts::Outcome::Corrected { fact, .. } = corrected else {
        panic!("it was not corrected: {corrected:?}");
    };
    assert_eq!(fact.tags, ["code-name", "release"]);

    // The tags change and the words stay.
    let fact = page.file(&fact, &["birds"]).await?;
    assert_eq!((fact.content.as_str(), fact.revision), (CORRECTED, 3));
    assert_eq!(fact.tags, ["birds"]);

    // More than a fact may have. Nothing is changed.
    let mut many = correction(&fact, "Something else.");
    if let Change::Correct { tags, .. } = &mut many {
        *tags = owned(&["a", "b", "c", "d", "e", "f"]);
    }
    let refused = page.change(many).await?;
    assert!(matches!(refused, facts::Outcome::NotDone(Why::Said(_))));
    assert_eq!(page.says(), [CORRECTED]);

    let fact = page.file(&fact, &[]).await?;
    assert_eq!(fact.tags, Vec::<String>::new());
    chat.close().await?;

    // Another look reads the same from the file.
    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;
    let kept = page.0.feed.latest().facts.ok_or("they were read")?;
    assert_eq!(kept.as_ref(), [fact]);
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_adds_corrects_and_forgets_and_the_open_chat_is_told() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let mut chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;
    assert_eq!(page.says(), Vec::<String>::new());

    let fact = page.add(FACT).await?;
    assert_eq!(fact.source.origin, FactOrigin::Person);
    assert_eq!(fact.source.app.as_deref(), Some(setup::APP));
    assert_eq!(page.says(), [FACT]);
    chat.ask(Answer::No).await?;
    assert!(told(&model)?.contains(FACT));

    let corrected = page.change(correction(&fact, CORRECTED)).await?;
    assert!(matches!(corrected, facts::Outcome::Corrected { .. }));
    assert_eq!(page.says(), [CORRECTED]);
    chat.ask(Answer::No).await?;
    assert!(told(&model)?.contains(CORRECTED));

    let gone = page
        .change(Change::Forget {
            fact: fact.id.clone(),
            revision: 2,
            erase: true,
        })
        .await?;
    assert_eq!(
        gone,
        facts::Outcome::Forgotten {
            fact: fact.id,
            history: History::Erased
        }
    );
    assert_eq!(page.says(), Vec::<String>::new());
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_follows_another_chat_and_writes_over_nothing() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let (one, other) = (rig.open(&model).await?, rig.open(&model).await?);
    let (mut here, mut there) = (Page::of(&one).await?, Page::of(&other).await?);

    let fact = here.add(FACT).await?;
    // Nobody tells the other one: it looks.
    there
        .until(|view| view.facts.as_ref().is_some_and(|facts| facts.len() == 1))
        .await?;
    here.change(correction(&fact, CORRECTED)).await?;

    // The second person still has the old text in front of them.
    let refused = there.change(correction(&fact, "Something else.")).await?;
    let facts::Outcome::NotDone(Why::ChangedSince(now)) = refused else {
        panic!("it was written over: {refused:?}");
    };
    assert_eq!(now.content, CORRECTED);
    assert_eq!(there.says(), [CORRECTED]);
    one.close().await?;
    other.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_saved_or_found_says_why() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let chat = rig.open(&model).await?;
    let mut page = Page::of(&chat).await?;

    let refused = page.change(addition("  ", &[])).await?;
    assert!(matches!(refused, facts::Outcome::NotDone(Why::Said(_))));

    let fact = page.add(FACT).await?;
    // Its tags stay as they are too, which the page says.
    assert_eq!(
        page.change(addition(FACT, &["release"])).await?,
        facts::Outcome::AlreadySaved {
            fact: fact.clone(),
            lost_a_secret: false,
        }
    );

    let forget = Change::Forget {
        fact: fact.id,
        revision: 1,
        erase: false,
    };
    page.change(forget.clone()).await?;
    assert_eq!(
        page.change(forget).await?,
        facts::Outcome::NotDone(Why::Gone)
    );
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_without_memory_still_shows_what_is_remembered() -> Outcome {
    let rig = Rig::new()?;
    rig.saved().await?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let opening = Opening {
        rest: "[cli]\nmemory = false\n",
        ..rig.usual()
    };
    let mut chat = rig.open_with(&model, opening).await?;
    assert_eq!(chat.engine.memory(), MemoryView::Off(Off::Setup));

    let mut page = Page::of(&chat).await?;
    assert_eq!(page.says(), [FACT]);
    page.add("Tabs, not spaces.").await?;
    page.0.intents.send(desk::Intent::Close);
    page.until(|view| !view.open).await?;
    page.0.intents.send(desk::Intent::Open);
    page.until(|view| view.facts.as_ref().is_some_and(|facts| facts.len() == 2))
        .await?;

    // The person sees them. The model of this chat is told none.
    chat.ask(Answer::No).await?;
    assert!(!told(&model)?.contains(FACT));
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_opened_before_the_person_looks() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    let opening = Opening {
        rest: "[cli]\nmemory = false\n",
        ..rig.usual()
    };
    let chat = rig.open_with(&model, opening).await?;
    chat.close().await?;
    assert!(!rig.facts().exists());

    let opening = Opening {
        memory: Wanted::default(),
        ..rig.usual()
    };
    let chat = rig.open_with(&model, opening).await?;
    assert!(chat.engine.facts().is_none());
    chat.close().await
}

#[tokio::test(flavor = "multi_thread")]
async fn facts_that_cannot_be_read_say_why_and_can_be_tried_again() -> Outcome {
    let rig = Rig::new()?;
    let model = MockServer::start_looping(vec![Round::text("Done.")]).await;
    // A folder stands where the file would.
    std::fs::create_dir_all(rig.facts())?;
    let chat = rig.open(&model).await?;
    let bridge = chat.engine.facts().ok_or("the chat has a project")?;
    let mut page = Page(bridge);
    page.0.intents.send(desk::Intent::Open);
    page.until(|view| view.unread.is_some()).await?;

    std::fs::remove_dir(rig.facts())?;
    page.0.intents.send(desk::Intent::Open);
    page.until(|view| view.facts.is_some()).await?;
    chat.close().await
}
