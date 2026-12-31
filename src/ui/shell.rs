//! The window's root: what is shown before, and in place of, the chat.
//!
//! The window opens at once. While the engine starts it says so, with a
//! running time, and then becomes the chat. If no model can be started it
//! becomes the explanation of why.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::attention::Standing;
use acton_ai::config::conversation::ConversationSettings;
use acton_ai::input::SavedUnsent;
use acton_reactive::prelude::runtime::sync::watch;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, Context, Div, Entity, FocusHandle, SharedString,
    Subscription, Task, WeakEntity, Window, div, px,
};

use super::account::Picked;
use super::enter::Enters;
use super::named::taken;
use super::put_by::{self, PutBy, Unsaid, WrittenIn};
use super::setup::{Before, Closed, GoneTo, TryAgain};
use super::window::{
    Answering, Behind, Brought, ChatAllowed, ChatPicked, Chats as Saved, Closes, EngineNeeded,
    FolderChosen, KeptPicked, NewChat, OpenPicked, Reasoning, StaysHere,
};
use super::wordmark::wordmark;
use super::{ChatWindow, SetupNeeded, calling, chrome, format};
pub(super) use beside::Awaits;
use beside::To;

mod beside;

use crate::account::{AccountBridge, AccountIntent, Choice, Effort};
use crate::between::{Agreed, Between, Goes};
use crate::calling::Bridge as Calls;
use crate::engine::{Carried, Next, Opened, Source, chat_folder};
use crate::engines::{self, Began, Engines, EnginesNow, Opening, Starting, ToOpen, Wish};
use crate::library::{ChatId, LibraryBridge, LibraryIntent, Listed, NotOpened, Reopened};
use crate::models::Running;
use crate::open_chats::{Chat, OpenId, OpenNow, Seen};
use crate::program_end::ProgramEnd;
use crate::setup::Problem;
use crate::spent::Keeper;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::started::StartedIn;
use crate::trust::{Folder, Tools};

/// How often the running time of a start is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// What the window shows.
enum Screen {
    /// The engine is starting.
    Starting {
        /// What is starting, as the window says it.
        what: SharedString,
        since: Instant,
        /// Waits for the engine. Dropping it stops the waiting.
        _engine: Task<()>,
        /// Draws the running time again every second.
        _clock: Task<()>,
    },
    Chat(Entity<ChatWindow>),
    Setup(Entity<SetupNeeded>),
}

/// What the window starts engines with, for as long as it is open.
#[derive(Clone, Debug)]
pub struct Start {
    /// Where the model comes from.
    pub source: Source,
    /// The folder the model's tools work in, or why there is none.
    pub folder: Folder,
    /// The workers engines run on.
    pub workers: tokio::runtime::Handle,
    /// The window's ends of the ChatGPT sign-in. `None` when the app runs
    /// on its scripted model, which signs in nowhere.
    pub account: Option<AccountBridge>,
    /// The window's ends of the saved chats.
    pub library: LibraryBridge,
    /// Where the count against the setup's caps is kept between the
    /// engines of this run.
    pub spent: Keeper,
    /// Says when the system ends the program.
    pub end: ProgramEnd,
}

impl Start {
    /// What the app begins with: a new chat in the folder it was started in.
    #[must_use]
    pub fn first(&self) -> Wish {
        self.new_in(&self.folder, ConversationSettings::default())
    }

    /// A chat with nothing in it, in an engine of `folder`.
    fn new_in(&self, folder: &Folder, own: ConversationSettings) -> Wish {
        let chat = Carried {
            saved: Some(self.library.shelf.new_chat(chat_folder(folder))),
            own,
            ..Carried::default()
        };
        Wish {
            source: self.source.clone(),
            folder: folder.clone(),
            chat: chat.into(),
        }
    }
}

