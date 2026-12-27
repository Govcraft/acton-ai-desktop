//! The pictures of one chat: which its answers name, what came of reading
//! them, and which are kept.
//!
//! An actor owns them. It looks at the chat as it is published, so a front
//! end says nothing about it and only reads the [`Feed`]. It reads one file
//! at a time, the newest answer's first.
//!
//! A picture is read when an answer first names it, and once more when the
//! answer is over, because a tool may have made it anew in between. After
//! that it stays as it was, even when the file changes. A chat that is
//! opened again has only the file as it is by then, and [`Hung::changed`]
//! says when that is newer than the answer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use acton_ai::mention::MessagePrepared;
use acton_reactive::prelude::*;
use anyhow::Context as _;
use runtime::sync::{CancellationToken, watch};

use super::{MOST_POINTS, NotShown, Picture, names, place};
use crate::chat::{ChatView, EntryId, Role, Row};
use crate::mention::Files;

/// How many pictures are kept. The oldest go first.
const KEPT: usize = 32;

/// How many bytes the files of those may have together. The newest picture
/// is kept however large it is.
const KEPT_BYTES: usize = 100 * 1024 * 1024;

/// How many points they may have together, which is what takes the room once
/// they are drawn: 512 MB of it.
const KEPT_POINTS: u64 = 2 * MOST_POINTS;

/// How much newer than its answer a file may be and still be what the answer
/// showed. The clock of the disk need not be the computer's.
const SAME_TIME: Duration = Duration::from_secs(2);

/// A picture an answer names, for a front end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hung {
    /// What the answer calls it, as it stands in the text.
    pub name: Arc<str>,
    /// Where it is, for the person to read: the path in the folder, or the
    /// name where that leads nowhere.
    pub path: Arc<str>,
    /// How it stands.
    pub standing: Standing,
    /// Whether the file has changed since the answer, so that this need not
    /// be what the answer speaks of.
    pub changed: bool,
}

/// How a picture stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It is not read yet, or the answer that names it is still arriving
    /// and there is no such file so far.
    Awaited,
    /// It can be drawn.
    Shown(Picture),
    /// It can't, and why.
    Not(NotShown),
}

/// The pictures of a chat, by the answer that names them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pictures(Arc<HashMap<EntryId, Arc<[Hung]>>>);

impl Pictures {
    /// The pictures of the answer in the row `id`, in the order it names
    /// them.
    #[must_use]
    pub fn of(&self, id: &EntryId) -> Option<&Arc<[Hung]>> {
        self.0.get(id)
    }

    /// The answers whose pictures stand differently than they did `before`.
    pub fn since<'a>(&'a self, before: &'a Self) -> impl Iterator<Item = &'a EntryId> {
        let new = self.0.iter();
        let new = new.filter(|(id, hung)| before.of(id) != Some(*hung));
        let gone = before.0.keys().filter(|id| self.of(id).is_none());
        new.map(|(id, _)| id).chain(gone)
    }
}

/// A front end's end for reading them.
#[derive(Clone, Debug)]
pub struct Feed(watch::Receiver<Pictures>);

impl Feed {
    /// The pictures as they stand now.
    #[must_use]
    pub fn latest(&mut self) -> Pictures {
        self.0.borrow_and_update().clone()
    }

    /// Waits until something has changed since they were last read. Returns
    /// `false` once nothing ever will again.
    pub async fn changed(&mut self) -> bool {
        self.0.changed().await.is_ok()
    }
}

/// An answer that names pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Answer {
    id: EntryId,
    names: Names,
    /// Whether it is all there.
    over: bool,
    /// When it was, where that is known.
    ended: Option<SystemTime>,
}

/// The answers of a chat that name pictures, in order.
#[acton_message]
struct Look {
    answers: Vec<Answer>,
}

/// Which picture it is: one name of one answer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    answer: EntryId,
    name: Arc<str>,
}

