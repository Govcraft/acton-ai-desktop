//! An engine for each folder that has a chat open, through the real engines
//! and with no window.
//!
//! They are started from a setup file and on a model server of the test's
//! own, the way the app starts them. The sandbox is off, because it runs each
//! call in a copy of the program that started it, and a test program cannot
//! be one.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::mention::{Coverage, Looking};
use acton_ai::messages::Usage;
use acton_ai::session::row::What;
use acton_ai_desktop::chat::{ChatView, Consent, Intent as ChatIntent, Step};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model, Source, ToolSetup};
use acton_ai_desktop::engines::{
    self, Came, Engines, EnginesNow, GoTo, Loses, NotHere, Opening, Questions, ToOpen, Way, Wish,
};
use acton_ai_desktop::evals::desk::Intent as EvalsIntent;
use acton_ai_desktop::evals::plan::Choice;
use acton_ai_desktop::evals::state::{EvalsView, Stage};
use acton_ai_desktop::home::Home;
use acton_ai_desktop::library::{self, Closing, LibraryBridge, NotOpened, OpenChat, Place};
use acton_ai_desktop::open_chats::{Chat, OpenNow, OpenOne, Seen, Stands, Unopened};
use acton_ai_desktop::program_end::ProgramEnd;
use acton_ai_desktop::settings::{self, APPROVAL, Keep};
use acton_ai_desktop::setup::{Candidate, Origin, Problem};
use acton_ai_desktop::spent::{self, Spent};
use acton_ai_desktop::trust::{Changes, Folder, NoFolder};
use acton_ai_testkit::{MockServer, Round};
use anyhow::Context as _;
use serde_json::json;

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(60);

fn hello() -> Round {
    Round::text("Hi.").with_usage(30, 10)
}

/// What a person has set up: a model, a file that names it, and where their
/// chats are saved.
struct Rig {
    model: MockServer,
    data: tempfile::TempDir,
    library: LibraryBridge,
    closing: Closing,
}

impl Rig {
    async fn start(rounds: Vec<Round>, rest: &str) -> anyhow::Result<Self> {
        let model = MockServer::start_looping(rounds).await;
        let data = tempfile::tempdir()?;
        let place = Place::File(data.path().join("chats.db"));
        let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
        let rig = Self {
            model,
            data,
            library,
            closing,
        };
        rig.set_up("local", rest)?;
        Ok(rig)
    }

    /// Writes the setup file, in which `provider` answers.
    fn set_up(&self, provider: &str, rest: &str) -> anyhow::Result<()> {
        let providers = ["local", provider];
        let providers = &providers[usize::from(provider == "local")..];
        let tables: String = providers
            .iter()
            .map(|name| self.model.provider_toml(name, "a-local-model"))
            .collect();
        self.write(&format!(
            "default_provider = \"{provider}\"\n\n{tables}\n[sandbox]\nenabled = false\n\n{rest}"
        ))
    }

    fn write(&self, setup: &str) -> anyhow::Result<()> {
        Ok(std::fs::write(self.data.path().join("config.toml"), setup)?)
    }

    fn source(&self) -> Source {
        Source::Files(vec![Candidate {
            origin: Origin::Own,
            file: self.data.path().join("config.toml"),
        }])
    }

    fn new_chat(&self) -> OpenChat {
        self.library.shelf.new_chat(None)
    }

    /// The saved chat `chat`, in `folder`.
    fn wish(&self, folder: &Folder, chat: &OpenChat) -> Wish {
        Wish {
            source: self.source(),
            folder: folder.clone(),
            chat: ToOpen::from(Carried {
                saved: Some(chat.clone()),
                ..Carried::default()
            }),
        }
    }

    /// Starts the engines with a new chat in `folder`.
    async fn engines(&self, folder: &Folder) -> anyhow::Result<(Engines, Came)> {
        let opened = Engines::open(self.wish(folder, &self.new_chat()), None).await;
        opened.map_err(|problem| anyhow::anyhow!("{problem:?}"))
    }

    /// Opens a new chat in `folder`.
    async fn open(&self, way: &Way, folder: &Folder) -> anyhow::Result<Came> {
        came(way.open(self.wish(folder, &self.new_chat())).await)
    }

