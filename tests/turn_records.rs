//! The records of a saved chat's turns, through the real engine, the real
//! library and the real files, with no window.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acton_ai::record::{ContextAt, ContextSent, SetupPart};
use acton_ai::session::note::{Bill, Cost};
use acton_ai::types::TurnId;
use acton_ai_desktop::bridge::Bridge;
use acton_ai_desktop::chat::{ChatView, Ending, Intent, Retry, Step};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model};
use acton_ai_desktop::library::{
    self, LibraryBridge, LibraryFeed, LibraryIntent, LibraryView, OpenChat, Place,
};
use acton_ai_desktop::records::News;
use acton_ai_desktop::scripted::Pace;
use acton_ai_desktop::setup;
use acton_ai_testkit::{MockServer, Round};
use serde_json::{Value, json};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
type Outcome = Fallible<()>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// An engine on the scripted model whose chat is `chat`.
fn saving(pace: Pace, chat: &OpenChat, carried: Option<Carried>) -> Launch {
    of(Model::Scripted(pace), chat, carried)
}

fn of(model: Model, chat: &OpenChat, carried: Option<Carried>) -> Launch {
    Launch {
        carried: Some(Carried {
            saved: Some(chat.clone()),
            ..carried.unwrap_or_default()
        }),
        ..Launch::from(model)
    }
}

/// A model of a setup that says this about the command's chats.
fn set_up(model: &MockServer, about_chats: &str) -> Fallible<Model> {
    let text = format!(
        "default_provider = \"local\"\n\n{}\n[cli]\n{about_chats}\n",
        model.provider_toml("local", "model-a"),
    );
    let config = acton_ai::config::from_str(&text)?;
    Ok(Model::Configured(Box::new(setup::chat_only(config))))
}