/// A file to be read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Errand {
    key: Key,
    /// Its path in the folder.
    path: PathBuf,
    /// Whether its answer was all there when this was asked for.
    over: bool,
}

/// What came of reading a file.
#[acton_message]
struct WasRead {
    errand: Errand,
    result: Result<Read, NotShown>,
}

/// A picture, and when its file was last changed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Read {
    picture: Picture,
    modified: Option<SystemTime>,
}

/// How far the reading of a picture has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// It was not read.
    New,
    /// It was read while its answer was arriving.
    Once,
    /// Nothing is left to read.
    Done,
}

/// One picture on the wall.
#[derive(Clone, Debug)]
struct Place {
    key: Key,
    /// Its path in the folder. `None` where no file can be meant.
    path: Option<PathBuf>,
    over: bool,
    ended: Option<SystemTime>,
    progress: Progress,
    standing: Standing,
    changed: bool,
}

impl Place {
    fn new(answer: &Answer, name: &Arc<str>, folder: Option<&Path>) -> Self {
        let place = match folder {
            Some(folder) => place(folder, name),
            None => match place(Path::new(""), name) {
                Err(NotShown::Address) => Err(NotShown::Address),
                _ => Err(NotShown::NoFolder),
            },
        };
        let (path, progress, standing) = match place {
            Ok(path) => (Some(path), Progress::New, Standing::Awaited),
            Err(why) => (None, Progress::Done, Standing::Not(why)),
        };
        Self {
            key: Key {
                answer: answer.id.clone(),
                name: Arc::clone(name),
            },
            path,
            over: answer.over,
            ended: answer.ended,
            progress,
            standing,
            changed: false,
        }
    }

    /// What there is to read for it now.
    fn errand(&self) -> Option<Errand> {
        let due = match self.progress {
            Progress::New => true,
            Progress::Once => self.over,
            Progress::Done => false,
        };
        self.path.clone().filter(|_| due).map(|path| Errand {
            key: self.key.clone(),
            path,
            over: self.over,
        })
    }

    /// Takes in what came of reading it.
    fn take(&mut self, over: bool, result: Result<Read, NotShown>) {
        self.progress = if over { Progress::Done } else { Progress::Once };
        match (result, &self.standing) {
            (Ok(read), before) => {
                let same = matches!(
                    before,
                    Standing::Shown(known) if known.bytes() == read.picture.bytes()
                );
                if !same {
                    self.standing = Standing::Shown(read.picture);
                }
                self.changed = over && is_newer(read.modified, self.ended);
            }
            // The answer has shown it. It stays, though the file is gone.
            (Err(_), Standing::Shown(_)) => {}
            // The answer may say what it will make before it makes it.
            (Err(_), _) if !over => {}
            (Err(why), _) => self.standing = Standing::Not(why),
        }
    }

    fn put_away(&mut self) {
        self.progress = Progress::Done;
        self.standing = Standing::Not(NotShown::PutAway);
        self.changed = false;
    }

    /// How many bytes and points it holds. `None` for one that is not shown
    /// and won't be.
    fn holds(&self) -> Option<(usize, u64)> {
        match &self.standing {
            Standing::Awaited => Some((0, 0)),
            Standing::Shown(picture) => Some((picture.bytes().len(), picture.points())),
            Standing::Not(_) => None,
        }
    }

    fn hung(&self) -> Hung {
        let path = self.path.as_ref().map(|path| path.to_string_lossy());
        Hung {
            name: Arc::clone(&self.key.name),
            path: path.map_or_else(|| Arc::clone(&self.key.name), Arc::from),
            standing: self.standing.clone(),
            changed: self.changed,
        }
    }
}

/// Whether a file changed at `modified` is newer than an answer that
/// `ended`. Nothing is said where either is not known.
fn is_newer(modified: Option<SystemTime>, ended: Option<SystemTime>) -> bool {
    modified
        .zip(ended)
        .and_then(|(modified, ended)| modified.duration_since(ended).ok())
        .is_some_and(|by| by > SAME_TIME)
}

