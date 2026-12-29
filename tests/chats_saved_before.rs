//! A chat that an earlier build of the app saved opens with everything it
//! showed, and goes on.
//!
//! The notes below are what those builds wrote, character for character, so
//! they stay as they are when the format moves on.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use acton_ai::memory::{SaveSessionTurn, SessionTurn, TurnNote};
use acton_ai::messages::Message;
use acton_ai::session::note::{Cost, Sent, TokenCap};
use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::drawing::finished;
use acton_ai_desktop::chat::{ChatView, Consent, Ending, Intent, Progress, Role, Row};
use acton_ai_desktop::engine::{Carried, Engine, Launch, Model};
use acton_ai_desktop::library::{self, Listed, Place, Reopened};
use acton_ai_desktop::scripted::Pace;
use acton_reactive::prelude::ActorHandleInterface as _;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Long enough for any machine, short enough to fail a hung test.
const PATIENCE: Duration = Duration::from_secs(20);

/// A question, its answer, the name of the turn and what was noted of it.
type Said = (
    Option<&'static str>,
    Option<&'static str>,
    Option<(&'static str, &'static str)>,
);

/// What an earlier build saved, turn by turn.
const SAVED: [Said; 7] = [
    // A call that nobody was asked about, and its result.
    (
        Some("list"),
        Some("That is what the tools returned."),
        Some((
            "turn_01mavnmwxber89r2rynccfxjnf",
            r#"{"app":"acton-ai","v":1,"turn":0,"ending":"complete","answered_by":{"provider":"scripted","model":"scripted-demo","place":{"kind":"built_in"}},"receipt":{"elapsed_ms":29,"input_tokens":172,"cached_tokens":0,"output_tokens":23},"tools":[{"call":"call_01mavnmwxkefzbwy3vpaftthbh","name":"list_directory","arguments":{"path":"."},"at":0,"consent":"not_asked","result":{"success":true,"summary":"one entry","output":{"path":".","count":1}}}]}"#,
        )),
    ),
    // A change the person refused.
    (
        Some("write new.txt"),
        Some("You declined it."),
        Some((
            "turn_01mavnmwy9e4zryyvddn6k9jr5",
            r#"{"app":"acton-ai","v":1,"turn":1,"ending":"complete","answered_by":{"provider":"scripted","model":"scripted-demo","place":{"kind":"built_in"}},"receipt":{"elapsed_ms":612,"input_tokens":302,"cached_tokens":12,"output_tokens":23,"cap":{"used":412300,"cap":2000000},"bill":{"cost":{"micros":42100},"spend":{"spent":420000,"cap":5000000,"estimated":true}}},"tools":[{"call":"call_01mavnmwyke67vp95qz6f4da72","name":"write_file","arguments":{"path":"new.txt","content":"Hello.\n"},"at":0,"consent":"declined","result":{"success":false,"summary":"the approval hook refused this call"}}]}"#,
        )),
    ),
    // An answer that was stopped, and the next try at the same question.
    (
        Some("two"),
        None,
        Some((
            "turn_01mavnmxj1ec3bny68n0fzkghc",
            r#"{"app":"acton-ai","v":1,"turn":2,"ending":"stopped","shown":"Third answer, kept short. ","answered_by":{"provider":"scripted","model":"scripted-demo","place":{"kind":"built_in"}}}"#,
        )),
    ),
    (
        None,
        Some("Third answer, whole."),
        Some((
            "turn_01mavnmxw9em2859286vvpbgzr",
            r#"{"app":"acton-ai","v":1,"turn":2,"ending":"complete","answered_by":{"provider":"scripted","model":"scripted-demo","place":{"kind":"built_in"}},"receipt":{"elapsed_ms":19,"input_tokens":245,"cached_tokens":0,"output_tokens":16}}"#,
        )),
    ),
    // One that failed, by a build that signed its notes with another name.
    (
        Some("three"),
        None,
        Some((
            "turn_01mavnmxwxe7dsd5qcns8wckh1",
            r#"{"app":"acton-ai-desktop","v":1,"turn":3,"ending":"failed","why":"the model could not be reached"}"#,
        )),
    ),
    // One from before there were notes.
    (Some("four"), Some("Fourth."), None),
    // One stopped while its question was open.
    (
        Some("write other.txt"),
        None,
        Some((
            "turn_01mavnmxx8e0tvk84fmymeeqra",
            r#"{"app":"acton-ai","v":1,"turn":5,"ending":"stopped","shown":"I will use a tool for that.\n\n","answered_by":{"provider":"home","model":"small","place":{"kind":"host","host":"models.example"}},"tools":[{"call":"call_01mavnmxx8e0tvk84fmymeeqrb","name":"write_file","arguments":{"path":"other.txt","content":"Hello.\n"},"at":29,"consent":"unanswered"}]}"#,
        )),
    ),
];

/// Writes the chat into a new `file`, as the store has it from those builds.
async fn save(file: &Path) -> Outcome {
    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file.to_owned()), &workers);
    let chat = library.shelf.new_chat(None);
    let taken = chat.take().await.map_err(|why| format!("{why:?}"))?;
    let conversation = taken.opened.session.conversation_id;
    for (asked, answered, noted) in SAVED {
        let mut turn = SessionTurn::new(
            chat.id().to_string(),
            conversation.clone(),
            asked.map(Message::user).into_iter().collect(),
            answered.map(Message::assistant).into_iter().collect(),
        );
        if let Some((id, note)) = noted {
            turn = turn.with_note(TurnNote::new(id.parse()?, note));
        }
        taken.store.ask(SaveSessionTurn { turn }).await?.result?;
    }
    chat.leave().await;
    closing.close().await;
    Ok(())
}