    /// The chat `chat` as the list of saved ones has it, once it is there.
    async fn saved(&self, chat: &OpenChat) -> anyhow::Result<ToOpen> {
        let mut feed = self.library.feed.clone();
        let waiting = async {
            loop {
                let view = feed.latest();
                let listed = view.chats.iter().find(|one| one.id == *chat.id());
                if let Some(listed) = listed {
                    return Ok(listed.clone());
                }
                anyhow::ensure!(feed.changed().await, "the library stopped");
            }
        };
        let listed = tokio::time::timeout(PATIENCE, waiting).await??;
        let shelf = self.library.shelf.clone();
        Ok(ToOpen::Saved(shelf, Box::new(listed)))
    }

    async fn close(self) -> anyhow::Result<()> {
        drop(self.library);
        tokio::time::timeout(PATIENCE, self.closing.close()).await?;
        Ok(())
    }
}

fn came(came: Result<Came, NotHere>) -> anyhow::Result<Came> {
    came.map_err(|why| anyhow::anyhow!("a chat did not open: {why:?}"))
}

fn folder() -> anyhow::Result<(tempfile::TempDir, Folder)> {
    let folder = tempfile::tempdir()?;
    let here = folder.path().canonicalize()?;
    Ok((folder, Ok(here)))
}

/// Waits until the engines are the way `wanted` says.
async fn until(
    way: &Way,
    what: &str,
    wanted: impl FnMut(&EnginesNow) -> bool + Send,
) -> anyhow::Result<EnginesNow> {
    let mut now = way.watch();
    let now = tokio::time::timeout(PATIENCE, now.wait_for(wanted))
        .await
        .with_context(|| format!("it never came to {what}"))??;
    Ok(now.clone())
}

async fn shown(
    chat: &Chat,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> anyhow::Result<ChatView> {
    let mut feed = chat.bridge().feed;
    let waiting = async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            anyhow::ensure!(feed.changed().await, "the chat closed before {what}");
        }
    };
    tokio::time::timeout(PATIENCE, waiting)
        .await
        .with_context(|| format!("the chat never showed {what}"))?
}

/// Asks once and waits for the turn to end.
async fn ask(chat: &Chat) -> anyhow::Result<ChatView> {
    let before = chat.bridge().feed.latest().settled.len();
    say(chat);
    shown(chat, "the end of the turn", |view| {
        view.live.is_none() && view.settled.len() == before + 2
    })
    .await
}

fn say(chat: &Chat) {
    chat.bridge().intents.send(ChatIntent::Submit {
        text: "Hello?".to_owned(),
    });
}

fn same(one: &Came, other: &Came) -> bool {
    Arc::ptr_eq(&one.opened, &other.opened)
}

fn is_open(now: &OpenNow, chat: &Chat) -> bool {
    now.opened(chat.id())
        .is_some_and(|one| one.stands == Stands::Open)
}

/// The person works in two folders at once. Each has an engine, with its own
/// tools, and a second chat in a folder is opened in the one that runs there.
#[tokio::test(flavor = "multi_thread")]
async fn each_folder_with_a_chat_has_an_engine_of_its_own() -> anyhow::Result<()> {
    let writes = json!({ "path": "note.txt", "content": "written" });
    let rounds = vec![Round::tool_call("call_1", "write_file", writes), hello()];
    let rig = Rig::start(rounds, "").await?;
    let ((_a, here), (b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let two = rig.open(&way, &there).await?;
    assert!(!same(&one, &two));

    let now = way.watch().borrow().clone();
    assert!(
        now.in_folder(&here)
            .is_some_and(|it| Arc::ptr_eq(it, &one.opened))
    );
    assert!(
        now.in_folder(&there)
            .is_some_and(|it| Arc::ptr_eq(it, &two.opened))
    );
    assert!(
        now.of(two.chat.engine())
            .is_some_and(|it| Arc::ptr_eq(it, &two.opened))
    );
    let chats = engines.chats().borrow().clone();
    assert!(is_open(&chats, &one.chat) && is_open(&chats, &two.chat));

    // The question is up in the second folder, and it is that one's.
    say(&two.chat);
    shown(&two.chat, "the question", |view| {
        let mut tools = view.live.iter().flat_map(|live| live.tools.iter());
        tools.any(|tool| {
            matches!(
                tool.consent,
                acton_ai_desktop::chat::Consent::Asking { open: true, .. }
            )
        })
    })
    .await?;
    assert!(one.chat.bridge().feed.latest().live.is_none());
    assert!(!b.path().join("note.txt").exists(), "nobody said yes");

    // Work goes on in it while the person is elsewhere, and so does its
    // engine.
    let chats = two.opened.engine.chats();
    chats.let_go(two.chat.id(), Seen::default()).await;
    let three = rig.open(&way, &here).await?;
    assert!(same(&one, &three));
    assert_ne!(one.chat.id(), three.chat.id());
    assert_eq!(way.watch().borrow().engines.len(), 2);
    assert!(chats.show(two.chat.id()).await, "they can come back to it");

    engines.shutdown().await;
    assert!(way.watch().borrow().engines.is_empty());
    let late = way.open(rig.wish(&here, &rig.new_chat())).await;
    assert!(matches!(late, Err(NotHere::Stopping)), "{late:?}");
    rig.close().await
}

/// Whoever wants something in a folder whose engine is on its way waits for
/// that one.
#[tokio::test(flavor = "multi_thread")]
async fn two_chats_that_are_wanted_at_once_in_a_folder_share_its_engine() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, _) = rig.engines(&here).await?;
    let way = engines.way();
    let (one, two) = tokio::join!(rig.open(&way, &there), rig.open(&way, &there));
    let (one, two) = (one?, two?);
    assert!(same(&one, &two));
    assert_ne!(one.chat.id(), two.chat.id());
    assert_eq!(way.watch().borrow().engines.len(), 2);

    engines.shutdown().await;
    rig.close().await
}