/// The pictures of a chat, in the order of its answers.
#[derive(Debug, Default)]
struct Wall {
    places: Vec<Place>,
    /// Whether a file is being read.
    reads: bool,
}

impl Wall {
    /// Takes in which pictures the answers name now.
    fn turn_to(&mut self, answers: &[Answer], folder: Option<&Path>) {
        let mut before = std::mem::take(&mut self.places);
        for answer in answers {
            for name in &*answer.names {
                let known = before
                    .iter()
                    .position(|one| one.key.answer == answer.id && one.key.name == *name);
                let place = match known {
                    Some(at) => Place {
                        over: answer.over,
                        ended: answer.ended,
                        ..before.swap_remove(at)
                    },
                    None => Place::new(answer, name, folder),
                };
                self.places.push(place);
            }
        }
        self.keep_to_the_limits();
    }

    /// Lets the oldest pictures go when there are too many.
    fn keep_to_the_limits(&mut self) {
        let (mut kept, mut bytes, mut points) = (0, 0, 0);
        for place in self.places.iter_mut().rev() {
            let Some(holds) = place.holds() else {
                continue;
            };
            kept += 1;
            bytes += holds.0;
            points += holds.1;
            let is_much = bytes > KEPT_BYTES || points > KEPT_POINTS;
            if kept > KEPT || (kept > 1 && is_much) {
                place.put_away();
            }
        }
    }

    /// The next file to be read, the newest answer's first. `None` while
    /// one is read.
    fn next(&mut self) -> Option<Errand> {
        if self.reads {
            return None;
        }
        let next = self.places.iter().rev().find_map(Place::errand);
        self.reads = next.is_some();
        next
    }

    /// Takes in what came of `errand`.
    fn was_read(&mut self, errand: &Errand, result: Result<Read, NotShown>) {
        self.reads = false;
        // The chat may have gone back to before the answer, and the picture
        // may have been put away meanwhile.
        let place = self
            .places
            .iter_mut()
            .find(|one| one.key == errand.key && one.progress != Progress::Done);
        if let Some(place) = place {
            place.take(errand.over, result);
        }
        self.keep_to_the_limits();
    }

    fn published(&self) -> Pictures {
        let mut by: HashMap<EntryId, Vec<Hung>> = HashMap::new();
        for place in &self.places {
            by.entry(place.key.answer.clone())
                .or_default()
                .push(place.hung());
        }
        let by = by.into_iter().map(|(id, hung)| (id, Arc::from(hung)));
        Pictures(Arc::new(by.collect()))
    }
}

/// When the answer in `row` was all there. `None` where its receipt doesn't
/// say.
fn ended(row: &Row) -> Option<SystemTime> {
    let took = row.receipt.as_ref()?.elapsed;
    row.turn.as_ref()?.began()?.checked_add(took)
}

/// Finds the answers that name pictures, and remembers what it has read, so
/// that a chat that grows by a word is not read anew.
#[derive(Default)]
struct Reader {
    known: HashMap<EntryId, Known>,
}

/// An answer's text as it was read.
struct Known {
    text: Arc<str>,
    names: Names,
}

/// The names an answer has for its pictures.
type Names = Arc<[Arc<str>]>;

impl Reader {
    fn names(&mut self, id: &EntryId, text: &Arc<str>) -> Names {
        match self.known.get(id) {
            Some(known) if known.text == *text => Arc::clone(&known.names),
            _ => {
                let names: Names = names(text).into();
                let known = Known {
                    text: Arc::clone(text),
                    names: Arc::clone(&names),
                };
                self.known.insert(id.clone(), known);
                names
            }
        }
    }

    fn look(&mut self, chat: &ChatView) -> Vec<Answer> {
        let rows = chat.settled.iter();
        let rows = rows.filter(|row| row.role == Role::Assistant);
        let settled = rows.map(|row| (&row.id, &row.text, true, ended(row)));
        let live = chat.live.iter();
        let live = live.map(|live| (&live.id, &live.text, false, None));
        let mut answers = Vec::new();
        for (id, text, over, ended) in settled.chain(live) {
            let names = self.names(id, text);
            if !names.is_empty() {
                let id = id.clone();
                answers.push(Answer {
                    id,
                    names,
                    over,
                    ended,
                });
            }
        }
        answers
    }

