//! Skills, through the real engine and the real actors, with no window: the
//! ones of a setup file, which a scripted model looks at by itself, and the
//! ones a person starts by their name, a project's among them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use acton_ai::agreements::{Answer, FileShown};
use acton_ai::skills::{OfferedSkill, SkillSource};
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Consent, Intent, NotSent};
use acton_ai_desktop::engine::{self, Background, Engine, Opened};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_desktop::skills::{self, Became, Places, SkillsView};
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
        let background = Background {
            skills: Some(Places {
                answers: self.config.path().join("app/agreed-files.jsonl"),
                own: Some(self.config.path().join("own")),
            }),
            ..Background::default()
        };
        let picked = Remembered::default();
        engine::open_counting(Some(setup), &picked, None, folder, None, None, background).await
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
            .contains("There are skills for you");
        Ok((offered, told))
    }
}

fn send(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

/// Waits until the chat is as `wanted` says.
async fn until(bridge: &mut Bridge, wanted: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before".into());
            }
        }
    })
    .await?
}

/// Whether nothing runs and this many rows are over.
fn at_rest(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.settled.len() == rows
}

/// Asks once and waits for the answer.
async fn ask(bridge: &mut Bridge) -> Fallible<ChatView> {
    send(bridge, "Write the release notes.");
    until(bridge, at_rest(2)).await
}

/// A skill as a front end shows it.
#[derive(Clone, Debug)]
struct Skill {
    name: String,
    description: String,
    file: PathBuf,
    source: SkillSource,
    asks_first: bool,
    /// The file as the person is shown it, for one of the project.
    shown: Option<FileShown>,
}

impl From<OfferedSkill<'_>> for Skill {
    fn from(offered: OfferedSkill<'_>) -> Self {
        Self {
            name: offered.skill.name().to_owned(),
            description: offered.skill.description().to_owned(),
            file: offered.skill.info.path.clone(),
            source: offered.source,
            asks_first: offered.asks_first(),
            shown: offered.project.map(|theirs| theirs.shown.clone()),
        }
    }
}

/// The skills `view` has.
fn there(view: &SkillsView) -> Vec<Skill> {
    let read = view.read.as_deref();
    let all = read.map_or_else(Vec::new, |read| read.all(skills::is_command));
    all.into_iter().map(Skill::from).collect()
}

/// The skills the engine has.
fn kept(engine: &Engine) -> Vec<Skill> {
    there(&engine.skills().feed.latest())
}

/// Has the folders looked at again, and waits until the skills are as
/// `wanted` says.
async fn look(engine: &Engine, wanted: impl Fn(&[Skill]) -> bool) -> Fallible<Vec<Skill>> {
    let skills::Bridge { answers, mut feed } = engine.skills();
    answers.look();
    tokio::time::timeout(PATIENCE, async {
        loop {
            let there = there(&feed.latest());
            if wanted(&there) {
                return Ok(there);
            }
            if !feed.changed().await {
                return Err("the skills are published no more".into());
            }
        }
    })
    .await?
}

/// Answers about a project's skill, and waits until it is known what became
/// of that.
async fn say(engine: &Engine, shown: &FileShown, answer: Answer) -> Fallible<SkillsView> {
    let skills::Bridge { answers, mut feed } = engine.skills();
    let _ = feed.latest();
    answers.send(shown.clone(), answer);
    tokio::time::timeout(PATIENCE, async {
        while feed.changed().await {
            let view = feed.latest();
            if view.became(shown, answer) != Became::Waits {
                return Ok(view);
            }
        }
        Err("the skills are published no more".into())
    })
    .await?
}

/// What the model was sent last, as one text.
fn last_sent(rig: &Rig) -> Fallible<String> {
    let request = rig.model.requests().pop().ok_or("nothing was sent")?;
    let messages = request["messages"].as_array().cloned();
    let last = messages.and_then(|mut all| all.pop());
    Ok(last.ok_or("a message was sent")?.to_string())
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

    let kept = kept(&engine);
    let [skill] = &kept[..] else {
        return Err(format!("one skill is there: {kept:?}").into());
    };
    assert_eq!(skill.name, "release-notes");
    assert_eq!(skill.source, SkillSource::Configured);
    assert_eq!(skill.description, "Write release notes.");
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
    assert!(kept(&engine).is_empty());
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
    assert!(kept(&engine).is_empty());

    ask(&mut bridge).await?;
    engine.shutdown().await?;
    Ok(())
}

const REVIEW: &str = "---\nname: review\ndescription: Look a change over.\n---\n\n\
                      Read $0 twice before you say anything.\n";

