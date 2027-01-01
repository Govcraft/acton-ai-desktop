//! The person's projects, through the real engine and the real actors, with
//! no window: what the page reads, saves and deletes, that every engine of
//! the person's shows the same ones, and what becomes of a change when
//! somebody else changed the file first.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::projects::{ProjectChangeError, SaveProjectTo};
use acton_ai_desktop::engine::{Engine, Launch, Model, ToolSetup};
use acton_ai_desktop::home::Home;
use acton_ai_desktop::projects::state::Change;
use acton_ai_desktop::projects::{Bridge, Outcome, ProjectsView};
use acton_ai_desktop::setup::{self, Candidate, Origin};
use acton_ai_desktop::trust::NoFolder;
use acton_ai_testkit::{MockServer, Round};
use anyhow::Context as _;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(60);

const SHOP: &str = "---\n# Opens in May.\nname: The shop\ngoal: Sell tea\nproviders: [local]\n\
                    color: red\n---\nBe kind to customers.\n";

/// A setup file, and the folder of the person's projects.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
}

impl Rig {
    async fn start() -> anyhow::Result<Self> {
        let model = MockServer::start_looping(vec![Round::text("Yes.")]).await;
        let config = tempfile::tempdir()?;
        let provider = model.provider_toml("local", "model-a");
        std::fs::write(
            config.path().join("config.toml"),
            format!("default_provider = \"local\"\n\n{provider}\n[sandbox]\nenabled = false\n"),
        )?;
        Ok(Self { model, config })
    }

    fn projects(&self) -> PathBuf {
        self.config.path().join("projects")
    }

    /// What the engines of the person share.
    async fn home(&self) -> anyhow::Result<Home> {
        Home::launch(&self.launch()?).await
    }

    /// An engine beside `home`.
    async fn open(&self, home: &Home) -> anyhow::Result<Engine> {
        let home = Some(home.shared());
        let launch = Launch {
            home,
            ..self.launch()?
        };
        Ok(Engine::launch(launch).await?.0)
    }

    fn launch(&self) -> anyhow::Result<Launch> {
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file: self.config.path().join("config.toml"),
        }])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
        let tools = ToolSetup::Off(NoFolder::Home);
        Ok(Launch {
            source: Some(setup.source),
            projects: Some(self.projects()),
            ..Launch::new(Model::Configured(Box::new(setup.config)), tools)
        })
    }
}

fn ends_of(engine: &Engine) -> anyhow::Result<Bridge> {
    engine.projects().context("this engine has the projects")
}

/// Waits until a window of `engine` is shown what is `wanted`.
async fn shows(
    engine: &Engine,
    wanted: impl Fn(&ProjectsView) -> bool,
) -> anyhow::Result<ProjectsView> {
    let Bridge { mut feed, .. } = ends_of(engine)?;
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            anyhow::ensure!(feed.changed().await, "the projects are published no more");
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

/// Has a change made, and waits until it is known what came of it.
async fn make(engine: &Engine, change: Change) -> anyhow::Result<(Outcome, ProjectsView)> {
    let id = ends_of(engine)?.intents.make(change);
    let view = shows(engine, |view| view.came_of(&id).is_some()).await?;
    let outcome = view.came_of(&id).cloned();
    Ok((outcome.context("it came to something")?, view))
}

fn save(to: SaveProjectTo, text: &str) -> Change {
    let text = Arc::from(text);
    Change::Save {
        to,
        text,
        agrees: None,
    }
}

fn has(view: &ProjectsView, key: &str) -> bool {
    let list = view.list.as_ref();
    list.is_some_and(|list| list.get(key).is_some())
}

#[tokio::test]
async fn a_project_is_made_and_deleted_and_every_engine_shows_it() -> anyhow::Result<()> {
    let rig = Rig::start().await?;
    let home = rig.home().await?;
    let one = rig.open(&home).await?;
    let other = rig.open(&home).await?;

    let (outcome, view) = make(&one, save(SaveProjectTo::New, SHOP)).await?;
    assert!(matches!(outcome, Outcome::Saved(..)), "{outcome:?}");
    let file = rig.projects().join("the-shop.md");
    assert_eq!(std::fs::read_to_string(&file)?, SHOP);
    let list = view.list.context("there is a list")?;
    let made = list.get("the-shop").context("the list has the new one")?;
    assert_eq!(made.project.goal.as_deref(), Some("Sell tea"));
    shows(&other, |view| has(view, "the-shop")).await?;

    let remove = Change::Remove(made.shown.clone());
    let (outcome, view) = make(&other, remove).await?;
    assert!(matches!(outcome, Outcome::Removed), "{outcome:?}");
    assert!(!has(&view, "the-shop") && !file.exists());
    shows(&one, |view| !has(view, "the-shop")).await?;

    one.shutdown().await?;
    other.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn what_somebody_else_wrote_meanwhile_is_neither_overwritten_nor_deleted()
-> anyhow::Result<()> {
    let rig = Rig::start().await?;
    let file = rig.projects().join("shop.md");
    std::fs::create_dir_all(rig.projects())?;
    std::fs::write(&file, SHOP)?;
    let home = rig.home().await?;
    let engine = rig.open(&home).await?;
    let view = shows(&engine, |view| has(view, "shop")).await?;
    let list = view.list.context("there is a list")?;
    let shown = list.get("shop").context("it is there")?.shown.clone();

    let theirs = SHOP.replace("Sell tea", "Sell coffee");
    std::fs::write(&file, &theirs)?;
    let mine = SHOP.replace("Sell tea", "Sell cake");
    let changes = [
        save(SaveProjectTo::Over(shown.clone()), &mine),
        Change::Remove(shown),
    ];
    for change in changes {
        let (outcome, view) = make(&engine, change).await?;
        let text = theirs.as_str().into();
        let refused = Outcome::NotChanged(ProjectChangeError::ChangedSince { text });
        assert_eq!(outcome, refused);
        assert_eq!(std::fs::read_to_string(&file)?, theirs);
        // The page shows the file as it is now, to save over that.
        let list = view.list.context("there is a list")?;
        let now = list.get("shop").context("it is still there")?;
        assert_eq!(now.text.as_ref(), theirs);
    }
    assert_eq!(rig.model.requests().len(), 0, "no model has a part in this");
    engine.shutdown().await?;
    home.shutdown().await?;
    Ok(())
}