    /// Forgets the answers that are not in `chat` any more.
    fn forget_the_rest(&mut self, chat: &ChatView) {
        let there = chat.settled.len() + usize::from(chat.live.is_some());
        if self.known.len() > there {
            self.known.retain(|id, _| {
                chat.live.as_ref().is_some_and(|live| live.id == *id)
                    || chat.settled.iter().any(|row| row.id == *id)
            });
        }
    }
}

/// What every incarnation of the actor is started with.
#[derive(Clone, Debug)]
struct Start {
    from: Option<From>,
    chat: watch::Receiver<ChatView>,
    feed: watch::Sender<Pictures>,
}

/// Where the pictures are, and what reads them.
#[derive(Clone, Debug)]
struct From {
    folder: Arc<Path>,
    files: Files,
}

/// The actor that has a chat's pictures.
#[acton_actor(no_default)]
struct Gallery {
    wall: Wall,
    /// `None` where the model has no folder.
    from: Option<From>,
    feed: watch::Sender<Pictures>,
    /// Says to this incarnation's tasks that it is stopping.
    stopping: CancellationToken,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            wall: Wall::default(),
            from: None,
            feed: watch::Sender::new(Pictures::default()),
            stopping: CancellationToken::new(),
        }
    }
}

/// Publishes how the pictures stand, and sends for the next file.
fn go_on(actor: &mut ManagedActor<Started, Gallery>) {
    let next = actor.model.wall.next();
    let now = actor.model.wall.published();
    actor.model.feed.send_if_modified(|shown| {
        let is_new = *shown != now;
        *shown = now;
        is_new
    });
    let Some((errand, from)) = next.zip(actor.model.from.clone()) else {
        return;
    };
    let stopping = actor.model.stopping.clone();
    let me = actor.handle().clone();
    let reading = async move {
        let reading = read(&from.files, &from.folder, &errand.path);
        let result = tokio::select! {
            () = stopping.cancelled() => return,
            result = reading => result,
        };
        me.send(WasRead { errand, result }).await;
    };
    drop(actor.handle().tracker().spawn(reading));
}

/// Reads the picture at `path` in `folder`, if the model's tools may.
async fn read(files: &Files, folder: &Path, path: &Path) -> Result<Read, NotShown> {
    let MessagePrepared {
        content, left_out, ..
    } = files.named(folder, path).await?;
    let image = content.images().next().cloned().ok_or_else(|| {
        let why = left_out.into_iter().next().map(|one| one.why);
        why.map_or(NotShown::Missing, NotShown::Refused)
    })?;
    let file = folder.join(path);
    let ready = runtime::task::spawn_blocking(move || {
        let modified = std::fs::metadata(file).and_then(|file| file.modified());
        Picture::of(&image).map(|picture| Read {
            picture,
            modified: modified.ok(),
        })
    });
    ready.await.unwrap_or_else(|_| {
        Err(NotShown::Refused(
            acton_ai::mention::WhyLeftOut::Unreadable {
                reason: "the reading of it broke off".to_owned(),
            },
        ))
    })
}