async fn until(bridge: &mut Bridge, wanted: impl Fn(&ChatView) -> bool) -> Fallible<ChatView> {
    let waiting = async {
        loop {
            let view = bridge.feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !bridge.feed.changed().await {
                return Err("the chat stopped before that".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

async fn listed(
    feed: &mut LibraryFeed,
    wanted: impl Fn(&LibraryView) -> bool,
) -> Fallible<LibraryView> {
    let waiting = async {
        loop {
            let view = feed.latest();
            if wanted(&view) {
                return Ok(view);
            }
            if !feed.changed().await {
                return Err("the library stopped before that".into());
            }
        }
    };
    tokio::time::timeout(PATIENCE, waiting).await?
}

/// The only chat there is, opened from the list as the window does it.
async fn opened_again(library: &LibraryBridge) -> Fallible<Carried> {
    let view = listed(&mut library.feed.clone(), |view| view.chats.len() == 1).await?;
    let opened = library.shelf.open(&view.chats[0]).await;
    Ok(Carried::from(opened.map_err(|why| format!("{why:?}"))?))
}

fn submit(bridge: &Bridge, text: &str) {
    bridge.intents.send(Intent::Submit {
        text: text.to_owned(),
    });
}

/// Asks, and waits until `turns` turns have ended.
async fn ask(bridge: &mut Bridge, text: &str, turns: usize) -> Fallible<ChatView> {
    submit(bridge, text);
    until(bridge, |view| {
        view.live.is_none() && view.settled.len() == turns * 2
    })
    .await
}

/// The records in the folder of one conversation, in the order the turns
/// began: a turn's name is sortable by time.
fn records_in(folder: &Path) -> Fallible<Vec<(PathBuf, Value)>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|end| end == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let record = serde_json::from_slice(&std::fs::read(&file)?)?;
            Ok((file, record))
        })
        .collect()
}

/// Everything a folder holds, by name. Nothing for a folder that is not
/// there.
fn names_in(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_turn_of_a_saved_chat_leaves_a_record_that_goes_with_the_chat() -> Outcome {
    let data = tempfile::tempdir()?;
    let turns = data.path().join("turns");
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let own = turns.join(chat.conversation().to_string());

    // One turn that is answered.
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    let view = ask(&mut bridge, "the first question", 1).await?;
    assert!(view.context.is_some());
    let carried = engine.carried();
    engine.shutdown().await?;

    // And one behind another engine, which is stopped.
    let slow = Pace {
        first: Duration::from_secs(600),
        between: Duration::ZERO,
    };
    let (engine, mut bridge) = Engine::launch(saving(slow, &chat, Some(carried))).await?;
    submit(&bridge, "the second question");
    until(&mut bridge, |view| {
        view.live
            .as_ref()
            .is_some_and(|live| live.step == Step::Thinking)
    })
    .await?;
    bridge.intents.send(Intent::Stop);
    let view = until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    let stopped = &view.settled[3];
    assert_eq!(stopped.ending, Ending::Stopped);
    // Nobody counted its tokens, and yet it says what else is known of it.
    let took = stopped.receipt.as_ref().ok_or("no receipt")?;
    assert!(took.incomplete, "{took:?}");
    assert_eq!((took.input_tokens, took.output_tokens), (0, 0));
    assert!(stopped.elapsed.is_some(), "{stopped:?}");
    assert!(!stopped.asked_of.is_empty(), "{stopped:?}");
    // The answered one came with the chat, which keeps its time too.
    assert!(view.settled[1].elapsed.is_some(), "{:?}", view.settled[1]);
    engine.shutdown().await?;

    // The chat is saved as the conversation its records are under.
    let view = listed(&mut chats, |view| {
        view.chats.first().is_some_and(|chat| chat.messages == 3)
    })
    .await?;
    assert_eq!(&view.chats[0].conversation, chat.conversation());
    let records = records_in(&own)?;
    let said = |at: usize, pointer: &str| records.get(at).and_then(|(_, it)| it.pointer(pointer));
    assert_eq!(records.len(), 2);
    assert_eq!(
        said(0, "/meta/input/stdin"),
        Some(&Value::from("the first question"))
    );
    assert_eq!(
        said(1, "/meta/input/stdin"),
        Some(&Value::from("the second question"))
    );
    // No record is left as one of a turn that still runs, and the two did
    // not end alike.
    let status = |at| said(at, "/meta/status").cloned();
    assert_ne!(status(0), None);
    assert_ne!(status(0), status(1));
    assert_ne!(status(1), Some(Value::from("running")));
    // Elsewhere the folder they lie in decides who may read them.
    #[cfg(unix)]
    for (file, _) in &records {
        assert_eq!(std::fs::metadata(file)?.permissions().mode() & 0o077, 0);
    }

    // Another chat has records of its own.
    let other = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &other, None)).await?;
    ask(&mut bridge, "elsewhere", 1).await?;
    engine.shutdown().await?;
    let elsewhere = turns.join(other.conversation().to_string());
    assert_eq!(records_in(&elsewhere)?.len(), 1);

    // A chat that is deleted takes all that was kept of it along, and only
    // that.
    let typed = data
        .path()
        .join("typed")
        .join(format!("{}.txt", chat.conversation()));
    std::fs::create_dir_all(data.path().join("typed"))?;
    std::fs::write(&typed, "the first question")?;
    let id = chat.id().clone();
    drop(chat);
    listed(&mut chats, |view| view.chats.len() == 2).await?;
    library.intents.send(LibraryIntent::Delete(id));
    let view = listed(&mut chats, |view| view.chats.len() == 1).await?;
    assert_eq!(view.notice, None);
    closing.close().await;
    assert!(chats.latest().remains.is_empty());
    assert!(!own.exists());
    assert!(!typed.exists());
    assert_eq!(records_in(&elsewhere)?.len(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_in_which_nothing_was_said_leaves_no_folder() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let chat = library.shelf.new_chat(None);

    let (engine, _bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    engine.shutdown().await?;

    assert!(names_in(&data.path().join("turns")).is_empty());
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_can_do_without_the_records() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Yes.")]).await;

    let model = set_up(&server, "record_chat = false")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;
    let view = ask(&mut bridge, "one", 1).await?;
    engine.shutdown().await?;

    // It is read from the record, so without one it is not known what the
    // model was sent.
    assert_eq!(view.context, None);
    assert_eq!(view.records, None);
    assert!(!data.path().join("turns").exists());
    drop(chat);
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_oldest_records_make_room_and_the_person_is_told() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let server = MockServer::start(vec![Round::text("Yes."), Round::text("Yes.")]).await;

    // A chat with a record of more than the 1 MB all may take.
    let earlier = library.shelf.new_chat(None);
    let model = set_up(&server, "record_chat_max_mb = 1")?;
    let (engine, mut bridge) = Engine::launch(of(model, &earlier, None)).await?;
    ask(&mut bridge, &"long ".repeat(220_000), 1).await?;
    engine.shutdown().await?;
    let of_the_earlier = data
        .path()
        .join("turns")
        .join(earlier.conversation().to_string());
    // A chat that is open keeps its own.
    assert_eq!(records_in(&of_the_earlier)?.len(), 1);

    let chat = library.shelf.new_chat(None);
    let model = set_up(&server, "record_chat_max_mb = 1")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;
    ask(&mut bridge, "short", 1).await?;
    let view = until(&mut bridge, |view| view.records.is_some()).await?;
    let Some(News::Removed {
        records, limit_mb, ..
    }) = view.records
    else {
        return Err(format!("{:?}", view.records).into());
    };
    assert_eq!((records, limit_mb), (1, 1));
    assert!(
        names_in(&of_the_earlier)
            .iter()
            .all(|name| !name.ends_with(".json"))
    );
    engine.shutdown().await?;
    drop((earlier, chat));
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_cannot_be_kept_is_said_and_the_turn_goes_on() -> Outcome {
    let data = tempfile::tempdir()?;
    // Where the folder of the records should be, there is a file.
    std::fs::write(data.path().join("turns"), "in the way")?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let chat = library.shelf.new_chat(None);

    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    let view = ask(&mut bridge, "one", 1).await?;
    assert_eq!(view.settled[1].ending, Ending::Complete);
    assert!(view.context.is_some());
    let view = until(&mut bridge, |view| view.records.is_some()).await?;
    assert!(
        matches!(view.records, Some(News::NotKept(_))),
        "{:?}",
        view.records
    );

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// Only on Unix, where a folder can be closed to changes of what is in it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn everything_that_cannot_be_removed_with_a_chat_is_named() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let mut chats = library.feed.clone();
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    ask(&mut bridge, "one", 1).await?;
    engine.shutdown().await?;
    let own = data
        .path()
        .join("turns")
        .join(chat.conversation().to_string());
    listed(&mut chats, |view| view.chats.len() == 1).await?;

    // Nothing can be taken out of a folder that cannot be written, and what
    // is not what the engine would have put there is not its to remove.
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o500))?;
    let of_the_chat = chat.conversation().to_string();
    let runs = data.path().join("again").join(&of_the_chat);
    let copies = data.path().join("kept").join(&of_the_chat);
    for in_the_way in [&runs, &copies] {
        std::fs::create_dir_all(in_the_way.parent().ok_or("it is in a folder")?)?;
        std::fs::write(in_the_way, "in the way")?;
    }
    let typed = data.path().join("typed").join(format!("{of_the_chat}.txt"));
    std::fs::remove_file(&typed)?;
    std::fs::create_dir(&typed)?;
    let id = chat.id().clone();
    drop(chat);
    library.intents.send(LibraryIntent::Delete(id));
    // The two are said by different actors, in no order.
    let view = listed(&mut chats, |view| {
        !view.remains.is_empty() && view.chats.is_empty()
    })
    .await?;
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o700))?;

    assert_eq!(view.notice, None);
    assert_eq!(view.remains.len(), 4, "{:?}", view.remains);
    for (said, path) in view.remains.iter().zip([own, runs, copies, typed]) {
        assert!(said.contains(&*path.to_string_lossy()), "{said}");
    }

    library.intents.send(LibraryIntent::RemainsRead);
    listed(&mut chats, |view| view.remains.is_empty()).await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_is_asked_another_way_than_the_last_one_says_so() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let chat = library.shelf.new_chat(None);
    let server = MockServer::start(vec![Round::text("Yes."); 3]).await;
    let made_with = |view: &ChatView| view.settled.last().and_then(|row| row.made_with.clone());

    let model = set_up(&server, "")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;
    // There is no turn before the first, and the second is asked like it.
    assert_eq!(made_with(&ask(&mut bridge, "one", 1).await?), None);
    assert_eq!(made_with(&ask(&mut bridge, "two", 2).await?), None);
    engine.shutdown().await?;

    // An engine that starts later knows the last turn from its record.
    let text = format!(
        "default_provider = \"local\"

{}
",
        server.provider_toml("local", "model-b"),
    );
    let model = Model::Configured(Box::new(setup::chat_only(acton_ai::config::from_str(
        &text,
    )?)));
    let again = opened_again(&library).await?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, Some(again))).await?;
    let said = made_with(&ask(&mut bridge, "three", 3).await?).ok_or("the model is another")?;
    let change = said.change.as_ref().ok_or("the setup changed")?;
    let parts: Vec<SetupPart> = change.parts.iter().map(|changed| changed.part).collect();
    assert_eq!(parts, [SetupPart::Model]);
    assert_eq!(change.parts[0].from.as_deref(), Some("model-a"));
    assert_eq!(change.parts[0].to.as_deref(), Some("model-b"));
    engine.shutdown().await?;

    drop(chat);
    closing.close().await;
    Ok(())
}