/// An engine goes with the last chat of its folder, and the next chat there
/// has a new one. The others do not notice.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_stops_when_no_chat_is_open_in_it_any_more() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, stays) = rig.engines(&here).await?;
    let way = engines.way();
    let one = rig.open(&way, &there).await?;
    let two = rig.open(&way, &there).await?;
    let chats = one.opened.engine.chats();
    chats.leave(one.chat.id()).await;
    // What it was started with is gone, and it still answers.
    ask(&two.chat).await?;
    assert_eq!(way.watch().borrow().engines.len(), 2);

    // The person has nothing left to do in the other either.
    chats.let_go(two.chat.id(), Seen::default()).await;
    let now = until(&way, "one engine", |now| now.engines.len() == 1).await?;
    assert!(now.in_folder(&here).is_some());
    ask(&stays.chat).await?;

    let again = rig.open(&way, &there).await?;
    assert!(!same(&one, &again));
    ask(&again.chat).await?;
    engines.shutdown().await;
    rig.close().await
}

/// Nobody else shows what came of the kept questions, so their engine is
/// there until the person is done with that.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_goes_on_for_its_kept_questions() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("There are three.")], "").await?;
    let ((_a, here), (project, there)) = (folder()?, folder()?);
    std::fs::create_dir(project.path().join(".git"))?;
    std::fs::write(
        project.path().join("cases.jsonl"),
        "{\"id\":\"count\",\"input\":\"How many?\",\"expect\":{\"contains\":[\"three\"]}}\n",
    )?;
    let (engines, stays) = rig.engines(&here).await?;
    let way = engines.way();
    let beside = |now: &EnginesNow| {
        let others = now.questions_beside(stays.chat.engine());
        let others = others.into_iter().map(|(at, how)| (at.clone(), how));
        others.collect::<Vec<_>>()
    };
    let one = rig.open(&way, &there).await?;
    let mut evals = one.opened.engine.evals().context("it works in a folder")?;
    let mut comes_to = async |what: &str, wanted: fn(&EvalsView) -> bool| {
        let feed = &mut evals.feed;
        let waiting = async {
            loop {
                let view = feed.latest();
                if wanted(&view) {
                    return Ok(view);
                }
                anyhow::ensure!(feed.changed().await, "it stopped before {what}");
            }
        };
        tokio::time::timeout(PATIENCE, waiting)
            .await
            .with_context(|| format!("it never came to {what}"))?
    };
    let intents = one
        .opened
        .engine
        .evals()
        .context("it works in a folder")?
        .intents;
    intents.send(EvalsIntent::Plan);
    let view = comes_to("the plan", |view| matches!(view.stage, Stage::Ready { .. })).await?;
    let Stage::Ready { plan, .. } = view.stage else {
        anyhow::bail!("it is ready");
    };
    intents.send(EvalsIntent::Agree(plan.id.clone()));
    one.opened.engine.chats().leave(one.chat.id()).await;
    assert!(!is_open(&engines.chats().borrow(), &one.chat));
    comes_to("the end", |view| matches!(view.stage, Stage::Over { .. })).await?;
    // Whoever is in the other folder is told where the result waits.
    let waits = [(there.clone(), Questions::Answered)];
    let now = until(&way, "a result", |now| beside(now) == waits).await?;
    assert_eq!(now.engines.len(), 2);
    assert_eq!(now.questions_beside(one.chat.engine()), []);

    intents.send(EvalsIntent::Choose(Choice {
        times: 2,
        ..Choice::default()
    }));
    let now = until(&way, "one engine", |now| now.engines.len() == 1).await?;
    assert_eq!(beside(&now), []);
    engines.shutdown().await;
    rig.close().await
}

