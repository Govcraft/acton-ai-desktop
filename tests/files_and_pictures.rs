//! A message that names files of the project, through the real engine, the
//! real actors and the real store, with no window. The model is a script.

use std::path::Path;
use std::time::Duration;

use acton_ai::mention::{Coverage, Looking, MatchKind};
use acton_ai::messages::Content;
use acton_ai::session::row;
use acton_ai_desktop::account::Remembered;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Retry};
use acton_ai_desktop::engine::{self, Carried, Opened};
use acton_ai_desktop::library::{self, Place};
use acton_ai_desktop::mention;
use acton_ai_desktop::pictures::NotShown;
use acton_ai_desktop::pictures::gallery::{Hung, Standing};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem};
use acton_ai_testkit::{MockServer, Round};
use base64::prelude::*;
use serde_json::Value;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// The first bytes of a PNG picture, which is all that is looked at.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of it";

/// A whole PNG picture of one point.
const A_POINT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR42mM4kKAAAAMkAUF3\
                       KRqJAAAAAElFTkSuQmCC";

const ASKED: &str = "Is @plan.png like @fake.png?";

/// Waits until the chat looks the way `seen` says.
async fn shown(bridge: &mut Bridge, seen: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let view = bridge.feed.latest();
            if seen(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped first".into());
            }
        }
    })
    .await?
}

/// For each message of the person's in a request: its text, and how many
/// pictures it has.
fn questions(request: &Value) -> Vec<(String, usize)> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "user")
        .map(|message| match &message["content"] {
            Value::Array(parts) => {
                let texts = parts.iter().filter_map(|part| part["text"].as_str());
                let pictures = parts.iter().filter(|part| part["type"] == "image_url");
                (texts.collect(), pictures.count())
            }
            content => (content.as_str().unwrap_or_default().to_owned(), 0),
        })
        .collect()
}

/// A setup with `model` as its one provider.
fn providers(model: &MockServer) -> String {
    model.provider_toml("local", "model-a")
}

/// A chat about `folder` whose setup, kept in `home`, has these
/// `providers`. The one called "local" answers.
async fn opened(providers: &str, home: &Path, folder: &Path, carried: Carried) -> Fallible<Opened> {
    let file = home.join("config.toml");
    std::fs::write(
        &file,
        format!("default_provider = \"local\"\n\n{providers}\n[sandbox]\nenabled = false\n"),
    )?;
    let named = |problem: Problem| format!("{problem:?}");
    let setup = setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(named)?;
    Ok(engine::open_signed(
        Some(setup),
        &Remembered::default(),
        None,
        Ok(folder.to_owned()),
        Some(carried),
    )
    .await
    .map_err(named)?)
}

