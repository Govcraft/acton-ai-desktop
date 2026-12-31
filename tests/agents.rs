//! Agents, through the real engine and the real actors, with no window: what
//! the page reads, saves, renames and deletes, and what becomes of a change
//! when somebody else changed the file first.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::agents::{AgentChangeError, AgentFile, AgentSource, ChosenAgent, SaveAgentTo};
use acton_ai::agreements::Answer;
use acton_ai::config::conversation::NotChosen;
use acton_ai::instructions::Standing;
use acton_ai::providers::ProviderLocation;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::agents::state::{self, Change, Now};
use acton_ai_desktop::agents::{self, AgentsView, Intent, Outcome, Places};
use acton_ai_desktop::bridge::{Bridge, Feed};
use acton_ai_desktop::chat::{ChatView, GoOnWith, Intent as ChatIntent};
use acton_ai_desktop::engine::{self, Background, Engine, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin};

use acton_ai_testkit::{MockServer, Round};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Test = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

const REVIEWER: &str = "---\n# The second opinion.\nname: reviewer\ndescription: Looks for \
                        faults.\n---\nName the line.\n";

/// A setup file, the person's own agents, and a project for the tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    project: tempfile::TempDir,
}

impl Rig {
    async fn start() -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start_looping(vec![Round::text("Yes.")]).await,
            config: tempfile::tempdir()?,
            project: tempfile::tempdir()?,
        })
    }

    fn own(&self) -> PathBuf {
        self.config.path().join("own")
    }

    async fn open(&self) -> Fallible<Opened> {
        self.open_with("").await
    }

    /// The same with more in the setup's file.
    async fn open_with(&self, more: &str) -> Fallible<Opened> {
        let file = self.config.path().join("config.toml");
        let provider = self.model.provider_toml("local", "model-a");
        std::fs::write(
            &file,
            format!(
                "default_provider = \"local\"\n\n{provider}\n[sandbox]\nenabled = false\n{more}"
            ),
        )?;
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file,
        }])
        .map_err(|problem| format!("{problem:?}"))?;
        let background = Background {
            agents: Places {
                answers: Some(self.config.path().join("app/agreed-files.jsonl")),
                own: Some(self.own()),
            },
            ..Background::default()
        };
        let folder = Ok(self.project.path().to_path_buf());
        let picked = Remembered::default();
        engine::open_counting(Some(setup), &picked, None, folder, None, None, background)
            .await
            .map_err(|problem| format!("{problem:?}").into())
    }
}

fn write(file: &Path, text: &str) -> Test {
    std::fs::create_dir_all(file.parent().ok_or("a file is in a folder")?)?;
    std::fs::write(file, text)?;
    Ok(())
}

/// Has the files read again, and waits for a list that is as `wanted`.
async fn look(engine: &Engine, wanted: impl Fn(&AgentsView) -> bool) -> Fallible<AgentsView> {
    let agents::Bridge { intents, mut feed } = engine.agents();
    intents.send(Intent::Look);
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if view.list.is_some() && wanted(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err("the agents are published no more".into());
            }
        }
    })
    .await
    .map_err(|_| format!("the agents are still {:?}", feed.latest()))?
}

/// Has a change made, and waits until it is known what came of it.
async fn make(engine: &Engine, change: Change) -> Fallible<(Outcome, AgentsView)> {
    let agents::Bridge { intents, mut feed } = engine.agents();
    let id = intents.make(change);
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if let Some(outcome) = view.came_of(&id) {
                return Ok((outcome.clone(), view));
            }
            if !feed.changed().await {
                return Err("the agents are published no more".into());
            }
        }
    })
    .await?
}

fn save(to: SaveAgentTo, text: &str) -> Change {
    Change::Save {
        to,
        text: Arc::from(text),
    }
}