/// A folder whose engine does not start is said to, and nothing else is.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_leaves_the_other_folders_alone() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();

    rig.write("default_provider = 3")?;
    let chat = rig.new_chat();
    let refused = way.open(rig.wish(&there, &chat)).await;
    assert!(matches!(refused, Err(NotHere::Refused(_))), "{refused:?}");
    assert_eq!(way.watch().borrow().engines.len(), 1);
    ask(&one.chat).await?;

    // The same chat opens there once the file is right again.
    rig.set_up("local", "")?;
    ask(&came(way.open(rig.wish(&there, &chat)).await)?.chat).await?;
    engines.shutdown().await;

    rig.write("default_provider = 3")?;
    let refused = Engines::open(rig.wish(&here, &rig.new_chat()), None).await;
    assert!(
        matches!(refused, Err(Problem::Unusable { .. })),
        "{refused:?}"
    );
    rig.close().await
}

/// The engine that runs has the models it was started with. A chat that is
/// to have another one says so, instead of being answered by the wrong one.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_not_opened_where_its_model_is_missing() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, _) = rig.engines(&here).await?;
    let way = engines.way();
    rig.set_up("other", "")?;
    let missing = way.open(rig.wish(&here, &rig.new_chat())).await;
    assert!(
        matches!(missing, Err(NotHere::NeedsAnotherEngine)),
        "{missing:?}"
    );
    // One that starts now reads the setup as it is now.
    let two = rig.open(&way, &there).await?;
    assert_eq!(two.opened.engine.answering().0, "other");
    engines.shutdown().await;
    rig.close().await
}

/// A saved chat is open once. Whoever wants it gets it with the engine that
/// has it, whichever folder they named.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_open_comes_with_the_engine_it_is_in() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let chat = rig.new_chat();
    let two = came(way.open(rig.wish(&there, &chat)).await)?;
    let again = came(way.open(rig.wish(&here, &chat)).await)?;
    assert_eq!(two.chat.id(), again.chat.id());
    assert!(same(&two, &again) && !same(&one, &again));

    // Nor is an engine started for it.
    let (_c, elsewhere) = folder()?;
    let again = came(way.open(rig.wish(&elsewhere, &chat)).await)?;
    assert!(same(&two, &again));
    assert_eq!(way.watch().borrow().engines.len(), 2);
    engines.shutdown().await;
    rig.close().await
}

/// Going to a chat takes nobody who starts engines: it comes with its own
/// engine and that one's folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_in_another_folder_is_gone_to_with_its_folder() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let two = rig.open(&way, &there).await?;
    assert_eq!((&one.folder, &two.folder), (&here, &there));
    for known in [&one, &two] {
        let found = came(way.to_open(known.chat.id(), rig.source()).await)?;
        assert_eq!(found.chat.id(), known.chat.id());
        assert_eq!(found.folder, known.folder);
        assert!(same(&found, known));
        assert_eq!((found.joins_again, found.gone), (None, None));
    }

    two.opened.engine.chats().leave(two.chat.id()).await;
    let closed = way.to_open(two.chat.id(), rig.source()).await;
    assert!(
        matches!(
            closed,
            Err(NotHere::Unopened(Unopened::Store(NotOpened::Gone)))
        ),
        "{closed:?}"
    );
    engines.shutdown().await;
    rig.close().await
}