/// What the window of `chat` is built on, which is in the engine `opened`.
fn behind(
    chat: &Chat,
    opened: Arc<Opened>,
    engines: watch::Receiver<EnginesNow>,
    running: Running,
    tools: Tools,
    awaits: Awaits,
    seen: Seen,
) -> Behind {
    let engine = &opened.engine;
    let Awaits {
        joins_again, gone, ..
    } = awaits;
    Behind {
        bridge: chat.bridge(),
        settings: engine.settings(),
        changes: engine.settings_intents(),
        catalog: engine.catalog(),
        agents: engine.agents(),
        projects: engine.projects(),
        tasks: engine.tasks(),
        files: chat.instructions(),
        answers: chat.instruction_intents(),
        skills: engine.skills(),
        calls: Calls {
            here: engine.chats().person(),
            feed: chat.calls().feed,
        },
        memory: chat.memory(),
        facts: engine.facts(),
        evals: engine.evals(),
        mentions: engine.mentions(),
        pictures: chat.pictures(),
        own_instructions: engine.own_instructions(),
        running,
        tools,
        joins_again,
        gone,
        opened,
        engines,
        id: chat.id().clone(),
        seen,
    }
}

/// The root view of the app's window.
pub struct Shell {
    folder: SharedString,
    /// What the next engine is started with, and the folder the window is in.
    start: Start,
    /// The engines that run, one for each folder that has a chat open. `None`
    /// until the first has started, and when they stop.
    engines: Option<Engines>,
    /// The chat that is between two engines: the one it was in was stopped
    /// for a model it did not have, and the next one takes the chat over.
    /// It is kept until an engine has started, so a start that fails does
    /// not end the chat and costs it nothing it had.
    between: Option<Between>,
    /// What the next chat window has from the ones before it: above all what
    /// the person had written in its chat and not sent.
    brought: Brought,
    /// What the person had written in the chats the window has left.
    put_by: PutBy,
    /// Looks for what the draft names in the folder the window left, and
    /// puts it into `brought`. The next chat window waits for it.
    naming: Option<Task<()>>,
    /// Whether a saved chat the person picked is being read.
    picking: bool,
    /// The number of the trip to another chat that the person waits for.
    /// Another pick waits for that one.
    on_its_way: Option<u64>,
    /// How many there were.
    trips: u64,
    /// Lets go of the chat the window turned from last. The next one to turn
    /// to waits for it.
    settling: Option<tokio::task::JoinHandle<()>>,
    /// What the open chats still wait for that the window has turned from.
    awaited: HashMap<OpenId, Awaits>,
    /// The chats of the engines before, when all were stopped, until the next
    /// ones know how they ended.
    before_this: Option<watch::Receiver<OpenNow>>,
    /// Whether the start on its way, or the one that failed last, was one
    /// more try of the start before it.
    tried_again: bool,
    screen: Screen,
    /// Which press of `Enter` the next one belongs to.
    enters: Enters<Option<FocusHandle>>,
    /// Sees each key before anything in the window does.
    _keys: Subscription,
}

impl Shell {
    /// Builds the window for an engine on its way, or for the reason there
    /// is none.
    pub fn new(
        opening: Opening,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        calling::bring_back(window, cx);
        let end = start.end.clone();
        cx.spawn(async move |this, cx| {
            end.has_come().await;
            let _ = this.update(cx, Self::close);
        })
        .detach();
        let screen = Self::opening(opening, &start, Before::default(), window, cx);
        Self {
            folder: chrome::folder_named(start.folder.as_deref().ok()),
            start,
            engines: None,
            between: None,
            brought: Brought::default(),
            put_by: PutBy::default(),
            naming: None,
            picking: false,
            on_its_way: None,
            trips: 0,
            settling: None,
            awaited: HashMap::new(),
            before_this: None,
            tried_again: false,
            screen,
            enters: Enters::default(),
            _keys: Self::watch_the_keys(window, cx),
        }
    }