fn ended(rows: usize) -> impl Fn(&ChatView) -> bool {
    move |view| view.live.is_none() && view.settled.len() == rows
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_goes_with_its_question_again_and_into_the_saved_chat() -> Outcome {
    let model = MockServer::start(vec![
        Round::server_error(),
        Round::text("It is a plan."),
        Round::text("You are welcome."),
    ])
    .await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("plan.png"), PICTURE)?;
    std::fs::write(folder.path().join("fake.png"), "only text")?;
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(home.path().join("chats.db")), &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let carried = Carried {
        saved: Some(chat.clone()),
        ..Carried::default()
    };
    let Opened {
        engine, mut bridge, ..
    } = opened(&providers(&model), home.path(), folder.path(), carried).await?;

    // What is typed behind an `@` finds the files the model's tools reach.
    let mut mentions = engine.mentions().ok_or("the model has files")?;
    mentions.intents.send(Looking::For("plan".to_owned()));
    let found = tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(found) = mentions.feed.latest()
                && found.coverage == Coverage::Whole
            {
                return Some(found);
            }
            if !mentions.feed.changed().await {
                return None;
            }
        }
    })
    .await?
    .ok_or("the files went away")?;
    let [plan] = &found.matches[..] else {
        return Err(format!("one file fits: {found:?}").into());
    };
    assert_eq!(plan.insert, "@plan.png");
    assert_eq!(plan.kind, MatchKind::Picture);

    // The first try fails. What went and what did not is said all the same.
    bridge.intents.send(Intent::Submit {
        text: ASKED.to_owned(),
    });
    let view = shown(&mut bridge, ended(2)).await?;
    assert!(matches!(view.settled[1].ending, Ending::Failed(_)));
    let attached = view.settled[0].attached.clone();
    assert_eq!(attached.pictures, 1);
    assert_eq!(attached.left_out.len(), 1);
    assert_eq!(attached.left_out[0].shown, "fake.png");

    // The engine drops a try that comes while the failed turn is still on
    // its way to the store. The list has the question once it is there.
    tokio::time::timeout(PATIENCE, async {
        while chats
            .latest()
            .chats
            .first()
            .is_none_or(|chat| chat.messages == 0)
        {
            if !chats.changed().await {
                return Err("the library went away");
            }
        }
        Ok(())
    })
    .await??;

    // Another try sends what the first one sent, though the file is gone.
    std::fs::remove_file(folder.path().join("plan.png"))?;
    assert_eq!(view.retry(), Some(Retry::TryAgain));
    bridge.intents.send(Intent::Retry);
    let view = shown(&mut bridge, ended(3)).await?;
    assert_eq!(&*view.settled[2].text, "It is a plan.");
    assert_eq!(view.settled[0].attached, attached);

    bridge.intents.send(Intent::Submit {
        text: "Thanks".to_owned(),
    });
    let view = shown(&mut bridge, ended(5)).await?;
    assert_eq!(view.settled[3].attached, mention::Attached::default());
    let requests = model.requests();
    let asked = [(ASKED.to_owned(), 1)];
    assert_eq!(questions(&requests[0]), asked);
    assert_eq!(questions(&requests[1]), asked);
    let [asked] = asked;
    assert_eq!(questions(&requests[2]), [asked, ("Thanks".to_owned(), 0)]);

    // The saved chat has the picture, and says so when it is opened again.
    let listing = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = chats.latest();
            if view.chats.first().is_some_and(|chat| chat.messages == 4) {
                return Some(view);
            }
            if !chats.changed().await {
                return None;
            }
        }
    })
    .await?
    .ok_or("the library went away")?;
    let conversation = listing.chats[0].conversation.clone();
    let said = library.shelf.said(&conversation).await?;
    assert_eq!(said[0].content.images().count(), 1);
    assert_ne!(said[0].content, Content::from(ASKED));
    let notes = library.shelf.noted(&conversation).await?;
    let again = finished(&row::rows(&said, &notes));
    assert_eq!(&*again[0].text, ASKED);
    assert_eq!(again[0].attached.pictures, 1);

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// A picture that was copied and is no file goes before the ones the text
/// names.
#[tokio::test(flavor = "multi_thread")]
async fn a_copied_picture_goes_along_with_the_ones_the_text_names() -> Outcome {
    let model = MockServer::start(vec![Round::text("They are alike.")]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("plan.png"), PICTURE)?;
    std::fs::write(folder.path().join("fake.png"), "only text")?;
    let Opened {
        engine, mut bridge, ..
    } = opened(
        &providers(&model),
        home.path(),
        folder.path(),
        Carried::default(),
    )
    .await?;

    let copied = acton_ai::mention::copied(&[PICTURE, b", another one"].concat())
        .map_err(|why| format!("{why:?}"))?;
    bridge.intents.send(Intent::SubmitWith {
        text: ASKED.to_owned(),
        pictures: vec![copied],
    });
    let view = shown(&mut bridge, ended(2)).await?;
    assert_eq!(&*view.settled[0].text, ASKED);
    assert_eq!(view.settled[0].attached.pictures, 2);
    assert_eq!(view.settled[0].attached.left_out.len(), 1);
    assert_eq!(questions(&model.requests()[0]), [(ASKED.to_owned(), 2)]);

    engine.shutdown().await?;
    Ok(())
}