/// Sets up the actor. The supervisor calls this for every incarnation, and
/// one that had to be started again reads the pictures again.
fn configure(gallery: &mut ManagedActor<Idle, Gallery>, start: &Start) {
    gallery.model.from.clone_from(&start.from);
    gallery.model.feed = start.feed.clone();
    let chat = start.chat.clone();

    gallery
        .mutate_on_sync::<Look>(|actor, ctx| {
            let Gallery { wall, from, .. } = &mut actor.model;
            let folder = from.as_ref().map(|from| &*from.folder);
            wall.turn_to(&ctx.message().answers, folder);
            go_on(actor);
        })
        .mutate_on_sync::<WasRead>(|actor, ctx| {
            let WasRead { errand, result } = ctx.message().clone();
            actor.model.wall.was_read(&errand, result);
            go_on(actor);
        });
    gallery.before_stop(|actor| {
        actor.model.stopping.cancel();
        Reply::ready()
    });
    gallery.after_start(move |actor| {
        let looking = follow(
            chat.clone(),
            actor.handle().clone(),
            actor.model.stopping.clone(),
        );
        drop(actor.handle().tracker().spawn(looking));
        Reply::ready()
    });
}

/// Looks at the chat whenever it is published, and tells the actor when its
/// answers name other pictures than at the last look.
async fn follow(
    mut chat: watch::Receiver<ChatView>,
    gallery: ActorHandle,
    stopping: CancellationToken,
) {
    let mut reader = Reader::default();
    let mut told = Vec::new();
    loop {
        // A copy, which is cheap, so that nobody waits to publish the next.
        let view = chat.borrow_and_update().clone();
        let answers = reader.look(&view);
        reader.forget_the_rest(&view);
        if answers != told {
            told.clone_from(&answers);
            gallery.send(Look { answers }).await;
        }
        let more = tokio::select! {
            () = stopping.cancelled() => false,
            changed = chat.changed() => changed.is_ok(),
        };
        if !more {
            break;
        }
    }
}

/// Starts what has the pictures of `chat` ready, under `supervisor`. They
/// are files in the folder of `from`, and the other half of it reads them.
/// With `None` there are no pictures, and the feed says so of each.
///
/// # Errors
///
/// Fails if the actor does not start.
pub async fn start(
    runtime: &ActorRuntime,
    supervisor: &SupervisorHandle,
    from: Option<(&Path, Files)>,
    chat: watch::Receiver<ChatView>,
) -> anyhow::Result<Feed> {
    let (feed, shown) = watch::channel(Pictures::default());
    let start = Start {
        from: from.map(|(folder, files)| From {
            folder: Arc::from(folder),
            files,
        }),
        chat,
        feed,
    };
    let config = ActorConfig::for_supervised_child(
        "gallery",
        (**supervisor).clone(),
        Some(runtime.broker()),
    )
    .context("the pictures of the chat could not be named")?;
    supervisor
        .supervise_with::<Gallery, _>(runtime, config, move |gallery| configure(gallery, &start))
        .await
        .context("the pictures of the chat did not start")?;
    Ok(Feed(shown))
}

#[cfg(test)]
mod tests {
    use acton_ai::mention::WhyLeftOut;
    use acton_ai::types::TurnId;

    use super::*;
    use crate::chat::{Ending, LiveView, Step};
    use crate::mention::testing::Project;
    use crate::pictures::picture::testing::png;

    /// Long enough for any machine, short enough to fail a hung test.
    const PATIENCE: Duration = Duration::from_secs(20);

    fn answer(id: &EntryId, names: &[&str], over: bool) -> Answer {
        Answer {
            id: id.clone(),
            names: names.iter().map(|name| Arc::from(*name)).collect(),
            over,
            ended: over.then(SystemTime::now),
        }
    }

    fn read_as(width: u32, modified: Option<SystemTime>) -> Result<Read, NotShown> {
        let image = acton_ai::mention::Attached::bytes("one", png(width, 1));
        let picture = Picture::of(&image.read().expect("it is a picture"))?;
        Ok(Read { picture, modified })
    }

    fn standings(wall: &Wall, id: &EntryId) -> Vec<Standing> {
        let all = wall.published();
        let hung = all.of(id).into_iter().flat_map(|hung| hung.iter());
        hung.map(|one| one.standing.clone()).collect()
    }

    fn width(standing: &Standing) -> Option<u8> {
        match standing {
            Standing::Shown(picture) => Some(picture.bytes()[19]),
            _ => None,
        }
    }

    const HERE: &str = "/project";