/// A model with a price that hands over to `other`, which has `pricing`.
fn handing_over(first: &MockServer, other: &MockServer, pricing: &str) -> Fallible<Model> {
    let text = format!(
        "default_provider = \"first\"\n\n{}\nfailover = [\"other\"]\n\n\
         [providers.first.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n\n{}\n{pricing}",
        first.provider_toml("first", "a-dear-model"),
        other.provider_toml("other", "a-cheaper-model"),
    );
    let config = acton_ai::config::from_str(&text)?;
    Ok(Model::Configured(Box::new(setup::chat_only(config))))
}

/// The bill on the receipt of the last answer.
fn billed(view: &ChatView) -> Option<Bill> {
    Some(view.settled.last()?.receipt.as_ref()?.bill)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_says_what_the_provider_that_took_over_charged() -> Outcome {
    let first = MockServer::start_looping(vec![Round::server_error()]).await;
    let used = Round::text("Hi.").with_usage(30_000, 10_000);
    let other = MockServer::start_looping(vec![used]).await;
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);

    // At a tenth of the first one's price.
    let price = "[providers.other.pricing]\ninput_per_mtok = 0.3\noutput_per_mtok = 1.5\n";
    let chat = library.shelf.new_chat(None);
    let model = handing_over(&first, &other, price)?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;
    let view = ask(&mut bridge, "Hello?", 1).await?;
    let cost = Some(Bill::of(Cost::Micros(24_000), None));
    assert_eq!(other.request_count(), 1);
    assert_eq!(billed(&view), cost);
    let carried = engine.carried();
    engine.shutdown().await?;

    // The next engine draws the row as it was. Its stand-in has no price
    // and runs on this machine, so its own answer says nothing of dollars.
    let model = handing_over(&first, &other, "")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, Some(carried))).await?;
    let view = ask(&mut bridge, "And now?", 2).await?;
    assert_eq!(billed(&view), Some(Bill::default()));
    let earlier = view.settled[1].receipt.as_ref().map(|receipt| receipt.bill);
    assert_eq!(earlier, cost);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn who_answers_instead_is_said_once_and_the_answer_keeps_it() -> Outcome {
    let first = MockServer::start_looping(vec![Round::server_error()]).await;
    let other = MockServer::start_looping(vec![Round::text("Hi.")]).await;
    let data = tempfile::tempdir()?;
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let chat = library.shelf.new_chat(None);
    let model = handing_over(&first, &other, "")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;

    let view = ask(&mut bridge, "Hello?", 1).await?;
    let [news] = &*view.settled[1].news_of_stand_ins else {
        return Err(format!("said once: {:?}", view.settled[1]).into());
    };
    assert_eq!((&*news.instead_of, &*news.by.provider), ("first", "other"));
    let now = view.stand_in.as_ref().ok_or("another one answers now")?;
    assert_eq!((&*now.provider, &*now.model), ("other", "a-cheaper-model"));

    // It is not said again of the next answer, nor that the setup changed.
    let view = ask(&mut bridge, "And now?", 2).await?;
    let answer = view.settled.last().ok_or("an answer")?;
    assert!(answer.news_of_stand_ins.is_empty(), "{answer:?}");
    assert_eq!(
        (&view.settled[1].made_with, &answer.made_with),
        (&None, &None)
    );
    let gave = |view: &ChatView| {
        let answer = view.settled.last()?;
        Some((answer.asked_of.to_string(), answer.stand_in.clone()?))
    };
    let by = gave(&view).ok_or("the answer says who gave it")?;
    assert_eq!((&*by.0, &by.1), ("a-dear-model", now));
    engine.shutdown().await?;

    // The answer says it in a chat that was opened again, too. Who answers
    // the next question is not known then.
    let model = handing_over(&first, &other, "")?;
    let again = opened_again(&library).await?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, Some(again))).await?;
    let view = until(&mut bridge, |view| view.settled.len() == 4).await?;
    assert_eq!(gave(&view), Some(by));
    assert_eq!(view.stand_in, None);
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// What a request wrote before its connection was lost is no part of the
/// answer, neither while the next provider answers nor after.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_starts_over_has_only_the_words_of_the_one_that_gave_it() -> Outcome {
    let call = Round::text("Let me see. ").with_tool_call("call-1", "no_such_tool", json!({}));
    let broken = || Round::breaks_off("The salt was gone");
    let first = MockServer::start(vec![call, broken(), broken(), broken()]).await;
    let slow = Round::text_by_word("Elias was a man.").paced(Duration::from_millis(50));
    let other = MockServer::start(vec![slow]).await;
    let data = tempfile::tempdir()?;
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let chat = library.shelf.new_chat(None);
    let model = handing_over(&first, &other, "")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;

    submit(&bridge, "Who is it about?");
    let writes = |words: &'static str| {
        move |view: &ChatView| {
            let live = view.live.as_ref();
            live.is_some_and(|live| live.text.contains(words))
        }
    };
    let view = until(&mut bridge, writes("The salt")).await?;
    let text = |view: &ChatView| view.live.as_ref().map(|live| live.text.to_string());
    assert_eq!(
        text(&view).as_deref(),
        Some("Let me see. The salt was gone")
    );
    let view = until(&mut bridge, writes("Elias")).await?;
    let anew = text(&view).ok_or("it is still answering")?;
    assert!(anew.starts_with("Let me see. Elias"), "{anew}");

    let view = until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    let answer = &view.settled[1];
    assert_eq!(&*answer.text, "Let me see. Elias was a man.");
    let [news] = &*answer.news_of_stand_ins else {
        return Err(format!("said once: {answer:?}").into());
    };
    assert_eq!((&*news.instead_of, &*news.by.provider), ("first", "other"));
    assert!(news.reason.contains("connection"), "{}", news.reason);
    // That it answered a part of the turn is not said a second time.
    assert_eq!(answer.made_with, None);
    engine.shutdown().await?;

    let again = opened_again(&library).await?;
    let model = handing_over(&first, &other, "")?;
    let (engine, mut bridge) = Engine::launch(of(model, &chat, Some(again))).await?;
    let view = until(&mut bridge, |view| view.settled.len() == 2).await?;
    assert_eq!(&*view.settled[1].text, "Let me see. Elias was a man.");
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// An answer whose connection is lost each time has failed. It is not taken
/// for one that is all there, and the person can have it tried again.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_starts_over_in_vain_has_failed() -> Outcome {
    let first = MockServer::start_looping(vec![Round::breaks_off("The salt was gone")]).await;
    let config = acton_ai::config::from_str(&format!(
        "default_provider = \"first\"\n\n{}",
        first.provider_toml("first", "a-dear-model"),
    ))?;
    let data = tempfile::tempdir()?;
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let chat = library.shelf.new_chat(None);
    let model = Model::Configured(Box::new(setup::chat_only(config)));
    let (engine, mut bridge) = Engine::launch(of(model, &chat, None)).await?;

    let view = ask(&mut bridge, "Who is it about?", 1).await?;
    let Ending::Failed(why) = &view.settled[1].ending else {
        return Err(format!("it broke off: {:?}", view.settled[1]).into());
    };
    assert!(why.contains("connection"), "{why}");
    assert!(first.request_count() > 1);
    assert_eq!(view.retry(), Some(Retry::TryAgain));
    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// A model on `server` that is paid for by use.
