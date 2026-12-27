//! The skills of a setup file, through the real engine and the real actors,
//! with no window. The model is a script that looks at the list and then
//! reads the one skill there is.

use std::path::Path;
use std::time::Duration;

use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Consent, Intent};
use acton_ai_desktop::engine::{self, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_desktop::trust::{Folder, NoFolder};
use acton_ai_testkit::{MockServer, Round, tool_named, tool_results};
use serde_json::json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

const SKILL: &str = "---\nname: release-notes\ndescription: Write release notes.\n---\n\n\
                     Start with what changed for the reader.\n";

/// The model, a setup file, and a folder for the tools.
struct Rig {
    model: MockServer,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Rig {
    async fn start(rounds: Vec<Round>) -> Fallible<Self> {
        Ok(Self {
            model: MockServer::start_looping(rounds).await,
            config: tempfile::tempdir()?,
            folder: tempfile::tempdir()?,
        })
    }

    /// Writes a skill in the tools' folder.
    fn keep(&self, name: &str, text: &str) -> Outcome {
        let file = self.folder.path().join(name);
        std::fs::create_dir_all(file.parent().ok_or("a file is in a folder")?)?;
        std::fs::write(file, text)?;
        Ok(())
    }

    /// The engine on a setup file with `rest` after the model.
    async fn open_in(&self, folder: Folder, rest: &str) -> Result<Opened, Problem> {
        let file = self.config.path().join("config.toml");
        let text = format!(
            "default_provider = \"local\"\n\n{}\n[sandbox]\nenabled = false\n\n{rest}",
            self.model.provider_toml("local", "model-a"),
        );
        std::fs::write(&file, text).expect("the setup file is written");
        let setup = setup::read(&[Candidate {
            origin: Origin::Own,
            file,
        }])?;
        engine::open_signed(Some(setup), &Remembered::default(), None, folder, None).await
    }

    async fn open(&self, rest: &str) -> Result<Opened, Problem> {
        self.open_in(Ok(self.folder.path().to_owned()), rest).await
    }

    /// Whether the last request offered the model the two tools for skills,
    /// and whether it told the model about them.
    fn offered_and_told(&self) -> Fallible<(bool, bool)> {
        let request = self.model.requests().pop().ok_or("nothing was sent")?;
        let offered = ["list_skills", "activate_skill"]
            .iter()
            .all(|tool| tool_named(&request, tool).is_some());
        let told = request["messages"]
            .to_string()
            .contains("keeps skills for you");
        Ok((offered, told))
    }
}

/// Asks once and waits for the answer.
async fn ask(bridge: &mut Bridge) -> Fallible<ChatView> {
    bridge.intents.send(Intent::Submit {
        text: "Write the release notes.".to_owned(),
    });
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if view.live.is_none() && view.settled.len() == 2 {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before the answer".into());
            }
        }
    })
    .await?
}

/// A problem with the setup as an error of the test.
fn named(problem: Problem) -> String {
    format!("{problem:?}")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_reads_a_skill_of_the_folder_and_nobody_is_asked() -> Outcome {
    let rig = Rig::start(vec![
        Round::tool_call("call_1", "list_skills", json!({})),
        Round::tool_call(
            "call_2",
            "activate_skill",
            json!({ "name": "release-notes" }),
        ),
        Round::text("Done."),
    ])
    .await?;
    rig.keep("skills/release-notes/SKILL.md", SKILL)?;
    // A path with no folder in front is looked for where the chat is, and
    // not where the app was started.
    let Opened {
        engine, mut bridge, ..
    } = rig
        .open("[skills]\npaths = [\"skills\"]\n")
        .await
        .map_err(named)?;

    let tools = engine.tools();
    let [skill] = tools.skills() else {
        return Err(format!("one skill was kept: {:?}", tools.skills()).into());
    };
    assert_eq!(&*skill.name, "release-notes");
    assert_eq!(&*skill.description, "Write release notes.");
    assert!(
        skill
            .file
            .ends_with(Path::new("skills/release-notes/SKILL.md"))
    );

    let view = ask(&mut bridge).await?;

    assert_eq!(rig.offered_and_told()?, (true, true));
    let calls = &view.settled[1].tools;
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| call.consent == Consent::NotAsked));
    let request = rig.model.requests().pop().ok_or("nothing was sent")?;
    let results = format!("{:?}", tool_results(&request));
    assert!(
        results.contains("Start with what changed for the reader."),
        "{results}"
    );

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_without_skills_offers_none() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    rig.keep("skills/release-notes.md", SKILL)?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;

    ask(&mut bridge).await?;

    assert_eq!(rig.offered_and_told()?, (false, false));
    assert!(engine.tools().skills().is_empty());
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_tools_is_given_no_skills() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    // The place is not even looked at, so one that is gone stops nothing.
    let Opened {
        engine, mut bridge, ..
    } = rig
        .open_in(
            Err(NoFolder::Home),
            "[skills]\npaths = [\"/no/such/place\"]\n",
        )
        .await
        .map_err(named)?;

    ask(&mut bridge).await?;

    assert_eq!(rig.offered_and_told()?, (false, false));
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_on_without_a_place_that_is_not_there_and_names_it() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;

    let Opened {
        engine,
        tools,
        mut bridge,
        ..
    } = rig
        .open("[skills]\npaths = [\"gone\"]\n")
        .await
        .map_err(named)?;

    let missing = tools.missing().ok_or("a place is missing")?;
    assert_eq!(missing.skills.len(), 1);
    assert_eq!(*missing.skills[0].path, *rig.folder.path().join("gone"));
    assert!(tools.skills().is_empty());

    ask(&mut bridge).await?;
    engine.shutdown().await?;
    Ok(())
}
