//! Agents that work in a project, through the real engine and the real
//! actors, with no window: handing out a task, its question in its own chat,
//! what every engine of the person's sees of it, and what becomes of it when
//! the person looks away or the app closes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::accounting::Allowance;
use acton_ai::projects::work::coordinator::StartAnswer;
use acton_ai::projects::work::{
    CheckFailure, CheckOutcome, Settle, Task, TaskError, TaskNow, TaskStage, TaskView, Undecided,
    WhyNot,
};
use acton_ai::projects::{FoundProject, ProjectChangeError, SaveProjectTo};
use acton_ai::worktrees::{MergeAs, NotMerged, WorktreeError};
use acton_ai_desktop::agents;
use acton_ai_desktop::chat::{Answer, ChatView, Consent, Intent as ChatIntent, ToolCall};
use acton_ai_desktop::diff::Kind;
use acton_ai_desktop::engine::{Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::home::Home;
use acton_ai_desktop::projects::Outcome;
use acton_ai_desktop::projects::draft::Typing;
use acton_ai_desktop::projects::state::Change;
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::tasks::{
    self, COORDINATOR, Done, Intent, NotDone, Order, OrderId, Places, TaskChat, TasksView,
};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};
use anyhow::Context as _;
use serde_json::json;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

/// A setup file, the person's projects, and a folder to work in.
struct Rig {
    model: MockServer,
    root: tempfile::TempDir,
}

impl Rig {
    async fn start(rounds: Vec<Round>) -> anyhow::Result<Self> {
        let model = MockServer::start_looping(rounds).await;
        let root = tempfile::tempdir()?;
        let provider = model.provider_toml("local", "model-a");
        std::fs::write(
            root.path().join("config.toml"),
            format!("default_provider = \"local\"\n\n{provider}\n[sandbox]\nenabled = false\n"),
        )?;
        let shop = root.path().join("shop");
        std::fs::create_dir(&shop)?;
        std::fs::write(shop.join("tea.txt"), "green\n")?;
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["config", "user.name", "Dana"],
            &["config", "user.email", "dana@example.com"],
            &["config", "core.autocrlf", "false"],
            &["config", "commit.gpgSign", "false"],
            &["add", "."],
            &["commit", "--quiet", "--message=Tea"],
        ] {
            let ran = Command::new("git")
                .args(["-c", "user.name=Dana", "-c", "user.email=dana@example.com"])
                .args(args)
                .current_dir(&shop)
                .output()?;
            anyhow::ensure!(ran.status.success(), "{ran:?}");
        }
        Ok(Self { model, root })
    }

    fn shop(&self) -> PathBuf {
        self.root.path().join("shop")
    }

    async fn home(&self) -> anyhow::Result<Home> {
        Home::launch(&self.launch()?).await
    }

    /// An engine beside `home`.
    async fn open(&self, home: &Home) -> anyhow::Result<Engine> {
        let launch = Launch {
            home: Some(home.shared()),
            ..self.launch()?
        };
        Ok(Engine::launch(launch).await?.0)
    }

    fn launch(&self) -> anyhow::Result<Launch> {
        let root = self.root.path();
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file: root.join("config.toml"),
        }])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
        Ok(Launch {
            source: Some(setup.source),
            projects: Some(root.join("projects")),
            tasks: Some(Places {
                tasks: root.join("tasks"),
                worktrees: root.join("worktrees"),
            }),
            agents: agents::wanted(Some(root.join("agreed").join("files.jsonl")), Some(root)),
            ..Launch::new(
                Model::Configured(Box::new(setup.config)),
                ToolSetup::Off(NoFolder::Home),
            )
        })
    }

    /// Has the project made whose folder is `folder`.
    async fn project(&self, engine: &Engine, folder: &Path) -> anyhow::Result<FoundProject> {
        self.project_with(engine, folder, "").await
    }

    /// The same, with more `lines` in its file.
    async fn project_with(
        &self,
        engine: &Engine,
        folder: &Path,
        lines: &str,
    ) -> anyhow::Result<FoundProject> {
        let text = format!("---\nname: Shop\nfolders: [{folder:?}]\n{lines}---\n");
        let to = SaveProjectTo::New;
        let text = Arc::from(text);
        match change(
            engine,
            Change::Save {
                to,
                text,
                agrees: None,
            },
        )
        .await?
        {
            Outcome::Saved(found, _) => Ok(*found),
            other => anyhow::bail!("{other:?}"),
        }
    }
}