/// The names of the files that `came`'s engine finds for `part`.
async fn files(came: &Came, part: &str) -> anyhow::Result<Vec<String>> {
    let mut mentions = came.opened.engine.mentions().context("it has files")?;
    mentions.intents.send(Looking::For(part.to_owned()));
    let waiting = async {
        loop {
            let found = mentions.feed.latest();
            if let Some(found) = found.filter(|found| found.coverage == Coverage::Whole) {
                return Ok(found.matches.into_iter().map(|one| one.insert).collect());
            }
            anyhow::ensure!(mentions.feed.changed().await, "the files went away");
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

/// Whoever goes to a chat shows what is beside it as well: the folder, the
/// files in it and the model. All of that is of the chat's own engine, also
/// when the chat was open already.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_goes_to_a_chat_has_all_of_its_engine() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((a, here), (b, there)) = (folder()?, folder()?);
    std::fs::write(a.path().join("plan-here.md"), "one")?;
    std::fs::write(b.path().join("plan-there.md"), "two")?;
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    rig.set_up("other", "")?;
    let kept = rig.new_chat();
    let two = came(way.go_to(GoTo::Wish(rig.wish(&there, &kept))).await)?;
    let front = |came: &Came| {
        let now = engines.chats().borrow().clone();
        now.in_front().map(|chat| chat.id().clone()) == Some(came.chat.id().clone())
    };
    assert!(front(&two));
    ask(&two.chat).await?;

    let to_open = |came: &Came| GoTo::Open(came.chat.id().clone(), rig.source());
    let first = came(way.go_to(to_open(&one)).await)?;
    assert!(same(&first, &one) && front(&one));
    assert_eq!(first.folder, here);
    assert_eq!(first.opened.engine.answering().0, "local");
    assert_eq!(files(&first, "plan").await?, ["@plan-here.md"]);

    // The list of saved chats does not say that this one is open, and the
    // folder that somebody has in mind for it is not the one it works in.
    let listed = Wish {
        chat: rig.saved(&kept).await?,
        ..rig.wish(&here, &kept)
    };
    let second = came(way.go_to(GoTo::Wish(listed)).await)?;
    assert!(same(&second, &two) && front(&two));
    assert_eq!(second.chat.id(), two.chat.id());
    assert_eq!(second.folder, there);
    assert_eq!(second.opened.engine.answering().0, "other");
    assert_eq!(files(&second, "plan").await?, ["@plan-there.md"]);
    assert_eq!(way.watch().borrow().engines.len(), 2);
    engines.shutdown().await;
    rig.close().await
}

/// A front end that shows no chat yet asks and returns to its own work. It
/// has the engines when they are there, and a folder's next engine later
/// without the others noticing.
#[tokio::test(flavor = "multi_thread")]
async fn a_front_end_begins_without_waiting() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let workers = tokio::runtime::Handle::current();
    let began = async |opening: Opening| {
        let Opening::Starting(starting) = opening else {
            anyhow::bail!("the setup is right");
        };
        let began = tokio::time::timeout(PATIENCE, starting.engine.opened()).await?;
        began.map_err(|problem| anyhow::anyhow!("{problem:?}"))
    };
    let first = rig.wish(&here, &rig.new_chat());
    let first = began(engines::begin(first, None, &workers, None)).await?;
    let engines = first.engines.context("nobody had engines before")?;
    let way = engines.way();
    let two = rig.open(&way, &there).await?;
    ask(&two.chat).await?;

    // The chat that is carried over does not stand in its own way.
    say(&two.chat);
    rig.set_up("other", "")?;
    let wish = Wish {
        chat: ToOpen::from(two.chat.carried().for_another_model()),
        ..rig.wish(&there, &rig.new_chat())
    };
    let next = way.begin(wish, Some(two.chat.id().clone()), &workers);
    let next = began(next).await?;
    assert!(next.engines.is_none(), "they are the same engines");
    assert!(!same(&next.came, &two));
    assert_eq!(next.came.opened.engine.answering().0, "other");
    let now = way.watch().borrow().clone();
    let stays = now.in_folder(&here).context("the first one runs")?;
    assert!(Arc::ptr_eq(stays, &first.came.opened));

    // A setup that cannot be read is said at once, and ends what was there.
    rig.write("default_provider = 3")?;
    let wish = rig.wish(&here, &rig.new_chat());
    let refused = engines::begin(wish, Some(engines), &workers, None);
    assert!(matches!(refused, Opening::Refused(_)));
    until(&way, "no engine", |now| now.engines.is_empty()).await?;
    rig.close().await
}

/// A person picks a chat from the list, whether it is open or not, and in
/// whatever folder it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_chat_opens_in_an_engine_of_its_folder() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let chat = rig.new_chat();
    let two = came(way.open(rig.wish(&there, &chat)).await)?;
    let said = ask(&two.chat).await?.settled.len();
    let wish = async |folder: &Folder| {
        anyhow::Ok(Wish {
            chat: rig.saved(&chat).await?,
            ..rig.wish(folder, &chat)
        })
    };
    // It is open there, whatever folder somebody thinks it is in.
    let again = came(way.open(wish(&here).await?).await)?;
    assert_eq!(again.chat.id(), two.chat.id());
    assert_eq!(again.folder, there);
    assert!(same(&again, &two));

    // Its engine starts anew for it.
    two.opened.engine.chats().leave(two.chat.id()).await;
    until(&way, "one engine", |now| now.engines.len() == 1).await?;
    let read = came(way.open(wish(&there).await?).await)?;
    assert_eq!(read.folder, there);
    assert!(!same(&read, &two) && !same(&read, &one));
    assert_eq!(read.chat.bridge().feed.latest().settled.len(), said);

    // Or it opens in the one that runs.
    let beside = rig.open(&way, &there).await?;
    read.opened.engine.chats().leave(read.chat.id()).await;
    let read = came(way.open(wish(&there).await?).await)?;
    assert!(same(&read, &beside));
    assert_eq!(read.chat.bridge().feed.latest().settled.len(), said);
    engines.shutdown().await;
    rig.close().await
}