/// The one chat of a library, once it is listed.
async fn only_chat(library: &library::LibraryBridge) -> Result<Listed, &'static str> {
    let mut feed = library.feed.clone();
    let listed = tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(chat) = feed.latest().chats.first() {
                return Some(chat.clone());
            }
            if !feed.changed().await {
                return None;
            }
        }
    });
    listed.await.ok().flatten().ok_or("no chat was listed")
}

async fn shown(feed: &mut Feed, rows: usize) -> Result<ChatView, &'static str> {
    let seen = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if view.live.is_none() && view.settled.len() == rows {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    });
    seen.await.ok().flatten().ok_or("the chat never had them")
}

/// Who said what, and how it ended.
fn said(rows: &[Row]) -> Vec<(Role, &str, &Ending)> {
    rows.iter()
        .map(|row| (row.role, &*row.text, &row.ending))
        .collect()
}

fn check(rows: &[Row]) {
    let (complete, stopped) = (Ending::Complete, Ending::Stopped);
    let failed = Ending::Failed(Arc::from("the model could not be reached"));
    assert_eq!(
        said(rows),
        [
            (Role::User, "list", &complete),
            (
                Role::Assistant,
                "That is what the tools returned.",
                &complete
            ),
            (Role::User, "write new.txt", &complete),
            (Role::Assistant, "You declined it.", &complete),
            (Role::User, "two", &complete),
            (Role::Assistant, "Third answer, kept short. ", &stopped),
            (Role::Assistant, "Third answer, whole.", &complete),
            (Role::User, "three", &complete),
            (Role::Assistant, "", &failed),
            (Role::User, "four", &complete),
            (Role::Assistant, "Fourth.", &complete),
            (Role::User, "write other.txt", &complete),
            (Role::Assistant, "I will use a tool for that.\n\n", &stopped),
        ]
    );

    let read = &rows[1].tools[0];
    assert_eq!(
        (&*read.name, &read.consent),
        ("list_directory", &Consent::NotAsked)
    );
    assert!(matches!(
        &read.progress,
        Progress::Finished { success: true, output: Some(output), .. } if output["count"] == 1
    ));
    let refused = &rows[3].tools[0];
    assert_eq!(refused.consent, Consent::Declined { words: None });
    assert_eq!(refused.arguments["path"], "new.txt");
    assert!(matches!(
        refused.progress,
        Progress::Finished { success: false, .. }
    ));
    assert_eq!(rows[12].tools[0].consent, Consent::Unanswered);
    assert_eq!(rows[12].tools[0].at, 29);

    let receipt = rows[3].receipt.as_ref().expect("a receipt");
    assert_eq!(receipt.elapsed, Duration::from_millis(612));
    assert_eq!(
        (
            receipt.input_tokens,
            receipt.cached_tokens,
            receipt.output_tokens
        ),
        (302, 12, 23)
    );
    assert_eq!(&*receipt.turn, "turn_01mavnmwy9e4zryyvddn6k9jr5");
    assert_eq!(&*rows[3].asked_of, "scripted-demo");
    assert_eq!(receipt.cap, Some(TokenCap::exact(412_300, 2_000_000)));
    assert_eq!(receipt.bill.cost, Cost::Micros(42_100));
    let spend = receipt.bill.spend.as_ref().expect("a standing");
    assert_eq!(
        (spend.spent, spend.cap, spend.estimated),
        (420_000, Some(5_000_000), true)
    );
    assert!(rows[6].receipt.is_some());
    assert_eq!(rows[10].receipt, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_from_an_earlier_build_opens_with_all_it_had_and_goes_on() -> Outcome {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("chats.db");
    save(&file).await?;

    let workers = tokio::runtime::Handle::current();
    let (library, closing) = library::begin(Place::File(file), &workers);
    let listed = only_chat(&library).await?;
    let reopened: Reopened = library
        .shelf
        .open(&listed)
        .await
        .map_err(|why| format!("{why:?}"))?;
    check(&finished(&reopened.rows));
    // It is asked about before it goes anywhere else.
    assert!(matches!(reopened.last_sent(), Some(Sent::Host(host)) if &*host == "models.example"));

    let (engine, mut bridge) = Engine::launch(Launch {
        carried: Some(Carried::from(reopened)),
        ..Launch::from(Model::Scripted(Pace::INSTANT))
    })
    .await?;
    check(&shown(&mut bridge.feed, 13).await?.settled);
    bridge.intents.send(Intent::Submit {
        text: "and now?".to_owned(),
    });
    let view = shown(&mut bridge.feed, 15).await?;
    check(&view.settled[..13]);
    assert_eq!(view.settled[14].ending, Ending::Complete);
    engine.shutdown().await?;

    // The new turn's note counts on from the old ones.
    let kept = library.shelf.noted(&listed.conversation).await?;
    let questions: Vec<usize> = kept.iter().map(|kept| kept.question).collect();
    assert_eq!(questions, [0, 1, 2, 2, 3, 5, 6]);
    closing.close().await;
    Ok(())
}