/// What comes of a change to the projects.
async fn change(engine: &Engine, change: Change) -> anyhow::Result<Outcome> {
    let projects = engine.projects().context("there are projects")?;
    let id = projects.intents.make(change);
    let mut feed = projects.feed;
    let waiting = async {
        loop {
            if let Some(came) = feed.latest().came_of(&id) {
                return Ok(came.clone());
            }
            anyhow::ensure!(feed.changed().await, "it is published no more");
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

/// A window's ends of the tasks of one project.
struct Work {
    ends: tasks::Bridge,
    key: Arc<str>,
    /// The order that opened the chat they look at.
    looks: Option<OrderId>,
}

impl Work {
    fn on(engine: &Engine, project: &FoundProject) -> anyhow::Result<Self> {
        let ends = engine.tasks().context("there are tasks")?;
        ends.intents.send(Intent::Show(Box::new(project.clone())));
        let key = Arc::from(project.key.as_str());
        Ok(Self {
            ends,
            key,
            looks: None,
        })
    }

    async fn shows<T>(&mut self, wanted: impl Fn(&TasksView) -> Option<T>) -> anyhow::Result<T> {
        let waiting = async {
            loop {
                if let Some(found) = wanted(&self.ends.feed.latest()) {
                    return Ok(found);
                }
                anyhow::ensure!(self.ends.feed.changed().await, "it is published no more");
            }
        };
        let came = tokio::time::timeout(PATIENCE, waiting).await;
        came.with_context(|| format!("it shows {:#?}", self.ends.feed.latest()))?
    }

    fn leave(&mut self) {
        if let Some(look) = self.looks.take() {
            self.ends.intents.send(Intent::Leave(look));
        }
    }

    async fn task(&mut self, number: u32, is: impl Fn(&TaskView) -> bool) -> anyhow::Result<()> {
        let key = Arc::clone(&self.key);
        let came = self
            .shows(|view| {
                let task = view.project(&key)?.task(number)?;
                is(task).then_some(())
            })
            .await;
        came.with_context(|| {
            let view = self.ends.feed.latest();
            let task = view.project(&key).and_then(|project| project.task(number));
            format!("task {number} is {task:?}")
        })
    }

    async fn make(&mut self, order: Order) -> anyhow::Result<Result<Done, NotDone>> {
        let id = self.ends.intents.make(&self.key, order);
        self.shows(|view| view.came_of(&id).cloned()).await
    }

    async fn hand_out(&mut self, words: &str, writes: bool) -> anyhow::Result<u32> {
        let order = Order::HandOut {
            agent: None,
            words: Arc::from(words),
            writes,
            folder: None,
            from_task: None,
            limit: None,
        };
        match self.make(order).await? {
            Ok(Done::Task(task)) => Ok(task.number),
            other => anyhow::bail!("{other:?}"),
        }
    }

    async fn open(&mut self, number: u32) -> anyhow::Result<TaskChat> {
        let order = Order::Open {
            number,
            agreed: false,
        };
        let id = self.ends.intents.make(&self.key, order);
        let came = self.shows(|view| view.came_of(&id).cloned()).await?;
        self.looks = Some(id);
        match came {
            Ok(Done::Open(_, chat)) => Ok(*chat),
            other => anyhow::bail!("{other:?}"),
        }
    }
}

async fn chat_shows(
    chat: &TaskChat,
    wanted: impl Fn(&ChatView) -> bool,
) -> anyhow::Result<ChatView> {
    let mut feed = chat.bridge.feed.clone();
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            anyhow::ensure!(feed.changed().await, "the chat is published no more");
        }
    };
    let came = tokio::time::timeout(PATIENCE, waiting).await;
    came.with_context(|| format!("the chat shows {:#?}", chat.bridge.feed.clone().latest()))?
}

fn answered(task: &TaskView) -> bool {
    matches!(task.task.stage, TaskStage::Answered { .. })
}

/// Writes a file, runs a command, and says so.
fn sells_black_tea() -> Vec<Round> {
    let edit = json!({"path": "tea.txt", "content": "black\n"});
    vec![
        Round::tool_call("one", "read_file", json!({"path": "tea.txt"})),
        Round::tool_call("two", "write_file", edit),
        Round::tool_call("three", "bash", json!({"command": "cat tea.txt"})),
        Round::text("We sell black tea."),
    ]
}

/// The same from a model whose command was cut off before it had an answer: it
/// is told so when its task goes on, and calls it again.
fn sells_black_tea_after_a_break() -> Vec<Round> {
    let mut rounds = sells_black_tea();
    let again = Round::tool_call("four", "bash", json!({"command": "cat tea.txt"}));
    rounds.insert(3, again);
    rounds
}

#[tokio::test]
async fn a_task_asks_in_its_own_chat_and_every_engine_sees_it() -> anyhow::Result<()> {
    let rig = Rig::start(sells_black_tea()).await?;
    let home = rig.home().await?;
    let (one, other) = (rig.open(&home).await?, rig.open(&home).await?);
    let project = rig.project(&one, &rig.shop()).await?;
    let mut here = Work::on(&one, &project)?;
    let mut there = Work::on(&other, &project)?;

    let number = here.hand_out("Sell black tea", true).await?;
    // The file was written without a question. The command asks.
    let asks = |task: &TaskView| task.now == TaskNow::Asks(1);
    there.task(number, asks).await?;
    let count = there.ends.feed.latest().count();
    assert_eq!((count.ask, count.work), (1, 0));

    let chat = there.open(number).await?;
    let view = chat_shows(&chat, |view| {
        let live = view.live.as_ref();
        // One that just came up takes no answer yet.
        let open = |call: &ToolCall| matches!(call.consent, Consent::Asking { open: true, .. });
        live.is_some_and(|live| live.tools.iter().any(open))
    })
    .await?;
    let live = view.live.context("it answers")?;
    let mut calls = live.tools.iter();
    let approval = calls.find_map(|call| call.asking().cloned());
    let approval = approval.context("it asks")?;
    let answer = Answer::Yes;
    chat.bridge
        .intents
        .send(ChatIntent::Answer { approval, answer });
    chat_shows(&chat, |view| view.live.is_none() && view.settled.len() == 2).await?;
    here.task(number, answered).await?;
    // It is there for whoever looks at it, and what it did is not in the
    // person's folder.
    here.task(number, |task| task.now == TaskNow::Open).await?;
    assert_eq!(
        std::fs::read_to_string(rig.shop().join("tea.txt"))?,
        "green\n"
    );

    // Both windows have the same chat, and it stays open for the one when the
    // other looks away.
    let same = here.open(number).await?;
    here.leave();
    let none = here.make(Order::Settle(99, Settle::Close)).await?;
    assert!(matches!(none, Err(NotDone::Said(_))), "{none:?}");
    there.task(number, |task| task.now == TaskNow::Open).await?;
    same.bridge.intents.send(ChatIntent::Submit {
        text: "And now?".to_owned(),
    });
    chat_shows(&chat, |view| view.live.is_some()).await?;

    here.make(Order::Stop(number))
        .await?
        .map_err(|why| anyhow::anyhow!("{why:?}"))?;
    here.task(number, |task| task.now == TaskNow::AtRest)
        .await?;
    one.shutdown().await?;
    other.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_task_that_nobody_looks_at_is_closed_when_it_is_done() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("Green tea.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;

    let number = work.hand_out("What do we sell?", false).await?;
    let done = |task: &TaskView| answered(task) && task.now == TaskNow::AtRest;
    work.task(number, done).await?;
    // It opens again with what was said, and stays while it is looked at.
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| view.settled.len() == 2).await?;
    work.leave();
    work.task(number, done).await?;
    let closed = work.make(Order::Settle(number, Settle::Close)).await?;
    assert!(matches!(closed, Ok(Done::Task(_))), "{closed:?}");
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn what_is_said_in_the_moment_the_person_leaves_is_answered() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("Green tea.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("What do we sell?", false).await?;
    work.task(number, answered).await?;
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| view.settled.len() == 2).await?;

    // The word that they left may come first: it goes another way.
    work.leave();
    chat.bridge.intents.send(ChatIntent::Submit {
        text: "And tomorrow?".to_owned(),
    });
    work.task(number, |task| task.now == TaskNow::AtRest)
        .await?;
    assert_eq!(rig.model.requests().len(), 2);
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| view.settled.len() == 4).await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

/// The page asks for the chat again when the person comes back to it.
#[tokio::test]
async fn a_chat_stays_open_for_who_left_and_came_back_while_it_was_opened() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("Green tea.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("What do we sell?", false).await?;
    work.task(number, |task| task.now == TaskNow::AtRest)
        .await?;

    let open = Order::Open {
        number,
        agreed: false,
    };
    let first = work.ends.intents.make(&work.key, open);
    work.ends.intents.send(Intent::Leave(first));
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| view.settled.len() == 2).await?;
    // Longer than a chat that nobody looks at is left open.
    let closed = work.task(number, |task| task.now != TaskNow::Open);
    let closed = tokio::time::timeout(Duration::from_secs(7), closed).await;
    assert!(closed.is_err(), "it was closed: {closed:?}");
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_change_is_looked_at_and_merged_and_another_is_kept() -> anyhow::Result<()> {
    let edit = json!({"path": "tea.txt", "content": "green\nblack\n"});
    let rounds = vec![
        Round::tool_call("one", "read_file", json!({"path": "tea.txt"})),
        Round::tool_call("two", "write_file", edit),
        Round::text("We sell black tea."),
    ];
    let rig = Rig::start(rounds).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let mut changes = Vec::new();
    for _ in 0..2 {
        let number = work.hand_out("Sell black tea", true).await?;
        work.task(number, answered).await?;
        let Ok(Done::Looked(change)) = work.make(Order::Look(number)).await? else {
            anyhow::bail!("task {number} has no change");
        };
        let [file] = &*change.files else {
            anyhow::bail!("{change:?}");
        };
        let read = work.make(Order::Read {
            number,
            change: change.id.clone(),
            path: file.path.clone(),
        });
        let Ok(Done::Read(differs)) = read.await? else {
            anyhow::bail!("the file can't be read");
        };
        let rows = differs.rows.rows.iter();
        let rows: Vec<_> = rows.map(|row| (row.kind, row.text.as_str())).collect();
        assert_eq!(rows, [(Kind::Same, "green"), (Kind::Added, "black")]);
        changes.push((number, change));
    }

    let [(first, one), (second, other)] = &*changes else {
        anyhow::bail!("there are two");
    };
    let onto = one.fits.as_ref().map(|into| into.branch.clone());
    let merge = Settle::Merge {
        change: one.id.clone(),
        onto: onto.map_err(|why| anyhow::anyhow!("{why}"))?,
        how: MergeAs::Commit("Sell black tea".to_owned()),
    };
    let merged = work.make(Order::Settle(*first, merge)).await?;
    let is_merged =
        |task: &Task| matches!(&task.stage, TaskStage::Merged { branch, .. } if branch == "main");
    assert!(
        matches!(&merged, Ok(Done::Task(task)) if is_merged(task)),
        "{merged:?}"
    );
    let tea = std::fs::read_to_string(rig.shop().join("tea.txt"))?;
    assert_eq!(tea, "green\nblack\n");

    let keep = Settle::KeepAsBranch {
        change: other.id.clone(),
        branch: "agents/black-tea".to_owned(),
        message: "Sell black tea".to_owned(),
    };
    let kept = work.make(Order::Settle(*second, keep)).await?;
    let is_kept = |task: &Task| matches!(task.stage, TaskStage::Kept { .. });
    assert!(
        matches!(&kept, Ok(Done::Task(task)) if is_kept(task)),
        "{kept:?}"
    );
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_task_works_in_the_folder_it_is_given_or_begins_from_another() -> anyhow::Result<()> {
    let edit = json!({"path": "tea.txt", "content": "green\nblack\n"});
    let rounds = vec![
        Round::tool_call("one", "read_file", json!({"path": "tea.txt"})),
        Round::tool_call("two", "write_file", edit),
        Round::text("We sell black tea."),
    ];
    let rig = Rig::start(rounds).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let (shop, cellar) = (rig.shop(), rig.root.path().join("cellar"));
    std::fs::create_dir(&cellar)?;
    let text = format!("---\nname: Shop\nfolders: [{shop:?}, {cellar:?}]\n---\n");
    let to = SaveProjectTo::New;
    let text = Arc::from(text);
    let Outcome::Saved(project, _) = change(
        &engine,
        Change::Save {
            to,
            text,
            agrees: None,
        },
    )
    .await?
    else {
        anyhow::bail!("it is not saved");
    };
    let mut work = Work::on(&engine, &project)?;
    let order = |writes, folder, from_task| Order::HandOut {
        agent: None,
        words: Arc::from("Sell black tea"),
        writes,
        folder,
        from_task,
        limit: None,
    };

    let first = work.hand_out("Sell black tea", true).await?;
    work.task(first, answered).await?;
    let made = work.make(order(false, None, Some(first))).await?;
    let Ok(Done::Task(checks)) = made else {
        anyhow::bail!("{made:?}");
    };
    assert!(checks.folder.ends_with("shop"), "{checks:?}");
    assert_eq!(checks.from_task, Some(first));
    let began = |task: &TaskView| task.task.worktree.is_some() && task.runs.is_some();
    work.task(checks.number, began).await?;
    // The model on this machine works on one at a time.
    let stopped = work.make(Order::Stop(checks.number)).await?;
    assert!(stopped.is_ok(), "{stopped:?}");

    let made = work.make(order(false, Some(cellar), None)).await?;
    let Ok(Done::Task(below)) = made else {
        anyhow::bail!("{made:?}");
    };
    assert!(below.folder.ends_with("cellar"), "{below:?}");
    work.task(below.number, |task| task.runs.is_some()).await?;

    // A folder that the project does not have is none to work in.
    let outside = rig.root.path().join("outside");
    std::fs::create_dir(&outside)?;
    let refused = work.make(order(false, Some(outside), None)).await?;
    assert!(refused.is_err(), "{refused:?}");
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_task_without_a_change_and_one_whose_worktree_is_gone_are_closed() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("There is nothing to do.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;

    let idle = work.hand_out("Look at the tea", true).await?;
    work.task(idle, answered).await?;
    let looked = work.make(Order::Look(idle)).await?;
    let Ok(Done::Looked(change)) = &looked else {
        anyhow::bail!("{looked:?}");
    };
    assert!(change.files.is_empty(), "{change:?}");
    let closed = work.make(Order::Settle(idle, Settle::Close)).await?;
    assert!(
        matches!(&closed, Ok(Done::Task(task)) if task.stage == TaskStage::Closed),
        "{closed:?}"
    );

    let lost = work.hand_out("Look at the milk", true).await?;
    work.task(lost, answered).await?;
    let trees = std::fs::read_dir(rig.root.path().join("worktrees"))?;
    for tree in trees {
        let tree = tree?;
        if tree.file_type()?.is_dir() {
            std::fs::remove_dir_all(tree.path())?;
        }
    }
    let looked = work.make(Order::Look(lost)).await?;
    let gone = TaskError::Worktree(WorktreeError::NoSuchWorktree);
    assert!(
        matches!(&looked, Err(NotDone::Said(why)) if *why == gone),
        "{looked:?}"
    );
    let closed = work.make(Order::Settle(lost, Settle::Close)).await?;
    assert!(
        matches!(&closed, Ok(Done::Task(task)) if task.stage == TaskStage::WorktreeGone),
        "{closed:?}"
    );
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn closing_the_app_stops_the_agents_and_the_next_run_knows() -> anyhow::Result<()> {
    let rig = Rig::start(sells_black_tea()).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("Sell black tea", true).await?;
    work.task(number, |task| task.now == TaskNow::Asks(1))
        .await?;
    engine.shutdown().await?;
    home.shutdown().await?;

    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let mut work = Work::on(&engine, &project)?;
    let broke_off =
        |task: &TaskView| task.task.stage == TaskStage::BrokenOff && task.now == TaskNow::AtRest;
    work.task(number, broke_off).await?;
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| !view.settled.is_empty()).await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

/// Has a task break off while it asks, and gives its number.
async fn breaks_off(rig: &Rig) -> anyhow::Result<(FoundProject, u32)> {
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("Sell black tea", true).await?;
    work.task(number, |task| task.now == TaskNow::Asks(1))
        .await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok((project, number))
}

#[tokio::test]
async fn a_task_that_stopped_as_the_app_closed_goes_on_when_the_person_says_so()
-> anyhow::Result<()> {
    let rig = Rig::start(sells_black_tea_after_a_break()).await?;
    let (project, number) = breaks_off(&rig).await?;
    let asked = |view: &TasksView| {
        let waiting = view.project(&project.key)?.waiting_to_go_on();
        let waiting = waiting.map(|(one, why)| (one.task.number, why.clone()));
        Some(waiting.collect::<Vec<_>>())
    };

    // They say no, and are not asked again in the next run either.
    for run in 1..=2 {
        let home = rig.home().await?;
        let engine = rig.open(&home).await?;
        let mut work = Work::on(&engine, &project)?;
        work.task(number, |task| task.now == TaskNow::AtRest)
            .await?;
        let waits = asked(&work.ends.feed.latest());
        if run == 1 {
            assert_eq!(waits, Some(vec![(number, WhyNot::TheyLeft)]));
            let put_off = work.make(Order::PutOff(vec![number])).await?;
            assert!(matches!(put_off, Ok(Done::Heard)), "{put_off:?}");
        } else {
            assert_eq!(waits, Some(Vec::new()));
            // It goes on where it was: its agent asks for the command again.
            let goes_on = work.make(Order::Start(number)).await?;
            assert!(matches!(goes_on, Ok(Done::Task(_))), "{goes_on:?}");
            work.task(number, |task| task.now == TaskNow::Asks(1))
                .await?;
        }
        engine.shutdown().await?;
        home.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_task_goes_on_by_itself_after_the_app_was_killed() -> anyhow::Result<()> {
    let rig = Rig::start(sells_black_tea_after_a_break()).await?;
    let (project, number) = breaks_off(&rig).await?;
    // The file of a task whose program died differs in this from that of one
    // the person left. The library's tests kill a real one.
    let file = |path: &Path| path.extension().is_some_and(|ends| ends == "json");
    let of_the_project = rig.root.path().join("tasks").join(&project.key);
    let mut changed = 0;
    for entry in std::fs::read_dir(of_the_project)? {
        let path = entry?.path();
        if file(&path) {
            let text = std::fs::read_to_string(&path)?;
            changed += text.matches("the_person_left").count();
            std::fs::write(&path, text.replace("the_person_left", "died"))?;
        }
    }
    assert_eq!(changed, 1);

    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let mut work = Work::on(&engine, &project)?;
    work.task(number, |task| task.now == TaskNow::Asks(1))
        .await?;
    let view = work.ends.feed.latest();
    let now = view.project(&project.key).context("it is open")?;
    let went_on: Vec<_> = now.went_on().map(|one| one.task.number).collect();
    assert_eq!(went_on, [number]);
    assert_eq!(now.waiting_to_go_on().count(), 0);
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_task_whose_limit_is_used_up_goes_on_when_the_person_raises_it() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("Green tea.").with_usage(40, 60)]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let tokens = |tokens: u64| Allowance {
        tokens: Some(tokens),
        ..Allowance::default()
    };
    let order = Order::HandOut {
        agent: None,
        words: Arc::from("What do we sell?"),
        writes: false,
        folder: None,
        from_task: None,
        limit: Some(tokens(90)),
    };
    let Ok(Done::Task(task)) = work.make(order).await? else {
        anyhow::bail!("it is not handed out");
    };
    let number = task.number;
    let used_up = |task: &TaskView| task.spending.is_used_up() && task.spending.tokens == 100;
    work.task(number, |task| answered(task) && used_up(task))
        .await?;

    // What is said now reaches no model.
    let chat = work.open(number).await?;
    chat_shows(&chat, |view| view.settled.len() == 2).await?;
    let says = || ChatIntent::Submit {
        text: "And tomorrow?".to_owned(),
    };
    chat.bridge.intents.send(says());
    let failed = |task: &TaskView| matches!(task.task.stage, TaskStage::Failed { .. });
    work.task(number, failed).await?;
    assert_eq!(rig.model.requests().len(), 1);

    let raised = Order::Limit(number, Some(tokens(500)));
    let raised = work.make(raised).await?;
    assert!(matches!(raised, Ok(Done::Task(_))), "{raised:?}");
    work.task(number, |task| !task.spending.is_used_up())
        .await?;
    chat.bridge.intents.send(says());
    work.task(number, |task| answered(task) && task.spending.tokens == 200)
        .await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_project_with_a_task_that_is_not_done_is_not_deleted() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("There is green tea.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("Which teas are there?", true).await?;
    work.task(number, answered).await?;

    let refused = change(&engine, Change::Remove(project.shown.clone())).await?;
    let Outcome::NotChanged(ProjectChangeError::HasTasks(tasks)) = &refused else {
        anyhow::bail!("{refused:?}");
    };
    assert_eq!((tasks.undecided, tasks.at_work), (1, 0), "{tasks:?}");

    let closed = work.make(Order::Settle(number, Settle::Close)).await?;
    assert!(closed.is_ok(), "{closed:?}");
    let removed = change(&engine, Change::Remove(project.shown.clone())).await?;
    assert!(matches!(removed, Outcome::Removed), "{removed:?}");
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn no_agent_works_where_the_app_keeps_its_own_files() -> anyhow::Result<()> {
    let rig = Rig::start(vec![Round::text("Yes.")]).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let gone = rig.root.path().join("gone");
    let project = rig.project(&engine, &gone).await?;
    let mut work = Work::on(&engine, &project)?;
    let order = Order::HandOut {
        agent: None,
        words: Arc::from("Hello"),
        writes: true,
        folder: None,
        from_task: None,
        limit: None,
    };
    let refused = work.make(order).await?;
    let unusable = Err(NotDone::Folder(NoFolder::Unusable(String::new())));
    let same = std::mem::discriminant(&refused) == std::mem::discriminant(&unusable);
    assert!(
        same && matches!(refused, Err(NotDone::Folder(_))),
        "{refused:?}"
    );
    assert!(rig.model.requests().is_empty());
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

/// What the coordinator says when it has a task started, and what everybody
/// says after that.
fn starts_a_task() -> Vec<Round> {
    let words = json!({ "words": "Say what teas there are.", "changes_files": false });
    let mut rounds = vec![Round::tool_call("one", "start_task", words)];
    rounds.extend((0..3).map(|_| Round::text("Green tea.")));
    rounds
}

#[tokio::test]
async fn the_person_decides_what_the_coordinator_starts_and_hears_what_came_of_it()
-> anyhow::Result<()> {
    let rig = Rig::start(starts_a_task()).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let asks = "coordinator_asks: true\n";
    let project = rig.project_with(&engine, &rig.shop(), asks).await?;
    let mut work = Work::on(&engine, &project)?;
    let key = Arc::clone(&work.key);

    let chat = work.open(COORDINATOR).await?;
    chat.bridge.intents.send(ChatIntent::Submit {
        text: "What teas are there?".to_owned(),
    });
    let asked = work
        .shows(|view| view.project(&key)?.asks.first().cloned())
        .await?;
    assert_eq!(asked.words, "Say what teas there are.");
    let count = work.ends.feed.latest().count();
    assert_eq!((count.ask, count.work, count.at_work), (1, 0, 1));

    let yes = Order::AnswerStart(asked.id, StartAnswer::Yes);
    assert!(matches!(work.make(yes).await?, Ok(Done::Heard)));
    work.task(1, answered).await?;
    // It goes on by itself once the task has answered, and what it heard
    // stands with what it says to that.
    let heard = |view: &ChatView| {
        let last = view.settled.last();
        view.live.is_none() && last.is_some_and(|last| last.tasks.is_some())
    };
    let view = chat_shows(&chat, heard).await?;
    let told = view.settled.last().and_then(|last| last.tasks.clone());
    let told = told.context("it heard of the task")?;
    assert_eq!(told.reports.len(), 1);
    assert_eq!(told.reports[0].task, 1);
    // The project hears that the answer is through a moment after the chat
    // has shown it. Then nothing is under way, and nothing else was asked of
    // the model: the coordinator twice, the agent, and the coordinator on
    // the news.
    work.shows(|view| (view.count() == Default::default()).then_some(()))
        .await?;
    assert_eq!(rig.model.requests().len(), 4);

    // With nothing under way and nobody there it is closed, so that a
    // terminal can have it. It opens again with what was said.
    let said = view.settled.len();
    drop(chat);
    work.leave();
    work.shows(|view| {
        let own = view.project(&key)?.coordinator.as_ref()?;
        (own.now == TaskNow::AtRest).then_some(())
    })
    .await?;
    let chat = work.open(COORDINATOR).await?;
    chat_shows(&chat, |view| view.settled.len() == said).await?;

    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn stopping_everything_takes_back_what_the_coordinator_asks() -> anyhow::Result<()> {
    let rig = Rig::start(starts_a_task()).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let asks = "coordinator_asks: true\n";
    let project = rig.project_with(&engine, &rig.shop(), asks).await?;
    let mut work = Work::on(&engine, &project)?;
    let key = Arc::clone(&work.key);
    let chat = work.open(COORDINATOR).await?;
    chat.bridge.intents.send(ChatIntent::Submit {
        text: "What teas are there?".to_owned(),
    });
    work.shows(|view| view.project(&key)?.asks.first().cloned())
        .await?;

    assert!(matches!(work.make(Order::StopAll).await?, Ok(Done::Heard)));
    work.shows(|view| {
        let now = view.project(&key)?;
        (now.is_stopped && now.asks.is_empty() && !now.is_under_way()).then_some(())
    })
    .await?;
    let latest = work.ends.feed.latest();
    let now = latest.project(&key).context("it is open")?;
    assert!(now.tasks.is_empty());

    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

/// Sells black tea without a command that asks.
#[cfg(unix)]
fn sells_it_unasked() -> Vec<Round> {
    let mut rounds = sells_black_tea();
    rounds.remove(2);
    rounds
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_a_file_brings_checks_nothing_before_a_yes() -> anyhow::Result<()> {
    let rig = Rig::start(sells_it_unasked()).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let lines = "check: grep black tea.txt\n";
    let project = rig.project_with(&engine, &rig.shop(), lines).await?;
    let mut work = Work::on(&engine, &project)?;
    let key = Arc::clone(&work.key);
    let check = work
        .shows(|view| view.checks_to_ask_about(&key).next().cloned())
        .await?;
    assert_eq!(check.command, "grep black tea.txt");
    assert!(work.ends.feed.latest().is_unconfined());

    let number = work.hand_out("Sell black tea", true).await?;
    let comes_to = |wanted: CheckOutcome| {
        move |task: &TaskView| {
            let check = task.task.check.as_ref();
            answered(task) && check.is_some_and(|check| check.outcome == wanted)
        }
    };
    work.task(
        number,
        comes_to(CheckOutcome::Undecided(Undecided::NotAgreed)),
    )
    .await?;

    // After a no they aren't asked again, and can still say yes.
    for agrees in [false, true] {
        let check = check.clone();
        let answered = work.make(Order::AnswerCheck { check, agrees }).await?;
        assert!(matches!(answered, Ok(Done::Heard)), "{answered:?}");
        work.shows(|view| {
            let is_asked = view.checks_to_ask_about(&key).next().is_some();
            let is_refused = view.checks_refused(&key).next().is_some();
            (!is_asked && is_refused != agrees).then_some(())
        })
        .await?;
    }
    let checks = work.make(Order::Check(number)).await?;
    assert!(matches!(checks, Ok(Done::Heard)), "{checks:?}");
    work.task(number, comes_to(CheckOutcome::Passed)).await?;
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn who_typed_a_command_has_agreed_to_it_and_can_try_it() -> anyhow::Result<()> {
    let rig = Rig::start(sells_black_tea()).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let (shop, command) = (rig.shop(), "grep black tea.txt");
    let text = format!("---\nname: Tea\nfolders: [{shop:?}]\ncheck: {command}\n---\n");
    let saves = Change::Save {
        to: SaveProjectTo::New,
        text: Arc::from(text),
        agrees: Typing::over(&[], rig.root.path().to_path_buf()).map(Arc::new),
    };
    let Outcome::Saved(project, None) = change(&engine, saves).await? else {
        anyhow::bail!("it is saved, and what they agreed to is kept");
    };

    let mut work = Work::on(&engine, &project)?;
    let mut tries = async |folder: &Path, command: &str| {
        let order = Order::Try {
            folder: folder.to_path_buf(),
            command: Arc::from(command),
        };
        work.make(order).await
    };
    let outcome = |tried: Result<Done, NotDone>| match tried {
        Ok(Done::Tried(check)) => Ok((check.outcome, check.printed)),
        other => Err(anyhow::anyhow!("{other:?}")),
    };
    // Nobody sells black tea yet.
    let (came, _) = outcome(tries(&shop, command).await?)?;
    assert_eq!(came, CheckOutcome::Failed(CheckFailure::Exited(1)));
    let (came, printed) = outcome(tries(&shop, "cat tea.txt").await?)?;
    assert_eq!((came, printed.trim()), (CheckOutcome::Passed, "green"));
    let elsewhere = tries(rig.root.path(), command).await?;
    assert!(
        matches!(
            elsewhere,
            Err(NotDone::Said(TaskError::NotItsFolder { .. }))
        ),
        "{elsewhere:?}"
    );
    let key = Arc::clone(&work.key);
    let view = work.ends.feed.latest();
    assert_eq!(view.checks_to_ask_about(&key).count(), 0);
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_change_that_clashes_is_fitted_by_its_agent_and_can_go_back() -> anyhow::Result<()> {
    let both = json!({"path": "tea.txt", "content": "black\nwhite\n"});
    let mut rounds = sells_black_tea();
    rounds.remove(2);
    rounds.extend([
        Round::tool_call("four", "read_file", json!({"path": "tea.txt"})),
        Round::tool_call("five", "write_file", both),
        Round::text("We sell both."),
    ]);
    let rig = Rig::start(rounds).await?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let project = rig.project(&engine, &rig.shop()).await?;
    let mut work = Work::on(&engine, &project)?;
    let number = work.hand_out("Sell black tea", true).await?;
    work.task(number, answered).await?;

    std::fs::write(rig.shop().join("tea.txt"), "white\n")?;
    let ran = Command::new("git")
        .args(["commit", "--quiet", "--all", "--message=White"])
        .current_dir(rig.shop())
        .output()?;
    anyhow::ensure!(ran.status.success(), "{ran:?}");
    let look = async |work: &mut Work| match work.make(Order::Look(number)).await? {
        Ok(Done::Looked(change)) => Ok(change),
        other => Err(anyhow::anyhow!("{other:?}")),
    };
    let before = look(&mut work).await?;
    assert!(
        matches!(before.fits, Err(NotMerged::Clashes(_))),
        "{:?}",
        before.fits
    );

    let fits = Order::Fit {
        number,
        change: before.id.clone(),
    };
    let fitted = work.make(fits.clone()).await?;
    assert!(matches!(fitted, Ok(Done::Heard)), "{fitted:?}");
    let says = |task: &TaskView| match &task.task.stage {
        TaskStage::Answered { said } => said == "We sell both.",
        _ => false,
    };
    work.task(number, says).await?;
    let after = look(&mut work).await?;
    assert!(after.fits.is_ok() && after.has_other_version);
    assert_ne!(after.id, before.id);
    // The one that they saw is no more, so nothing is done for it.
    let again = work.make(fits).await?;
    assert!(again.is_err(), "{again:?}");

    let swap = Order::Swap {
        number,
        change: after.id.clone(),
    };
    let swapped = work.make(swap).await?;
    assert!(matches!(swapped, Ok(Done::Heard)), "{swapped:?}");
    assert_eq!(look(&mut work).await?.id, before.id);
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}