/// An engine makes place for one with other models only when nothing in it
/// is lost by that, and the other folders do not notice.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_is_replaced_when_nothing_goes_on_in_it() -> anyhow::Result<()> {
    let writes = json!({ "path": "note.txt", "content": "written" });
    let rounds = vec![Round::tool_call("call_1", "write_file", writes)];
    let rig = Rig::start(rounds, "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let kept = rig.new_chat();
    let two = came(way.open(rig.wish(&there, &kept)).await)?;
    let three = rig.open(&way, &there).await?;
    for busy in [&one, &three] {
        say(&busy.chat);
        shown(&busy.chat, "the question", |view| {
            let mut tools = view.live.iter().flat_map(|live| live.tools.iter());
            tools.any(|tool| matches!(tool.consent, Consent::Asking { open: true, .. }))
        })
        .await?;
    }

    rig.set_up("other", "")?;
    let carried = || Wish {
        chat: ToOpen::from(two.chat.carried().for_another_model()),
        ..rig.wish(&there, &kept)
    };
    let refused = way.open_anew(carried()).await;
    assert!(matches!(refused, Err(NotHere::IsAtWork)), "{refused:?}");
    let loses = Loses::with(&two.opened.engine, &engines.chats().borrow());
    let at_work: Vec<_> = loses.chats.iter().map(|(chat, _)| chat.id()).collect();
    assert_eq!(at_work, [three.chat.id()]);
    assert_eq!(loses.questions, None);
    assert!(is_open(&engines.chats().borrow(), &three.chat));

    two.opened.engine.chats().leave(three.chat.id()).await;
    let again = came(way.open_anew(carried()).await)?;
    assert!(!same(&again, &two));
    assert_eq!(again.folder, there);
    assert_eq!(again.opened.engine.answering().0, "other");
    let now = way.watch().borrow().clone();
    assert_eq!(now.engines.len(), 2);
    assert!(
        now.in_folder(&here)
            .is_some_and(|it| Arc::ptr_eq(it, &one.opened))
    );
    assert!(is_open(&engines.chats().borrow(), &one.chat));
    engines.shutdown().await;
    rig.close().await
}

/// When no other folder has an engine, what all of them share starts anew
/// with it, and the count of what was used goes on.
#[tokio::test(flavor = "multi_thread")]
async fn the_only_engine_starts_afresh_with_all_it_shares() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (keeper, closing) = spent::begin(&tokio::runtime::Handle::current());
    let chat = rig.new_chat();
    let opened = Engines::open(rig.wish(&here, &chat), Some(keeper.clone())).await;
    let (engines, one) = opened.map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    let two = rig.open(&engines.way(), &there).await?;
    assert!(!engines.has_only(&here));
    two.opened.engine.chats().leave(two.chat.id()).await;
    until(&engines.way(), "one engine", |now| now.engines.len() == 1).await?;
    assert!(engines.has_only(&here) && !engines.has_only(&there));

    let said = ask(&one.chat).await?.settled.len();
    rig.set_up("other", "")?;
    let wish = Wish {
        chat: ToOpen::from(one.chat.carried().for_another_model()),
        ..rig.wish(&here, &chat)
    };
    let opened = engines.afresh(wish, Some(keeper.clone())).await;
    let (engines, again) = opened.map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    assert_eq!(again.opened.engine.answering().0, "other");
    assert_eq!(again.chat.bridge().feed.latest().settled.len(), said);
    ask(&again.chat).await?;
    engines.shutdown().await;
    let used = Usage {
        input_tokens: 30,
        output_tokens: 10,
        ..Usage::default()
    };
    let expected = Spent::new()
        .with_provider("local", used)
        .with_provider("other", used);
    assert_eq!(keeper.so_far().await, expected);
    closing.close().await;
    rig.close().await
}