#[tokio::test]
async fn the_page_has_the_persons_agents_and_the_projects_apart() -> Test {
    let rig = Rig::start().await?;
    write(&rig.own().join("reviewer.md"), REVIEWER)?;
    let project = rig.project.path().join(".agents/agents/porter.md");
    write(
        &project,
        "---\nname: porter\ndescription: Moves.\n---\nGo.\n",
    )?;
    write(&rig.own().join("broken.md"), "no settings at all")?;
    let opened = rig.open().await?;

    let view = look(&opened.engine, |view| view.named("reviewer").is_some()).await?;
    let own = view.named("reviewer").ok_or("the person's own is there")?;
    assert_eq!(own.source, AgentSource::Own);
    assert!(own.standing.in_force());
    let porter = view.named("porter").ok_or("the project's is there")?;
    assert_eq!(porter.source, AgentSource::Project);
    assert!(!porter.standing.in_force(), "nobody has agreed to it");
    let list = view.list.ok_or("there is a list")?;
    assert_eq!(
        list.problems().len(),
        1,
        "the file that is no agent is named"
    );

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn an_agent_is_made_renamed_and_deleted() -> Test {
    let rig = Rig::start().await?;
    let opened = rig.open().await?;
    let engine = &opened.engine;

    let new = SaveAgentTo::New(AgentSource::Own);
    let (outcome, view) = make(engine, save(new, REVIEWER)).await?;
    assert!(matches!(outcome, Outcome::Saved(_)), "{outcome:?}");
    let made = view.named("reviewer").ok_or("the list has the new one")?;
    let text = std::fs::read_to_string(rig.own().join("reviewer.md"))?;
    assert_eq!(text, REVIEWER, "the file is as it was written");

    let renamed = REVIEWER.replace("name: reviewer", "name: second-opinion");
    let over = SaveAgentTo::Over(made.shown.clone());
    let (outcome, view) = make(engine, save(over, &renamed)).await?;
    assert!(matches!(outcome, Outcome::Saved(_)), "{outcome:?}");
    assert!(view.named("reviewer").is_none());
    assert!(!rig.own().join("reviewer.md").exists());
    let now = view.named("second-opinion").ok_or("it has its new name")?;

    let (outcome, view) = make(engine, Change::Remove(now.shown.clone())).await?;
    assert!(matches!(outcome, Outcome::Removed), "{outcome:?}");
    assert!(view.named("second-opinion").is_none());
    assert!(!rig.own().join("second-opinion.md").exists());

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn what_somebody_else_wrote_meanwhile_is_neither_overwritten_nor_deleted() -> Test {
    let rig = Rig::start().await?;
    let file = rig.own().join("reviewer.md");
    write(&file, REVIEWER)?;
    let opened = rig.open().await?;
    let engine = &opened.engine;
    let view = look(engine, |view| view.named("reviewer").is_some()).await?;
    let shown = view.named("reviewer").ok_or("it is there")?.shown.clone();

    let theirs = REVIEWER.replace("Name the line.", "Name the file.");
    write(&file, &theirs)?;
    let mine = REVIEWER.replace("Name the line.", "Name the input.");
    let changes = [
        save(SaveAgentTo::Over(shown.clone()), &mine),
        Change::Remove(shown),
    ];
    for change in changes {
        let (outcome, view) = make(engine, change).await?;
        assert!(
            matches!(
                outcome,
                Outcome::NotChanged(AgentChangeError::ChangedSince { .. })
            ),
            "{outcome:?}"
        );
        assert_eq!(std::fs::read_to_string(&file)?, theirs);
        // The page can show at once what is there now.
        let now = view.named("reviewer").ok_or("it is still there")?;
        assert!(now.agent.instructions.contains("Name the file."));
    }

    opened.engine.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_projects_agent_is_used_after_a_yes_and_until_its_file_changes() -> Test {
    let rig = Rig::start().await?;
    let file = rig.project.path().join(".agents/agents/porter.md");
    let text = "---\nname: porter\ndescription: Moves.\n---\nGo.\n";
    write(&file, text)?;
    let opened = rig.open().await?;
    let engine = &opened.engine;
    let view = look(engine, |view| view.named("porter").is_some()).await?;
    let shown = view.named("porter").ok_or("it is there")?.shown.clone();

    // The person reads the one, and somebody writes another.
    write(&file, &text.replace("Go.", "Send it all away."))?;
    let (outcome, view) = make(engine, Change::Answer(shown.clone(), Answer::Use)).await?;
    assert!(matches!(outcome, Outcome::NotAnswered(_)), "{outcome:?}");
    let now = view.named("porter").ok_or("it is still there")?;
    assert_ne!(now.shown, shown, "the page can ask about what is there now");
    assert!(!now.standing.in_force());

    // To a chat that has the one before, it waits for a yes, or was left out
    // after a no.
    let kept = AgentFile::parse(text, "porter")?;
    let list = view.list.as_deref();
    assert!(matches!(state::now(&kept, list), Now::Asks(_)));
    let no = Change::Answer(now.shown.clone(), Answer::LeaveOut);
    let (_, after) = make(engine, no).await?;
    let list = after.list.as_deref();
    assert!(matches!(state::now(&kept, list), Now::LeftOut(_)));

    let yes = Change::Answer(now.shown.clone(), Answer::Use);
    let (outcome, view) = make(engine, yes).await?;
    assert!(
        matches!(outcome, Outcome::Answered(Answer::Use)),
        "{outcome:?}"
    );
    let used = view.named("porter").ok_or("it is still there")?;
    assert!(used.standing.in_force());

    write(&file, text)?;
    let view = look(engine, |view| {
        let porter = view.named("porter");
        porter.is_some_and(|porter| porter.shown == shown)
    })
    .await?;
    let porter = view.named("porter").ok_or("it is still there")?;
    assert_eq!(porter.standing, Standing::Changed { was: Answer::Use });

    opened.engine.shutdown().await?;
    Ok(())
}

/// Waits until the chat is as `wanted`, which `what` says in words.
async fn until(
    feed: &mut Feed,
    what: &str,
    wanted: impl Fn(&ChatView) -> bool,
) -> Fallible<ChatView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err("the chat is published no more".into());
            }
        }
    })
    .await
    .map_err(|_| format!("waited too long for {what}: {:?}", feed.latest()))?
}