    fn opening(
        opening: Opening,
        start: &Start,
        before: Before,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Screen {
        // Until there is a chat, nothing is known about how it stands.
        let folder = chrome::folder_named(start.folder.as_deref().ok());
        window.set_window_title(&calling::title(Standing::Quiet, &folder));
        match opening {
            Opening::Refused(problem) => Self::setup(&problem, start, before, window, cx),
            Opening::Starting(starting) => Self::starting(starting, window, cx),
        }
    }

    /// Drops an `Enter` that belongs to the one before it, wherever that one
    /// took the keyboard.
    fn watch_the_keys(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let this = cx.weak_entity();
        let here = window.window_handle();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != here {
                return;
            }
            let key = &event.keystroke;
            let enter = key.key == "enter" && !key.modifiers.modified();
            let place = window.focused(cx);
            let counts = this.update(cx, |this, _| {
                if enter {
                    return this.enters.counts(place, Instant::now());
                }
                this.enters.went_on();
                true
            });
            if matches!(counts, Ok(false)) {
                cx.stop_propagation();
            }
        })
    }

    /// Closes the window, as its close button does, also for a program that
    /// has to end.
    fn close(&mut self, cx: &mut Context<Self>) {
        match &self.screen {
            Screen::Chat(chat) => chat.update(cx, ChatWindow::close),
            Screen::Starting { .. } | Screen::Setup(_) => self.stop_all(cx),
        }
    }

    /// Stops all engines and quits when they have stopped, so the window
    /// stays until then.
    fn stop_all(&mut self, cx: &mut Context<Self>) {
        let Some(engines) = self.engines.take() else {
            cx.quit();
            return;
        };
        let closing = engines.close(&self.start.workers);
        cx.spawn(async move |_, cx| {
            closing.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Has the window's close button stop what runs, for as long as there is
    /// no chat in it.
    fn closes_without_a_chat(window: &Window, cx: &Context<Self>) {
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| this.update(cx, Self::close).is_err());
    }

    fn show(&mut self, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = Self::opening(opening, &self.start, self.before(cx), window, cx);
        cx.notify();
    }

    /// What the window that explains a failed start says of what came
    /// before it: whether a chat waits for an engine, whether this was one
    /// more try, and which other chats are open.
    fn before(&self, cx: &App) -> Before {
        Before {
            keeps_chat: self.between.as_ref().is_some_and(Between::has_a_chat),
            tried_again: self.tried_again,
            others: self.open_elsewhere(cx),
        }
    }

    /// Remembers what the person picked to answer with: for the next
    /// engine this window starts, and for the next start of the app.
    fn remember(&mut self, choice: Choice) {
        if let Some(account) = &self.start.account {
            account.intents.send(AccountIntent::Choose(choice.clone()));
        }
        self.start.source = self.start.source.clone().answering_with(choice);
    }

    /// Remembers how much the person picked for the model to reason.
    fn remember_effort(&mut self, effort: Effort) {
        if let Some(account) = &self.start.account {
            account.intents.send(AccountIntent::Reason(effort));
        }
        self.start.source = self.start.source.clone().reasoning(effort);
    }

    /// Goes on with the chat behind an engine that has the model the
    /// person picked: the engine of this folder is stopped and another is
    /// started with it. The window says it is loading in between. What the
    /// person agreed to give up for the model goes once that has started.
    fn take_over(
        &mut self,
        chat: &Entity<ChatWindow>,
        agreed: Agreed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(engines) = &self.engines else {
            return;
        };
        let folder = self.start.folder.clone();
        let id = chat.read(cx).id().clone();
        // Another chat of this folder went to work just now.
        let mut loses = engines.way().loses(&folder).unwrap_or_default();
        loses.chats.retain(|(other, _)| *other.id() != id);
        if !loses.chats.is_empty() {
            chat.update(cx, |chat, cx| chat.waits_after_all(agreed, cx));
            return;
        }
        let carried = engines
            .chats()
            .borrow()
            .opened(&id)
            .map(|one| one.chat.carried());
        let Some(carried) = carried.filter(|_| self.stops(chat, cx)) else {
            return;
        };
        let choice = agreed.choice.clone();
        self.remember(choice.clone());
        // The messages that wait go with the chat.
        self.brought = Self::the_same_chat(chat.read(cx), cx);
        // The chat goes on with the effort it has. That is not always the
        // one that is remembered for new chats: the person may have said
        // yes to another that the model proposed.
        let effort = chat.read(cx).effort();
        let between = self.between.insert(Between::new(carried, Some(agreed)));
        let goes = between.goes_to(&choice, effort);
        let wish = self.goes_on(goes);
        self.starts_anew(wish, Some(id), window, cx);
    }

    /// The chat that was between two engines, for the next one of this
    /// folder.
    fn goes_on(&self, Goes { chat, effort }: Goes) -> Wish {
        Wish {
            source: self.start.source.clone().reasoning(effort),
            folder: self.start.folder.clone(),
            chat: chat.into(),
        }
    }

    /// Starts an engine for a chat while the window shows none, in the place
    /// of the one that runs in its folder. `carried` is the chat when it is
    /// open in that one. The engines of other folders go on. Where there are
    /// none, everything is set up anew, with what is in the setup by now.
    fn starts_anew(
        &mut self,
        wish: Wish,
        carried: Option<OpenId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_its_way = None;
        let workers = self.start.workers.clone();
        let opening = match self.engines.take() {
            Some(engines) if !engines.has_only(&wish.folder) => {
                let opening = engines.way().begin(wish, carried, &workers);
                self.engines = Some(engines);
                opening
            }
            before => {
                if let Some(before) = &before {
                    self.before_this = Some(before.chats());
                }
                engines::begin(wish, before, &workers, Some(self.start.spent.clone()))
            }
        };
        self.show(opening, window, cx);
    }

    /// Leaves `chat` for the chat `to`, whose engine works in `folder`.
    /// What the person had written in the one is put by, and what they had
    /// written in the other is brought back. A new chat with nothing said
    /// in it that goes to another folder is still that chat.
    fn leave_for(
        &mut self,
        to: &WrittenIn,
        folder: Folder,
        chat: &Entity<ChatWindow>,
        cx: &mut Context<Self>,
    ) {
        let left = chat.read(cx);
        self.put_by.put(left.written_in(), left.unsaid(cx));
        let Unsaid {
            text,
            dropped,
            mentions,
            pictures,
            names,
            folder: before,
        } = self.put_by.take(to);
        self.brought = Brought {
            draft: text,
            dropped,
            pictures,
            names,
            at: left.opens_at(),
            setting: left.typed_setting(cx),
            agents: left.unsaved_agents(cx),
            project: left.unsaved_project(cx),
            ..Brought::default()
        };
        if before.is_some() && before.as_ref() != folder.as_ref().ok() {
            // What the draft names behind an `@` was picked in the folder
            // it was written in. The disk may be a slow one, so the window
            // looks beside its own work, while the next engine starts.
            let text = self.brought.draft.clone();
            let looking =
                cx.background_spawn(async move { taken(&text, &mentions, before.as_deref()) });
            self.naming = Some(cx.spawn(async move |this, cx| {
                let taken = looking.await;
                let _ = this.update(cx, |this, _| this.brought.takes(taken));
            }));
        }
        self.start.folder = folder;
        self.folder = chrome::folder_named(self.start.folder.as_deref().ok());
    }

    /// Brings what the engine kept of a chat to its message box, unless the
    /// window knows better.
    async fn bring_back(this: &WeakEntity<Self>, kept: &SavedUnsent, cx: &mut AsyncWindowContext) {
        let folder = this.update(cx, |this, _| {
            let folder = this.start.folder.as_ref().ok().cloned();
            this.brought.is_nothing().then_some(folder)
        });
        let Ok(Some(folder)) = folder else {
            return;
        };
        let back = Some(put_by::back(kept));
        let words = beside::words(Unsaid::from(&kept.unsent), back, folder.as_deref(), cx).await;
        let _ = this.update(cx, |this, _| {
            let before = std::mem::take(&mut this.brought);
            let mut names = words.names;
            names.extend(before.names);
            this.brought = Brought {
                draft: words.draft,
                dropped: words.dropped,
                pictures: words.pictures,
                back: words.back,
                names,
                ..before
            };
        });
    }

    /// What a window brings along for the chat it has.
    fn the_same_chat(chat: &ChatWindow, cx: &App) -> Brought {
        let draft = chat.draft(cx);
        Brought {
            dropped: chat.dropped_in(&draft),
            draft,
            pictures: chat.pictures_beside(),
            names: chat.names_from_before(),
            from: chat.came_from(),
            typed: chat.sent_here(),
            at: chat.stands_at(),
            setting: chat.typed_setting(cx),
            agents: chat.unsaved_agents(cx),
            project: chat.unsaved_project(cx),
            stays: true,
            ..Brought::default()
        }
    }

    /// Leaves `chat` for one that a new engine of its folder is started for,
    /// in which nothing is lost with the one that runs. `read` is the chat
    /// when it is a saved one that was read.
    fn replaces(
        &mut self,
        chat: &Entity<ChatWindow>,
        wish: Wish,
        read: Option<ChatId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window is closing.
        if !self.stops(chat, cx) {
            self.lets_go_of_what_was_read(read);
            return;
        }
        let saved = match &wish.chat {
            ToOpen::Saved(_, listed) => Some(listed.id.clone()),
            ToOpen::Carried(_) => read.clone(),
        };
        self.leave_for(&saved, wish.folder.clone(), chat, cx);
        if let (ToOpen::Carried(carried), Some(_)) = (&wish.chat, &read) {
            self.between = Some(Between::new((**carried).clone(), None));
        }
        self.starts_anew(wish, None, window, cx);
    }

    /// The engine that `chat` is in is about to stop, for another one in its
    /// place. `false` when the window was told so before.
    fn stops(&mut self, chat: &Entity<ChatWindow>, cx: &mut Context<Self>) -> bool {
        let Some(opened) = chat.update(cx, ChatWindow::take_engine) else {
            return false;
        };
        let here = chat.read(cx).id();
        let chats = opened.engine.chats().watch();
        let now = chats.borrow();
        let stop = now.chats.iter();
        for one in stop.filter(|one| one.chat.engine() == opened.engine.id()) {
            self.awaited.remove(one.chat.id());
            // The messages that wait in the other chats do not go on in
            // them. They come back with what the engine has kept of the
            // message box, and the window knows of the box alone.
            let waits = !one.chat.bridge().feed.latest().queue.waiting().is_empty();
            if waits && one.chat.id() != here && one.chat.saved_as().is_some() {
                self.put_by.take(&one.chat.saved_as().cloned());
            }
        }
        true
    }

    /// Whether the engine that `chat` is in is better replaced for the next
    /// one in its folder. It has something the person changed only when it
    /// is set up anew, which nothing in another folder may stop.
    fn starts_over(&self, chat: &Entity<ChatWindow>, cx: &App) -> bool {
        let engines = self.engines.as_ref();
        let is_alone = engines.is_some_and(|engines| {
            let folder = &self.start.folder;
            let loses = engines.way().loses(folder);
            let has_kept = loses.is_some_and(|loses| loses.questions.is_some());
            engines.has_only(folder) && !has_kept
        });
        is_alone && chat.read(cx).starts_over(cx)
    }

    /// Starts a chat with nothing in it. The chat that was open goes on
    /// without the person and stays among the saved ones.
    fn new_chat(&mut self, chat: &Entity<ChatWindow>, window: &mut Window, cx: &mut Context<Self>) {
        if self.starts_over(chat, cx) {
            let wish = self.start.first();
            self.replaces(chat, wish, None, window, cx);
        } else {
            self.go_beside(chat, To::New, window, cx);
        }
    }

    /// Takes the saved chat the person picked and reads it, where the
    /// saved chats run. The chat that is open stays until that has worked:
    /// a chat another window has open is refused, and then nothing here
    /// has changed.
    fn open_saved(
        &mut self,
        chat: &Entity<ChatWindow>,
        listed: Listed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picking || self.on_its_way.is_some() {
            return;
        }
        // An engine has this one, so there is nothing to read or to ask.
        if self.is_known(&listed.id) {
            self.go_beside(chat, To::Known(Box::new(listed)), window, cx);
            return;
        }
        self.picking = true;
        let shelf = self.start.library.shelf.clone();
        let picked = listed.clone();
        let source = self.start.source.clone();
        let here = self.start.folder.clone().ok();
        let taking = self.start.workers.spawn(async move {
            let reopened = shelf.open(&picked).await?;
            // The disk may be a slow one, and nothing waits here.
            let folder = reopened.chat.folder().map(str::to_owned);
            let kept = folder.clone();
            let looking = tokio::task::spawn_blocking(move || {
                StartedIn::of(folder.as_deref(), here.as_deref())
            });
            let started = looking
                .await
                .unwrap_or_else(|error| StartedIn::unseen(kept, error.to_string()));
            let next = Next::of(source, reopened.own().clone()).await;
            Ok((reopened, started, next))
        });
        let chat = chat.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let taken = taking
                .await
                .unwrap_or_else(|error| Err(NotOpened::Unread(error.to_string())));
            let _ = this.update_in(cx, |this, window, cx| {
                this.picking = false;
                // The window that asked has gone: the chat is let go.
                let Some(chat) = chat.upgrade() else {
                    if let Ok((reopened, ..)) = taken {
                        this.let_go(&reopened);
                    }
                    return;
                };
                match taken {
                    // The window says whether the chat may go on at once.
                    // If the person has to be asked first, the window
                    // keeps the chat and says so with `ChatAllowed`.
                    Ok((reopened, started, next)) => {
                        let allowed = chat.update(cx, |chat, cx| {
                            chat.read(listed, reopened, started, next, cx)
                        });
                        if let Some(allowed) = allowed {
                            this.go_on_with(&chat, allowed, window, cx);
                        }
                    }
                    Err(why) => {
                        chat.update(cx, |chat, cx| chat.not_opened(&why, window, cx));
                    }
                }
            });
        })
        .detach();
    }

    /// Lets go of a saved chat that was opened and that nobody goes on with.
    fn let_go(&self, reopened: &Reopened) {
        let chat = reopened.chat.id().clone();
        self.start.library.intents.send(LibraryIntent::LetGo(chat));
    }

    /// Goes on with a saved chat in the folder it was started in, where that
    /// can be used, and in the one the window is in where it cannot.
    fn go_on_with(
        &mut self,
        chat: &Entity<ChatWindow>,
        ChatAllowed { reopened, folder }: ChatAllowed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if folder.is_none() && self.starts_over(chat, cx) {
            let read = reopened.chat.id().clone();
            let wish = self.goes_on_here(reopened);
            self.replaces(chat, wish, Some(read), window, cx);
        } else {
            let to = To::Read(Box::new(reopened), folder);
            self.go_beside(chat, to, window, cx);
        }
    }

    /// Starts an engine on what the person picked where none runs: in the
    /// window that explains why no model could be started. A chat that was
    /// between two engines goes on behind this one.
    fn answer_with(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Setup(_)) {
            return;
        }
        self.tried_again = false;
        self.remember(choice.clone());
        // The pick is for the chat that waits here, whatever it was on.
        let last = self.start.source.effort();
        let goes = self
            .between
            .as_mut()
            .map(|between| between.goes_to(&choice, last));
        self.starts_again(goes, window, cx);
    }

    /// Starts an engine for the chat that waits for one, or for a new one.
    fn starts_again(&mut self, goes: Option<Goes>, window: &mut Window, cx: &mut Context<Self>) {
        let wish = goes.map_or_else(|| self.start.first(), |goes| self.goes_on(goes));
        self.starts_anew(wish, None, window, cx);
    }

    /// Starts once more what did not start, for a person who has changed
    /// the setup file meanwhile. Nothing is picked anew: the model, the
    /// chat and its effort are the ones of the last start.
    fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Setup(_)) {
            return;
        }
        let last = self.start.source.effort();
        let goes = self
            .between
            .as_ref()
            .map(|between| between.goes_again(last));
        self.tried_again = true;
        self.starts_again(goes, window, cx);
    }

    fn setup(
        problem: &Problem,
        start: &Start,
        before: Before,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Screen {
        let setup = cx.new(|cx| {
            let folder = chrome::folder_named(start.folder.as_deref().ok());
            let account = start.account.as_ref();
            SetupNeeded::new(folder, problem, &start.workers, account, before, window, cx)
        });
        cx.subscribe_in(&setup, window, |this, _, Picked(choice), window, cx| {
            this.answer_with(choice.clone(), window, cx);
        })
        .detach();
        cx.subscribe_in(&setup, window, |this, _, TryAgain, window, cx| {
            this.try_again(window, cx);
        })
        .detach();
        cx.subscribe_in(&setup, window, |this, _, GoneTo(other), window, cx| {
            this.goes_back(other, window, cx);
        })
        .detach();
        cx.subscribe(&setup, |this, _, Closed, cx| this.close(cx))
            .detach();
        Self::closes_without_a_chat(window, cx);
        Screen::Setup(setup)
    }

    /// Builds the window of a chat, which writes to the saved chat `open`,
    /// with what was brought along for it, and listens to it.
    fn chat_window(
        &mut self,
        behind: Behind,
        open: Option<ChatId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Screen {
        let chats = Saved {
            library: self.start.library.clone(),
            open,
        };
        let account = self.start.account.clone();
        let brought = Brought {
            waits_in: self.put_by.chats(),
            ..std::mem::take(&mut self.brought)
        };
        let chat =
            cx.new(|cx| ChatWindow::new(behind, account.as_ref(), chats, brought, window, cx));
        cx.subscribe_in(
            &chat,
            window,
            |this, chat, ChatPicked(listed), window, cx| {
                this.open_saved(chat, listed.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &chat,
            window,
            |this, chat, allowed: &ChatAllowed, window, cx| {
                this.go_on_with(chat, allowed.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&chat, window, |this, chat, NewChat, window, cx| {
            this.new_chat(chat, window, cx);
        })
        .detach();
        cx.subscribe_in(
            &chat,
            window,
            |this, chat, KeptPicked(folder), window, cx| {
                this.go_beside(chat, To::Kept(folder.clone()), window, cx);
            },
        )
        .detach();
        cx.subscribe(&chat, |this, chat, StaysHere, cx| this.gives_up(&chat, cx))
            .detach();
        cx.subscribe(&chat, |this, _, Closes, cx| this.stop_all(cx))
            .detach();
        cx.subscribe_in(&chat, window, |this, chat, OpenPicked(id), window, cx| {
            this.go_beside(chat, To::Open(id.clone()), window, cx);
        })
        .detach();
        cx.subscribe(&chat, |this, _, Answering(choice), _| {
            this.remember(choice.clone());
        })
        .detach();
        cx.subscribe(&chat, |this, _, Reasoning(effort), _| {
            this.remember_effort(*effort);
        })
        .detach();
        cx.subscribe_in(
            &chat,
            window,
            |this, chat, EngineNeeded(agreed), window, cx| {
                this.take_over(chat, agreed.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &chat,
            window,
            |this, chat, FolderChosen(folder), window, cx| {
                this.go_beside(chat, To::Folder(folder.clone()), window, cx);
            },
        )
        .detach();
        Screen::Chat(chat)
    }

    fn starting(starting: Starting, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        let Starting { source, engine } = starting;
        Self::closes_without_a_chat(window, cx);

        let engine = cx.spawn_in(window, async move |this, cx| {
            let began = engine.opened().await;
            // What the person had written is there before the window is.
            if let Ok(Some(naming)) = this.update(cx, |this, _| this.naming.take()) {
                naming.await;
            }
            let kept = began.as_ref().ok();
            let kept = kept.and_then(|began| began.came.chat.bridge().feed.latest().unsent.here);
            if let Some(kept) = kept {
                Self::bring_back(&this, &kept, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                match began {
                    Ok(began) => this.has_begun(began, window, cx),
                    Err(problem) => {
                        let before = this.before(cx);
                        this.screen = Self::setup(&problem, &this.start, before, window, cx);
                    }
                }
                cx.notify();
            });
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        Screen::Starting {
            what: format::starting(&source, chrome::home().as_deref()).into(),
            since: Instant::now(),
            _engine: engine,
            _clock: clock,
        }
    }

    /// Shows the chat that an engine was started for.
    fn has_begun(&mut self, began: Began, window: &mut Window, cx: &mut Context<Self>) {
        let Began { engines, came } = began;
        self.tried_again = false;
        // The chat that was between two engines is in this one now, and has
        // given up what it went without.
        let between = self.between.take();
        let went_without = between.and_then(|between| between.went_without().effort);
        if went_without.is_some() {
            self.remember_effort(None);
        }
        if let Some(engines) = engines {
            let engines = engines.guarded_by(&self.start.end, &self.start.workers);
            self.engines = Some(engines);
        }
        // The window is closing.
        let Some(all) = self.engines.as_ref().map(|engines| engines.way().watch()) else {
            return;
        };
        if let Some(before) = self.before_this.take() {
            // The list goes on telling how they ended.
            let done = before.borrow().done.clone();
            let chats = came.opened.engine.chats();
            let workers = &self.start.workers;
            workers.spawn(async move { chats.remember(done).await });
        }
        let awaits = Awaits::of(&came);
        self.start.folder = came.folder;
        self.folder = chrome::folder_named(self.start.folder.as_deref().ok());
        let (running, tools) = (came.opened.running.clone(), came.opened.tools.clone());
        let behind = behind(
            &came.chat,
            came.opened,
            all,
            running,
            tools,
            awaits,
            Seen::default(),
        );
        let saved = came.chat.saved_as().cloned();
        self.screen = self.chat_window(behind, saved, window, cx);
    }

    /// The window while the engine starts. It is laid out like the window
    /// that explains a missing setup: the two are what there is to see
    /// before a chat.
    fn starting_screen(
        &self,
        what: &SharedString,
        elapsed: Duration,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        v_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(
                chrome::title_bar(self.folder.clone(), palette)
                    .on_close_window(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(space::S7)
                    .py(space::S7)
                    .gap(space::S5)
                    .child(wordmark(
                        size::WORDMARK_SQUARE_LARGE,
                        palette.brand,
                        palette.text,
                    ))
                    .child(
                        h_flex()
                            .gap(space::S3)
                            .child(Spinner::new().small().color(palette.brand))
                            .child(div().typeset(Type::HEADING).child("Loading the model")),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(space::S3)
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(div().min_w_0().truncate().child(what.clone()))
                            .child("·")
                            .child(div().flex_none().child(format::clock(elapsed))),
                    )
                    .children(format::slow_start_note(elapsed).map(|note| {
                        div()
                            .max_w(px(560.0))
                            .typeset(Type::BODY)
                            .text_color(palette.mute)
                            .child(note)
                    })),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen: AnyElement = match &self.screen {
            Screen::Starting { what, since, .. } => self
                .starting_screen(what, since.elapsed(), theme::palette(cx), cx)
                .into_any_element(),
            Screen::Chat(chat) => chat.clone().into_any_element(),
            Screen::Setup(setup) => setup.clone().into_any_element(),
        };
        div().size_full().child(screen)
    }
}