/// What the person sets for this run holds for the folders they open later
/// too, also where the setup says otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_was_loosened_holds_in_a_folder_that_is_opened_later() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "[cli]\napproval = \"deny\"\n").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    let goes_by = |view: &ChatView, changes| view.changes == Some(changes);
    assert!(goes_by(&one.chat.bridge().feed.latest(), Changes::Refuse));
    let two = rig.open(&way, &there).await?;
    assert!(goes_by(&two.chat.bridge().feed.latest(), Changes::Refuse));

    // The engine wants the word before it loosens it.
    let mut settings = one.opened.engine.settings();
    let intents = one.opened.engine.settings_intents();
    intents.send(settings::Intent::Change {
        key: Arc::from(APPROVAL),
        written: Arc::from("ask"),
        keep: Keep::ThisRun,
    });
    let word = async {
        loop {
            if let Some(settings::Standing::Held(held)) =
                settings.latest().asked.map(|asked| asked.standing)
            {
                return Ok(Arc::clone(held.word.shown()));
            }
            anyhow::ensure!(settings.changed().await, "the settings closed");
        }
    };
    let word = tokio::time::timeout(PATIENCE, word).await??;
    intents.send(settings::Intent::Confirm {
        typed: settings::ForEyes::new(word),
    });
    for chat in [&one.chat, &two.chat] {
        shown(chat, "the rule", |view| goes_by(view, Changes::Ask)).await?;
    }

    let (_c, elsewhere) = folder()?;
    let three = rig.open(&way, &elsewhere).await?;
    assert!(goes_by(&three.chat.bridge().feed.latest(), Changes::Ask));
    for chat in [&one.chat, &two.chat] {
        assert!(goes_by(&chat.bridge().feed.latest(), Changes::Ask));
    }
    engines.shutdown().await;
    rig.close().await
}

/// Each request counts once, also of an engine that stopped before the
/// others, and every chat is saved before the program ends.
#[tokio::test(flavor = "multi_thread")]
async fn all_folders_count_as_one_run_and_are_saved_at_its_end() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let workers = tokio::runtime::Handle::current();
    let (keeper, closing) = spent::begin(&workers);
    let end = ProgramEnd::default();
    let first = rig.wish(&here, &rig.new_chat());
    let (engines, one) = Engines::open(first, Some(keeper.clone()))
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    let engines = engines.guarded_by(&end, &workers);
    let way = engines.way();
    let two = rig.open(&way, &there).await?;
    ask(&one.chat).await?;
    ask(&two.chat).await?;
    two.opened.engine.chats().leave(two.chat.id()).await;
    until(&way, "one engine", |now| now.engines.len() == 1).await?;
    let three = rig.open(&way, &there).await?;
    ask(&three.chat).await?;

    tokio::time::timeout(PATIENCE, end.save_all()).await?;
    engines.shutdown().await;
    let used = Usage {
        input_tokens: 90,
        output_tokens: 30,
        ..Usage::default()
    };
    assert_eq!(
        keeper.so_far().await,
        Spent::new().with_provider("local", used)
    );
    closing.close().await;
    rig.close().await
}