/// Where a project keeps it.
const THEIRS: &str = ".agents/skills/review/SKILL.md";

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_of_the_persons_own_goes_with_the_line_that_starts_it() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    let own = rig.config.path().join("own/review");
    std::fs::create_dir_all(&own)?;
    std::fs::write(own.join("SKILL.md"), REVIEW)?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;
    assert_eq!(kept(&engine)[0].source, SkillSource::Personal);

    send(&bridge, "/review main.rs");
    let view = until(&mut bridge, at_rest(2)).await?;

    let sent = last_sent(&rig)?;
    assert!(sent.contains("/review main.rs"), "{sent}");
    assert!(sent.contains("Read main.rs twice"), "{sent}");
    // The chat shows the line the person typed, and the skill beside it.
    let asked = &view.settled[0];
    assert_eq!(&*asked.text, "/review main.rs");
    let skill = asked.skill.as_ref().ok_or("the row names the skill")?;
    assert_eq!(&*skill.name, "review");
    assert_eq!(&*skill.text, "Read main.rs twice before you say anything.");
    assert_eq!(view.settled[1].skill, None);

    // Asked again, it is the same message.
    bridge.intents.send(Intent::Retry);
    let more = |view: &ChatView| view.live.is_none() && view.settled.len() > 2;
    let view = until(&mut bridge, more).await?;
    assert_eq!(last_sent(&rig)?, sent);
    let rows = view.settled.len();

    // A line that names no skill is a text like any other.
    send(&bridge, "/usr/bin/env is where?");
    let view = until(&mut bridge, at_rest(rows + 2)).await?;
    assert_eq!(view.settled[rows].skill, None);
    assert!(last_sent(&rig)?.contains("/usr/bin/env is where?"));

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_skill_reaches_the_model_only_after_a_yes() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    rig.keep(THEIRS, REVIEW)?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;
    let [skill] = &kept(&engine)[..] else {
        return Err("the project has one skill".into());
    };
    assert!(skill.source == SkillSource::Project && skill.asks_first);
    let shown = skill.shown.clone().ok_or("it can be answered about")?;

    // Whoever sends it without asking gets it back.
    send(&bridge, "/review main.rs");
    let view = until(&mut bridge, |view| !view.returned.is_empty()).await?;
    assert_eq!(view.returned[0].why, NotSent::AsksFirst("review".into()));
    assert_eq!(&*view.returned[0].text, "/review main.rs");
    assert_eq!(rig.model.request_count(), 0);

    let view = say(&engine, &shown, Answer::Use).await?;
    assert_eq!(view.became(&shown, Answer::Use), Became::Kept);
    send(&bridge, "/review main.rs");
    until(&mut bridge, at_rest(2)).await?;
    assert!(last_sent(&rig)?.contains("Read main.rs twice"));

    say(&engine, &shown, Answer::LeaveOut).await?;
    send(&bridge, "/review main.rs");
    until(&mut bridge, |view| view.returned.len() == 2).await?;
    assert_eq!(rig.model.request_count(), 1);
    engine.shutdown().await?;

    // The answer is kept for the next chat, until the file changes.
    let Opened { engine, .. } = rig.open("").await.map_err(named)?;
    assert!(kept(&engine)[0].asks_first);
    say(&engine, &shown, Answer::Use).await?;
    engine.shutdown().await?;
    let Opened { engine, .. } = rig.open("").await.map_err(named)?;
    assert!(!kept(&engine)[0].asks_first);
    engine.shutdown().await?;
    rig.keep(THEIRS, &REVIEW.replace("twice", "once"))?;
    let Opened { engine, .. } = rig.open("").await.map_err(named)?;
    assert!(kept(&engine)[0].asks_first);
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_to_a_file_that_changed_meanwhile_does_not_count() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    rig.keep(THEIRS, REVIEW)?;
    let Opened { engine, .. } = rig.open("").await.map_err(named)?;
    let shown = kept(&engine)[0].shown.clone().ok_or("it is a project's")?;
    let mut other = shown.clone();
    other.content_hash = "0".repeat(shown.content_hash.len());

    let view = say(&engine, &other, Answer::Use).await?;

    assert_eq!(view.became(&other, Answer::Use), Became::Gone);
    assert!(view.trouble.is_some());
    assert!(kept(&engine)[0].asks_first);
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_to_a_text_that_changed_brings_the_one_that_is_there_now() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    rig.keep(THEIRS, REVIEW)?;
    let Opened { engine, .. } = rig.open("").await.map_err(named)?;
    let shown = kept(&engine)[0].shown.clone().ok_or("it is a project's")?;
    rig.keep(THEIRS, &REVIEW.replace("twice", "once"))?;
    // The person still reads the text before.
    look(&engine, |there| there[0].shown.as_ref() != Some(&shown)).await?;

    let view = say(&engine, &shown, Answer::Use).await?;

    assert_eq!(view.became(&shown, Answer::Use), Became::Gone);
    let there = there(&view);
    assert!(there[0].asks_first);
    let now = there[0].shown.clone().ok_or("it is a project's")?;
    let view = say(&engine, &now, Answer::Use).await?;
    assert_eq!(view.became(&now, Answer::Use), Became::Kept);
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_open_notices_what_is_added_changed_and_taken_away() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;
    assert!(kept(&engine).is_empty());
    let own = rig.config.path().join("own/review");
    std::fs::create_dir_all(&own)?;
    std::fs::write(own.join("SKILL.md"), REVIEW)?;

    // The line itself has the folders looked at, so it starts a skill that
    // nobody has seen yet, and what is sent behind it stays behind it.
    send(&bridge, "/review main.rs");
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(4)).await?;
    assert_eq!(&*view.settled[0].text, "/review main.rs");
    assert!(view.settled[0].skill.is_some());
    assert_eq!(&*view.settled[2].text, "And now?");
    // The model can read it by itself from now on.
    assert!(rig.offered_and_told()?.0);
    let there = look(&engine, |there| there.len() == 1).await?;
    assert_eq!(there[0].name, "review");

    std::fs::write(own.join("SKILL.md"), REVIEW.replace("twice", "once"))?;
    send(&bridge, "/review main.rs");
    until(&mut bridge, at_rest(6)).await?;
    assert!(last_sent(&rig)?.contains("Read main.rs once"));

    std::fs::remove_dir_all(&own)?;
    look(&engine, <[Skill]>::is_empty).await?;
    send(&bridge, "/review main.rs");
    let view = until(&mut bridge, at_rest(8)).await?;
    assert_eq!(view.settled[6].skill, None);
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_and_the_person_are_told_which_skills_changed() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    let own = rig.config.path().join("own/review");
    std::fs::create_dir_all(&own)?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;
    let view = ask(&mut bridge).await?;
    assert_eq!(view.settled[1].skills, None);

    // Nobody typed a `/` or opened the settings: the question looks.
    std::fs::write(own.join("SKILL.md"), REVIEW)?;
    rig.keep(
        THEIRS.replace("review", "theirs").as_str(),
        &REVIEW.replace("review", "theirs"),
    )?;
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(4)).await?;
    let told = view.settled[3].skills.clone().ok_or("it is told")?;
    assert_eq!(told.added, ["review"]);
    let request = rig.model.requests().pop().ok_or("nothing was sent")?;
    let sent = request["messages"].to_string();
    assert!(
        sent.contains("- new: `review` (Look a change over.)"),
        "{sent}"
    );
    // One that waits for a yes is not spoken of.
    assert!(!sent.contains("theirs"), "{sent}");

    // It is said once.
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(6)).await?;
    assert_eq!(view.settled[5].skills, None);

    std::fs::remove_file(own.join("SKILL.md"))?;
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(8)).await?;
    let told = view.settled[7].skills.clone().ok_or("it is told")?;
    assert_eq!(told.gone, ["review"]);
    assert!(told.to_agree_again.is_empty());

    // The project's own is told once the person agreed to it. When its text
    // changes it waits for them again: gone for the model, and not for them.
    let shown = kept(&engine)[0].shown.clone().ok_or("it is a project's")?;
    say(&engine, &shown, Answer::Use).await?;
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(10)).await?;
    let told = view.settled[9].skills.clone().ok_or("it is told")?;
    assert_eq!(told.added, ["theirs"]);
    rig.keep(
        THEIRS.replace("review", "theirs").as_str(),
        &REVIEW.replace("review", "theirs").replace("twice", "once"),
    )?;
    send(&bridge, "And now?");
    let view = until(&mut bridge, at_rest(12)).await?;
    let told = view.settled[11].skills.clone().ok_or("it is told")?;
    assert_eq!(told.gone, ["theirs"]);
    assert_eq!(told.to_agree_again, ["theirs"]);

    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_skill_that_comes_while_the_chat_is_open_asks_first_too() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    let Opened {
        engine, mut bridge, ..
    } = rig.open("").await.map_err(named)?;
    rig.keep(THEIRS, REVIEW)?;

    send(&bridge, "/review main.rs");
    let view = until(&mut bridge, |view| !view.returned.is_empty()).await?;

    assert_eq!(view.returned[0].why, NotSent::AsksFirst("review".into()));
    assert_eq!(rig.model.request_count(), 0);
    let there = look(&engine, |there| there.len() == 1).await?;
    assert!(there[0].asks_first);
    // The model hears nothing of it.
    ask(&mut bridge).await?;
    assert_eq!(rig.offered_and_told()?, (false, false));
    engine.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_starts_a_skill_keeps_it_while_it_waits() -> Outcome {
    let rig = Rig::start(vec![Round::text("Done.")]).await?;
    rig.keep("skills/review/SKILL.md", REVIEW)?;
    let Opened {
        engine, mut bridge, ..
    } = rig
        .open("[skills]\npaths = [\"skills\"]\nfolders = false\n")
        .await
        .map_err(named)?;
    assert!(!engine.skills().feed.latest().by_custom);

    // What waits is held until the person goes on.
    bridge.intents.send(Intent::Pause);
    send(&bridge, "/review main.rs");
    let view = until(&mut bridge, |view| view.queue.waiting().len() == 1).await?;
    assert!(view.queue.waiting()[0].skill.is_some());
    bridge.intents.send(Intent::GoOn);
    let view = until(&mut bridge, at_rest(2)).await?;

    let asked = &view.settled[0];
    assert_eq!(&*asked.text, "/review main.rs");
    assert!(asked.skill.is_some());
    assert!(last_sent(&rig)?.contains("Read main.rs twice"));
    engine.shutdown().await?;
    Ok(())
}