    #[test]
    fn a_picture_is_read_as_it_is_named_and_once_more_when_the_answer_is_over() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let folder = Some(Path::new(HERE));
        wall.turn_to(&[answer(&id, &["a.png"], false)], folder);
        let errand = wall.next().expect("it is to be read");
        assert_eq!(wall.next(), None, "one is read at a time");
        wall.was_read(&errand, read_as(1, None));
        assert_eq!(wall.next(), None, "it was read just now");

        wall.turn_to(&[answer(&id, &["a.png"], true)], folder);
        let shown = standings(&wall, &id);
        assert_eq!(width(&shown[0]), Some(1), "it stays meanwhile");
        let errand = wall.next().expect("it may be another by now");
        wall.was_read(&errand, read_as(1, None));
        assert_eq!(standings(&wall, &id), shown, "the same bytes are the same");
        assert_eq!(wall.next(), None, "it is never read again");
    }

    #[test]
    fn a_read_that_began_before_the_end_is_followed_by_another() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let folder = Some(Path::new(HERE));
        wall.turn_to(&[answer(&id, &["a.png"], false)], folder);
        let errand = wall.next().expect("it is to be read");
        wall.turn_to(&[answer(&id, &["a.png"], true)], folder);
        wall.was_read(&errand, read_as(1, None));
        let errand = wall.next().expect("once more");
        wall.was_read(&errand, read_as(2, None));
        assert_eq!(width(&standings(&wall, &id)[0]), Some(2));
    }

    #[test]
    fn a_file_that_is_not_there_yet_is_awaited_until_the_answer_is_over() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let folder = Some(Path::new(HERE));
        wall.turn_to(&[answer(&id, &["a.png"], false)], folder);
        let errand = wall.next().expect("it is to be read");
        wall.was_read(&errand, Err(NotShown::Missing));
        assert_eq!(standings(&wall, &id), [Standing::Awaited]);

        wall.turn_to(&[answer(&id, &["a.png"], true)], folder);
        let errand = wall.next().expect("once more");
        wall.was_read(&errand, Err(NotShown::Missing));
        let missing = Standing::Not(NotShown::Missing);
        assert_eq!(standings(&wall, &id), [missing]);
    }

    #[test]
    fn a_picture_that_was_shown_stays_when_its_file_goes_away() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let folder = Some(Path::new(HERE));
        wall.turn_to(&[answer(&id, &["a.png"], false)], folder);
        let errand = wall.next().expect("it is to be read");
        wall.was_read(&errand, read_as(1, None));
        wall.turn_to(&[answer(&id, &["a.png"], true)], folder);
        let errand = wall.next().expect("once more");
        wall.was_read(&errand, Err(NotShown::Missing));
        assert_eq!(width(&standings(&wall, &id)[0]), Some(1));
    }

    #[test]
    fn what_can_be_no_file_is_never_read() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let names = ["https://example.com/a.png", "../a.png"];
        wall.turn_to(&[answer(&id, &names, false)], Some(Path::new(HERE)));
        assert_eq!(wall.next(), None);
        let outside = NotShown::Refused(WhyLeftOut::OutOfReach);
        assert_eq!(
            standings(&wall, &id),
            [Standing::Not(NotShown::Address), Standing::Not(outside)]
        );
        // The person reads what the answer calls it.
        let all = wall.published();
        assert_eq!(&*all.of(&id).expect("they are there")[0].path, names[0]);
    }

    #[test]
    fn a_chat_without_a_folder_has_no_pictures_and_says_so() {
        let (id, mut wall) = (EntryId::new(), Wall::default());
        let names = ["https://example.com/a.png", "a.png", "/a.png"];
        wall.turn_to(&[answer(&id, &names, true)], None);
        assert_eq!(wall.next(), None);
        assert_eq!(
            standings(&wall, &id),
            [NotShown::Address, NotShown::NoFolder, NotShown::NoFolder].map(Standing::Not)
        );
    }

    #[test]
    fn pictures_that_take_much_room_push_out_older_ones() {
        let ids = [(); 3].map(|()| EntryId::new());
        let answers = ids.clone().map(|id| answer(&id, &["a.png"], true));
        let mut wall = Wall::default();
        wall.turn_to(&answers, Some(Path::new(HERE)));
        while let Some(errand) = wall.next() {
            wall.was_read(
                &errand,
                read_as(u32::try_from(MOST_POINTS).expect("it fits"), None),
            );
        }
        let away = Standing::Not(NotShown::PutAway);
        assert_eq!(standings(&wall, &ids[0]), [away]);
        for id in &ids[1..] {
            assert!(matches!(standings(&wall, id)[..], [Standing::Shown(_)]));
        }
    }

    #[test]
    fn a_file_that_is_newer_than_its_answer_is_said_to_have_changed() {
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let after = |seconds| Some(then + Duration::from_secs(seconds));
        assert!(is_newer(after(3), Some(then)));
        assert!(!is_newer(after(1), Some(then)), "clocks differ a little");
        assert!(!is_newer(Some(then), after(60)));
        assert!(!is_newer(after(60), None));
        assert!(!is_newer(None, Some(then)));

        let (id, mut wall) = (EntryId::new(), Wall::default());
        let ended = Some(then);
        let answer = Answer {
            ended,
            ..answer(&id, &["a.png"], true)
        };
        wall.turn_to(&[answer], Some(Path::new(HERE)));
        let errand = wall.next().expect("it is to be read");
        wall.was_read(&errand, read_as(1, after(60)));
        assert!(wall.published().of(&id).expect("it is there")[0].changed);
    }

    #[test]
    fn the_newest_pictures_are_read_first_and_the_oldest_put_away() {
        let ids: Vec<_> = (0..KEPT + 2).map(|_| EntryId::new()).collect();
        let answers: Vec<_> = ids.iter().map(|id| answer(id, &["a.png"], true)).collect();
        let mut wall = Wall::default();
        wall.turn_to(&answers, Some(Path::new(HERE)));
        let away = [Standing::Not(NotShown::PutAway)];
        assert_eq!(standings(&wall, &ids[0]), away);
        assert_eq!(standings(&wall, &ids[1]), away);
        assert_eq!(standings(&wall, &ids[2]), [Standing::Awaited]);
        let first = wall.next().expect("there is one to read");
        assert_eq!(Some(&first.key.answer), ids.last());
    }

    #[test]
    fn pictures_of_answers_that_are_gone_are_let_go() {
        let (one, two, mut wall) = (EntryId::new(), EntryId::new(), Wall::default());
        let folder = Some(Path::new(HERE));
        let first = answer(&one, &["a.png"], true);
        wall.turn_to(&[first.clone(), answer(&two, &["b.png"], true)], folder);
        let before = wall.published();
        let errand = wall.next().expect("it is to be read");
        // The chat went back to before the second answer.
        wall.turn_to(&[first], folder);
        wall.was_read(&errand, read_as(1, None));
        let now = wall.published();
        assert_eq!(now.of(&two), None);
        assert_eq!(now.since(&before).collect::<Vec<_>>(), [&two]);
        assert!(wall.next().is_some(), "the first one is still to be read");
    }

    #[test]
    fn a_text_is_read_again_only_when_it_has_changed() {
        let mut chat = ChatView {
            settled: Arc::from([
                Row::complete(Role::User, "![mine](mine.png)"),
                Row::complete(Role::Assistant, "![a](a.png)"),
                Row::complete(Role::Assistant, "no picture"),
            ]),
            ..ChatView::default()
        };
        let mut reader = Reader::default();
        let answers = reader.look(&chat);
        assert_eq!(answers.len(), 1, "a question shows none");
        assert_eq!(answers[0].id, chat.settled[1].id);
        assert!(Arc::ptr_eq(&reader.look(&chat)[0].names, &answers[0].names));

        chat.settled = Arc::default();
        reader.forget_the_rest(&chat);
        assert!(reader.known.is_empty());
    }

    fn arriving(id: &EntryId, text: &str) -> ChatView {
        ChatView {
            live: Some(LiveView {
                id: id.clone(),
                text: Arc::from(text),
                tools: Arc::default(),
                for_agents: Arc::default(),
                said: Arc::default(),
                proposal: None,
                checked: None,
                skills_changed: None,
                without: Arc::default(),
                step: Step::Answering,
                elapsed: Duration::ZERO,
            }),
            ..ChatView::default()
        }
    }

    fn finished(id: &EntryId, text: &str) -> ChatView {
        let row = Row {
            id: id.clone(),
            ending: Ending::Complete,
            turn: Some(TurnId::new()),
            ..Row::complete(Role::Assistant, text)
        };
        ChatView {
            settled: Arc::from([row]),
            ..ChatView::default()
        }
    }

    /// Waits until the pictures of `id` look the way `seen` says.
    async fn until(feed: &mut Feed, id: &EntryId, seen: impl Fn(&[Hung]) -> bool) -> Arc<[Hung]> {
        tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(hung) = feed.latest().of(id).filter(|hung| seen(hung)) {
                    return Arc::clone(hung);
                }
                assert!(feed.changed().await, "the pictures went away");
            }
        })
        .await
        .expect("the pictures are read in time")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pictures_of_a_chat_are_read_from_its_folder() {
        let project = Project::with(&[
            ("out/my plot.png", &png(3, 2)[..]),
            ("notes.png", b"only words"),
            ("notes.txt", b"only words"),
        ])
        .await;
        let id = EntryId::new();
        let text = "![a](out/my%20plot.png) ![b](notes.png) ![c](notes.txt) ![d](later.png)";
        let (chat, view) = watch::channel(arriving(&id, text));
        let mut feed = project.gallery(view).await;
        let is_read = |hung: &[Hung]| matches!(hung[0].standing, Standing::Shown(_));
        let hung = until(&mut feed, &id, is_read).await;
        assert_eq!(hung.len(), 4);
        assert_eq!(&*hung[0].path, "out/my plot.png");

        // A tool makes the last one before the answer is over.
        std::fs::write(project.folder().join("later.png"), png(5, 5)).expect("it is written");
        chat.send_replace(finished(&id, text));
        let all_are_read = |hung: &[Hung]| {
            let is_open = |one: &Hung| one.standing == Standing::Awaited;
            !hung.iter().any(is_open)
        };
        let hung = until(&mut feed, &id, all_are_read).await;
        assert!(matches!(&hung[0].standing, Standing::Shown(one) if one.bytes() == png(3, 2)));
        let no_picture = NotShown::Refused(WhyLeftOut::NotAPicture);
        assert_eq!(hung[1].standing, Standing::Not(no_picture));
        assert_eq!(hung[2].standing, Standing::Not(NotShown::Missing));
        assert!(matches!(&hung[3].standing, Standing::Shown(one) if one.bytes() == png(5, 5)));
        assert!(hung.iter().all(|one| !one.changed));
        project.close().await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_that_leads_out_of_the_folder_is_not_followed() {
        let elsewhere = tempfile::tempdir().expect("there is room for a folder");
        let secret = elsewhere.path().join("secret.png");
        std::fs::write(&secret, png(1, 1)).expect("it is written");
        let project = Project::with(&[]).await;
        let link = project.folder().join("mine.png");
        std::os::unix::fs::symlink(&secret, link).expect("it is linked");
        let id = EntryId::new();
        let (_chat, view) = watch::channel(finished(&id, "![a](mine.png)"));
        let mut feed = project.gallery(view).await;
        let is_read = |hung: &[Hung]| hung[0].standing != Standing::Awaited;
        let hung = until(&mut feed, &id, is_read).await;
        let outside = NotShown::Refused(WhyLeftOut::OutOfReach);
        assert_eq!(hung[0].standing, Standing::Not(outside));
        project.close().await;
    }
}