/// A server that says which process it is.
const SERVER: &str = r#"
echo $$ >> "$1"
while IFS= read -r line; do
  id=${line#*\"id\":}
  id=${id%%[,\}]*}
  case $line in
    *'"method":"initialize"'*)
      version=${line#*\"protocolVersion\":\"}
      version=${version%%\"*}
      result='{"protocolVersion":"'$version'","capabilities":{"tools":{}},"serverInfo":{"name":"notes","version":"1.0.0"}}' ;;
    *'"method":"tools/list"'*) result='{"tools":[]}' ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

/// An engine whose first chat does not open is no use to anybody, so nothing
/// of it goes on. What it had started is a process of its own here.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_cannot_begin_leaves_nothing_running() -> anyhow::Result<()> {
    let rig = Rig::start(vec![hello()], "").await?;
    let config = acton_ai::config::from_str(&std::fs::read_to_string(
        rig.data.path().join("config.toml"),
    )?)?;
    let without_tools = || ToolSetup::Off(NoFolder::Home);
    let model = Model::Configured(Box::new(config.clone()));
    let home = Home::launch(&Launch::new(model.clone(), without_tools())).await?;
    let chat = rig.new_chat();
    let has_it = Launch {
        home: Some(home.shared()),
        carried: Some(Carried {
            saved: Some(chat.clone()),
            ..Carried::default()
        }),
        ..Launch::new(model, without_tools())
    };
    let (engine, _) = Engine::launch(has_it.clone()).await?;

    let (script, ids) = (
        rig.data.path().join("server.sh"),
        rig.data.path().join("ids"),
    );
    std::fs::write(&script, SERVER)?;
    let server = format!("[mcp_servers.notes]\ncommand = \"sh\"\nargs = [{script:?}, {ids:?}]\n");
    rig.set_up("local", &server)?;
    let config = acton_ai::config::from_str(&std::fs::read_to_string(
        rig.data.path().join("config.toml"),
    )?)?;
    let (_a, here) = folder()?;
    let begun = Engine::launch(Launch {
        model: Model::Configured(Box::new(config)),
        tools: ToolSetup::in_folder(here),
        ..has_it
    })
    .await;
    assert!(begun.is_err(), "the chat is open in the first one");
    let started = std::fs::read_to_string(&ids).context("the server was started")?;
    for id in started.lines() {
        // It was told to end. The system may take a moment to be done with it.
        let process = Path::new("/proc").join(id);
        let ended = async {
            while process.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let ended = tokio::time::timeout(Duration::from_secs(5), ended).await;
        assert!(ended.is_ok(), "{id} still runs");
    }
    // The chat goes on where it was.
    ask(&engine.chats().front()).await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    rig.close().await
}

/// Near a cap a chat waits for what is on its way, also in another folder
/// and also when nobody looks at it. The list says so, and it goes on by
/// itself once there is room.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_waits_near_a_cap_for_one_in_another_folder() -> anyhow::Result<()> {
    // An answer of one word that then stays on its way.
    let endless = Round::text_by_word("one two").paced(Duration::from_secs(600));
    let rig = Rig::start(vec![endless, hello()], "").await?;
    // There is room for the worst case of one request and not for two.
    rig.write(&format!(
        "default_provider = \"local\"\n\n{}max_tokens = 50000\n\
         [providers.local.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n\n\
         [sandbox]\nenabled = false\n\n[budget]\ntotal_usd = 1.0\n",
        rig.model.provider_toml("local", "a-local-model")
    ))?;
    let ((_a, here), (_b, there)) = (folder()?, folder()?);
    let (engines, one) = rig.engines(&here).await?;
    let way = engines.way();
    say(&one.chat);
    shown(&one.chat, "the first word", |view| {
        let live = view.live.as_ref();
        live.is_some_and(|live| live.step == Step::Answering)
    })
    .await?;

    let two = rig.open(&way, &there).await?;
    say(&two.chat);
    shown(&two.chat, "that it waits", ChatView::waits_for_room).await?;
    let chats = two.opened.engine.chats();
    let waits = |now: &OpenNow, chat: &Chat| now.opened(chat.id()).map(OpenOne::waits_for_room);
    let now = tokio::time::timeout(
        PATIENCE,
        chats
            .watch()
            .wait_for(|now| waits(now, &two.chat) == Some(true)),
    )
    .await??
    .clone();
    assert_eq!(waits(&now, &one.chat), Some(false));
    chats.let_go(two.chat.id(), Seen::default()).await;
    assert_eq!(waits(&chats.watch().borrow(), &two.chat), Some(true));
    assert_eq!(rig.model.request_count(), 1);

    // With nobody there it closes as soon as it is done, whether its last
    // answer was drawn by then or not. Its session has it either way.
    let mut said = two.chat.session().watch();
    one.chat.bridge().intents.send(ChatIntent::Stop);
    let answered = said.wait_for(|view| {
        let last = view.rows.last().map(|row| &row.what);
        matches!(last, Some(What::Answer(answer)) if &*answer.text == "Hi.")
    });
    tokio::time::timeout(PATIENCE, answered)
        .await
        .context("it never answered")??;
    assert_eq!(rig.model.request_count(), 2);

    engines.shutdown().await;
    rig.close().await
}