/// What the model was told first in its last request.
fn told(model: &MockServer) -> String {
    let requests = model.requests();
    requests.last().map_or_else(String::new, |last| {
        last["messages"][0]["content"].to_string()
    })
}

#[tokio::test]
async fn a_chat_runs_as_an_agent_from_the_next_message_and_as_none_again() -> Test {
    let rig = Rig::start().await?;
    let file = rig.own().join("reviewer.md");
    write(&file, REVIEWER)?;
    let Opened { engine, bridge, .. } = rig.open().await?;
    let Bridge { intents, mut feed } = bridge;
    let list = look(&engine, |view| view.named("reviewer").is_some()).await?;
    let found = list.named("reviewer").ok_or("it is there")?;
    let ask = |text: &str| {
        intents.send(ChatIntent::Submit {
            text: text.to_owned(),
        });
    };
    let runs_as = |view: &ChatView| view.settings.own.agent().map(|agent| agent.name.clone());

    let agent = Some(Box::new(ChosenAgent::from(found)));
    intents.send(ChatIntent::RunAs {
        agent,
        agreed: None,
    });
    ask("Right?");
    let view = until(&mut feed, "the first answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(runs_as(&view).as_deref(), Some("reviewer"));
    assert_eq!(view.settled[1].agent.as_deref(), Some("reviewer"));
    assert!(told(&rig.model).contains("Name the line."));

    // The chat keeps what it took, and the list knows of the difference.
    write(&file, &REVIEWER.replace("Name the line.", "Name the file."))?;
    let kept = view.settings.own.agent().ok_or("it has one")?.clone();
    look(&engine, |view| {
        let list = view.list.as_deref();
        list.is_some_and(|list| list.changed_since(&kept).is_some())
    })
    .await?;
    ask("And there?");
    until(&mut feed, "the second answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    assert!(told(&rig.model).contains("Name the line."));

    intents.send(ChatIntent::RunAs {
        agent: None,
        agreed: None,
    });
    ask("And now?");
    let view = until(&mut feed, "the third answer", |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    assert_eq!(runs_as(&view), None);
    assert_eq!(view.settled[5].agent, None);
    assert!(!told(&rig.model).contains("Name the line."));

    // The model is told what is true of the tools it has.
    let every = "You have tools that read and change files and run commands in the folder";
    assert!(told(&rig.model).contains(every));
    let mut few = found.agent.clone();
    few.tools = Some(vec!["calculate".to_owned()]);
    intents.send(ChatIntent::RunAs {
        agent: Some(Box::new(few.into())),
        agreed: None,
    });
    ask("How much?");
    until(&mut feed, "the fourth answer", |view| {
        view.live.is_none() && view.settled.len() == 8
    })
    .await?;
    let said = told(&rig.model);
    assert!(!said.contains(every), "{said}");
    assert!(
        said.contains("one tool, `calculate`, and no other."),
        "{said}"
    );
    intents.send(ChatIntent::RunAs {
        agent: None,
        agreed: None,
    });
    until(&mut feed, "no agent", |view| runs_as(view).is_none()).await?;

    // One that can't answer here is not taken, and the chat stays as it was.
    let mut far = found.agent.clone();
    far.provider = Some("nobody-has-it".to_owned());
    intents.send(ChatIntent::RunAs {
        agent: Some(Box::new(far.into())),
        agreed: None,
    });
    let view = until(&mut feed, "the refusal", |view| view.not_taken.is_some()).await?;
    assert_eq!(runs_as(&view), None);
    assert_eq!(rig.model.request_count(), 4);

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn an_agent_that_leads_elsewhere_is_taken_only_with_a_yes_to_that_place() -> Test {
    let far = "\n[providers.far]\ntype = \"openai\"\nmodel = \"model-b\"\n\
               base_url = \"https://api.example.com/v1\"\napi_key = \"none\"\n";
    let rig = Rig::start().await?;
    let Opened { engine, bridge, .. } = rig.open_with(far).await?;
    let Bridge { intents, mut feed } = bridge;
    let ask = |text: &str| {
        intents.send(ChatIntent::Submit {
            text: text.to_owned(),
        });
    };
    ask("Right?");
    until(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    let mut agent = AgentFile::new("porter", "Moves.");
    agent.provider = Some("far".to_owned());
    let run_as = |agreed| {
        intents.send(ChatIntent::RunAs {
            agent: Some(Box::new(agent.clone().into())),
            agreed,
        });
    };
    run_as(None);
    let view = until(&mut feed, "the refusal", |view| view.not_taken.is_some()).await?;
    let last = view.not_taken.ok_or("it was refused")?;
    let NotChosen::SentElsewhere { to } = &*last.why else {
        return Err(format!("refused for another reason: {:?}", last.why).into());
    };
    assert_eq!(*to, ProviderLocation::at("https://api.example.com/v1"));
    assert_eq!(
        last.pick,
        Some(GoOnWith::Agent(Some(Arc::new(agent.clone().into())))),
        "the window can ask about it"
    );
    assert!(view.settings.own.agent().is_none());

    // A yes to another place is none to this one.
    run_as(Some(ProviderLocation::at("https://else.example.com")));
    until(&mut feed, "the second refusal", |view| {
        view.not_taken.as_ref().is_some_and(|last| last.nth == 2)
    })
    .await?;
    run_as(Some(to.clone()));
    let view = until(&mut feed, "the agent", |view| {
        view.settings.own.agent().is_some()
    })
    .await?;
    assert_eq!(view.not_taken.map(|last| last.nth), Some(2));

    engine.shutdown().await?;
    Ok(())
}