fn priced(server: &MockServer) -> Fallible<Model> {
    let config = acton_ai::config::from_str(&format!(
        "default_provider = \"local\"\n\n{}\n[providers.local.pricing]\n\
         input_per_mtok = 3.0\noutput_per_mtok = 15.0\n",
        server.provider_toml("local", "model-a"),
    ))?;
    Ok(Model::Configured(Box::new(setup::chat_only(config))))
}

/// The provider may charge for the request whose connection was lost, so what
/// the next one cost is not all of it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_starts_over_costs_at_least_what_is_known() -> Outcome {
    let whole = Round::text("Elias was a man.").with_usage(30_000, 10_000);
    let server = MockServer::start(vec![Round::breaks_off("The salt was"), whole]).await;
    let data = tempfile::tempdir()?;
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(of(priced(&server)?, &chat, None)).await?;

    let view = ask(&mut bridge, "Who is it about?", 1).await?;
    assert_eq!(server.request_count(), 2);
    assert_eq!(view.settled[1].ending, Ending::Complete);
    let partly = Bill::of(Cost::NotReported, None).at_least(Some(240_000));
    assert_eq!(billed(&view), Some(partly));

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}

/// An answer that the token limit ended, after a request whose cost is known
/// and in one whose tokens nobody reported.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_opened_again_is_still_cut_off_and_costs_at_least_what_is_known() -> Outcome {
    let known = Round::cut_off_tool_call("call-1", "read_file", "{\"path\": \"no");
    let server = MockServer::start(vec![
        known.with_usage(30_000, 10_000),
        Round::text("Half of").with_finish_reason("length"),
    ])
    .await;
    let data = tempfile::tempdir()?;
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &tokio::runtime::Handle::current());

    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(of(priced(&server)?, &chat, None)).await?;
    let view = ask(&mut bridge, "Hello?", 1).await?;
    let partly = Some(Bill::of(Cost::NotReported, None).at_least(Some(240_000)));
    assert_eq!(server.request_count(), 2);
    assert_eq!(billed(&view), partly);
    assert!(view.settled[1].truncated, "{:?}", view.settled[1]);
    engine.shutdown().await?;

    // Another engine, which was told of no answer, reads both back.
    let again = opened_again(&library).await?;
    let (engine, mut bridge) = Engine::launch(of(priced(&server)?, &chat, Some(again))).await?;
    let view = until(&mut bridge, |view| view.settled.len() == 2).await?;
    assert_eq!(&*view.settled[1].text, "Half of");
    assert_eq!(billed(&view), partly);
    assert!(view.settled[1].truncated, "{:?}", view.settled[1]);

    engine.shutdown().await?;
    closing.close().await;
    Ok(())
}