/// An answer shows a picture that is a file in the folder, and nothing else
/// it names.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_shows_the_pictures_of_the_folder_and_no_others() -> Outcome {
    let names = ["graph.png", "https://example.com/a.png", "gone.png"];
    let says = names.map(|name| format!("![A graph]({name})")).join("\n\n");
    let model = MockServer::start(vec![Round::text(&says)]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(
        folder.path().join("graph.png"),
        BASE64_STANDARD.decode(A_POINT)?,
    )?;
    let Opened {
        engine, mut bridge, ..
    } = opened(
        &providers(&model),
        home.path(),
        folder.path(),
        Carried::default(),
    )
    .await?;
    bridge.intents.send(Intent::Submit {
        text: "Draw me a graph.".to_owned(),
    });
    let view = shown(&mut bridge, ended(2)).await?;

    let mut pictures = engine.pictures();
    let hung = tokio::time::timeout(PATIENCE, async {
        loop {
            let hung = pictures.latest().of(&view.settled[1].id).cloned();
            let awaited = |one: &Hung| one.standing == Standing::Awaited;
            if let Some(hung) = hung.filter(|hung| !hung.iter().any(awaited)) {
                return Some(hung);
            }
            if !pictures.changed().await {
                return None;
            }
        }
    })
    .await?
    .ok_or("the pictures went away")?;
    assert_eq!(hung.iter().map(|one| &*one.name).collect::<Vec<_>>(), names);
    assert!(matches!(hung[0].standing, Standing::Shown(_)));
    assert!(!hung[0].changed);
    assert_eq!(hung[1].standing, Standing::Not(NotShown::Address));
    assert_eq!(hung[2].standing, Standing::Not(NotShown::Missing));

    // The model was told how to show one.
    let told = model.requests()[0].to_string();
    assert!(told.contains("![what it shows](path)"), "{told}");

    engine.shutdown().await?;
    Ok(())
}

/// A model that takes no pictures answers all the same. The person is told
/// once, the chat keeps the picture, and a model that takes them gets it.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_on_after_a_picture_its_model_refuses() -> Outcome {
    let blind = MockServer::start(vec![
        Round::refused(500, "image input is not supported"),
        Round::text("I was shown none."),
        Round::text("Four."),
    ])
    .await;
    let seeing = MockServer::start(vec![Round::text("It is a plan.")]).await;
    let home = tempfile::tempdir()?;
    let folder = tempfile::tempdir()?;
    std::fs::write(folder.path().join("plan.png"), PICTURE)?;
    let providers = format!(
        "{}\n{}",
        blind.provider_toml("local", "model-a"),
        seeing.provider_toml("other", "model-b"),
    );
    let Opened {
        engine, mut bridge, ..
    } = opened(&providers, home.path(), folder.path(), Carried::default()).await?;
    let ask = |bridge: &Bridge, text: &str| {
        bridge.intents.send(Intent::Submit {
            text: text.to_owned(),
        });
    };

    ask(&bridge, "What is @plan.png?");
    let view = shown(&mut bridge, ended(2)).await?;
    assert_eq!(&*view.settled[1].text, "I was shown none.");
    assert_eq!(view.settled[0].attached.pictures, 1);
    let unseen = view.settled[1].unseen.as_deref().ok_or("it is told")?;
    assert!(unseen.takes_none);
    assert_eq!(unseen.names.len(), 1);
    assert_eq!(&*unseen.names[0], "plan.png");

    ask(&bridge, "What is 2 + 2?");
    let view = shown(&mut bridge, ended(4)).await?;
    assert_eq!(&*view.settled[3].text, "Four.");
    assert_eq!(view.settled[3].unseen, None, "it was told already");
    let sent: Vec<usize> = blind
        .requests()
        .iter()
        .map(|request| {
            questions(request)
                .iter()
                .map(|(_, pictures)| pictures)
                .sum()
        })
        .collect();
    assert_eq!(sent, [1, 0, 0]);

    bridge.intents.send(Intent::AnswerWith {
        provider: "other".to_owned(),
    });
    ask(&bridge, "And you?");
    let view = shown(&mut bridge, ended(6)).await?;
    assert_eq!(&*view.settled[5].text, "It is a plan.");
    assert_eq!(view.settled[5].unseen, None);
    assert_eq!(questions(&seeing.requests()[0])[0].1, 1);

    engine.shutdown().await?;
    Ok(())
}