/// Has the page show what `turn` sent, and waits until it does.
async fn look(bridge: &mut Bridge, turn: Option<TurnId>) -> Fallible<Arc<ContextAt>> {
    bridge.intents.send(Intent::Look { turn: turn.clone() });
    let there = |sent: &acton_ai_desktop::chat::WasSent| match &turn {
        Some(turn) => sent.at.turn == *turn,
        None => sent.at.later.is_none(),
    };
    until(bridge, |view| view.sent.as_ref().is_some_and(there))
        .await?
        .sent
        .map(|sent| sent.at)
        .ok_or_else(|| "nothing is shown".into())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_turns_of_a_chat_sent_is_there_when_it_is_opened_again() -> Outcome {
    let data = tempfile::tempdir()?;
    let workers = tokio::runtime::Handle::current();
    let place = Place::File(data.path().join("chats.db"));
    let (library, closing) = library::begin(place, &workers);
    let chat = library.shelf.new_chat(None);
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, None)).await?;
    for (turns, question) in ["one", "two", "three"].into_iter().enumerate() {
        ask(&mut bridge, question, turns + 1).await?;
    }
    let ran = bridge.feed.latest().context.ok_or("it asked the model")?;
    engine.shutdown().await?;

    // Another engine, which was told of no turn, has the last one at once.
    let again = opened_again(&library).await?;
    let (engine, mut bridge) = Engine::launch(saving(Pace::INSTANT, &chat, Some(again))).await?;
    let view = until(&mut bridge, |view| view.sent.is_some()).await?;
    let last = view.sent.ok_or("the last turn is on record")?;
    let own = data
        .path()
        .join("turns")
        .join(chat.conversation().to_string());
    let file_of = |turn: &TurnId| own.join(format!("{turn}.json"));
    assert_eq!(last.file.as_deref(), Some(&*file_of(&last.at.turn)));
    let last = last.at;
    assert_eq!(last.turn, ran.turn);
    assert_eq!(view.context.as_deref(), Some(&*ran));
    assert_eq!(last.later, None);

    // The person goes back to the first turn.
    let second = look(&mut bridge, last.earlier.clone()).await?;
    assert_eq!(second.later.as_ref(), Some(&last.turn));
    let first = look(&mut bridge, second.earlier.clone()).await?;
    assert_eq!(first.earlier, None);
    let messages = |at: &ContextAt| match &at.sent {
        ContextSent::Request(figures) => figures.carried.messages.count,
        _ => 0,
    };
    assert!(messages(&first) < messages(&second));
    assert!(messages(&second) < messages(&last));

    // The page says where the turn it is of is written down.
    let file = |bridge: &mut Bridge| bridge.feed.latest().sent.and_then(|sent| sent.file);
    assert_eq!(file(&mut bridge).as_deref(), Some(&*file_of(&first.turn)));

    // A record that cannot be read says so, and one that is gone too.
    let half = file_of(&second.turn);
    std::fs::write(&half, "half of")?;
    let unread = look(&mut bridge, Some(second.turn.clone())).await?;
    assert!(
        matches!(unread.sent, ContextSent::NotRead { .. }),
        "{:?}",
        unread.sent
    );
    look(&mut bridge, None).await?;
    assert_eq!(file(&mut bridge).as_deref(), Some(&*file_of(&last.turn)));
    std::fs::remove_file(&half)?;
    let gone = look(&mut bridge, Some(second.turn.clone())).await?;
    assert_eq!(gone.sent, ContextSent::NotOnRecord);
    assert_eq!(file(&mut bridge), None);
    assert_eq!(gone.earlier.as_ref(), Some(&first.turn));
    assert_eq!(gone.later.as_ref(), Some(&last.turn));

    // The last turn is what the page goes back to, and a new one joins.
    assert_eq!(look(&mut bridge, None).await?.turn, last.turn);
    submit(&bridge, "four");
    let view = until(&mut bridge, |view| {
        view.live.is_none() && view.settled.len() == 8
    })
    .await?;
    let newest = view.sent.ok_or("it asked the model")?.at;
    let written = |view: &ChatView| {
        let file = view.sent.as_ref().and_then(|sent| sent.file.as_deref());
        file == Some(&*file_of(&newest.turn))
    };
    until(&mut bridge, written).await?;
    assert!(file_of(&newest.turn).is_file());
    assert_ne!(newest.turn, last.turn);
    assert_eq!(newest.earlier.as_ref(), Some(&last.turn));

    engine.shutdown().await?;
    drop(chat);
    closing.close().await;
    Ok(())
}
