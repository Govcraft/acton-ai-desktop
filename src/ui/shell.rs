//! The window's root: what is shown before, and in place of, the chat.
//!
//! The window opens at once. While the engine starts it says so, with a
//! running time, and then becomes the chat. If no model can be started it
//! becomes the explanation of why.

use std::time::{Duration, Instant};

use acton_ai::attention::Standing;
use acton_ai::input::SavedUnsent;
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
use super::setup::{Before, TryAgain};
use super::window::{
    Answering, Behind, Brought, ChatAllowed, ChatPicked, Chats, EngineNeeded, FolderChosen,
    NewChat, Reasoning,
};
use super::wordmark::wordmark;
use super::{ChatWindow, SetupNeeded, calling, chrome, format};
use crate::account::{AccountBridge, AccountIntent, Choice, Effort};
use crate::between::{Agreed, Between, Goes};
use crate::engine::{self, Carried, Next, Opened, Opening, Shutdown, Source, Starting};
use crate::library::{LibraryBridge, LibraryIntent, Listed, NotOpened, Reopened};
use crate::program_end::ProgramEnd;
use crate::setup::Problem;
use crate::spent::Keeper;
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::Folder;
use crate::trust::started::StartedIn;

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

/// The root view of the app's window.
pub struct Shell {
    folder: SharedString,
    /// What the next engine is started with.
    start: Start,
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
    /// Whether a saved chat the person picked is being taken and read.
    /// Another pick waits for that one.
    picking: bool,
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
            let _ = this.update(cx, |this, cx| this.close(cx));
        })
        .detach();
        let screen = Self::opening(opening, &start, Before::default(), window, cx);
        Self {
            folder: chrome::folder_named(start.folder.as_deref().ok()),
            start,
            between: None,
            brought: Brought::default(),
            put_by: PutBy::default(),
            naming: None,
            picking: false,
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

    /// Closes the window for a program that has to end, the way its close
    /// button does.
    fn close(&self, cx: &mut Context<Self>) {
        match &self.screen {
            Screen::Chat(chat) => chat.update(cx, ChatWindow::close),
            Screen::Starting { .. } | Screen::Setup(_) => cx.quit(),
        }
    }

    fn show(&mut self, opening: Opening, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = Self::opening(opening, &self.start, self.before(), window, cx);
        cx.notify();
    }

    /// What the window that explains a failed start says of what came
    /// before it: whether a chat waits for an engine, and whether this was
    /// one more try.
    fn before(&self) -> Before {
        Before {
            keeps_chat: self.between.as_ref().is_some_and(Between::has_a_chat),
            tried_again: self.tried_again,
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
    /// person picked: the engine that runs is stopped and another is
    /// started with it. The window says it is loading in between. What the
    /// person agreed to give up for the model goes once that has started.
    fn take_over(
        &mut self,
        chat: &Entity<ChatWindow>,
        agreed: Agreed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shutdown) = chat.update(cx, |chat, cx| chat.take_shutdown(cx)) else {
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
        let between = self
            .between
            .insert(Between::new(shutdown.carried(), Some(agreed)));
        let Goes { chat, effort } = between.goes_to(&choice, effort);
        let opening = engine::reopen_carrying(
            shutdown,
            self.start.source.clone().reasoning(effort),
            self.start.folder.clone(),
            chat,
        );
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
        let Unsaid {
            text,
            dropped,
            mentions,
            pictures,
            folder: before,
            ..
        } = Unsaid::from(&kept.unsent);
        let looking = (before.is_some() && before != folder).then(|| {
            let text = text.clone();
            cx.background_spawn(async move { taken(&text, &mentions, before.as_deref()) })
        });
        let taken = match looking {
            Some(looking) => Some(looking.await),
            None => None,
        };
        let back = put_by::back(kept);
        let _ = this.update(cx, |this, _| {
            let brought = &mut this.brought;
            brought.draft = text;
            brought.dropped = dropped;
            brought.pictures = pictures;
            brought.back = Some(back);
            if let Some(taken) = taken {
                brought.takes(taken);
            }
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
            stays: true,
            ..Brought::default()
        }
    }

    /// Starts over in the folder the person picked, which the window has
    /// looked at, or without tools where they go back to none: the engine
    /// that runs is stopped and another is started with its tools in that
    /// folder. The window says it is loading in between, as it did the
    /// first time.
    fn start_in(
        &mut self,
        chat: &Entity<ChatWindow>,
        folder: Folder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shutdown) = chat.update(cx, |chat, cx| chat.take_shutdown(cx)) else {
            return;
        };
        self.leave_for(&None, folder, chat, cx);
        let opening = engine::reopen(
            shutdown,
            self.start.source.clone(),
            self.start.folder.clone(),
            Some(&self.start.library.shelf),
        );
        self.show(opening, window, cx);
    }

    /// Starts a chat with nothing in it: the engine that runs is stopped
    /// and another is started, whose chat is a new one. The chat that was
    /// open stays among the saved ones.
    fn new_chat(&mut self, chat: &Entity<ChatWindow>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shutdown) = chat.update(cx, |chat, cx| chat.take_shutdown(cx)) else {
            return;
        };
        self.leave_for(&None, self.start.folder.clone(), chat, cx);
        let opening = engine::reopen(
            shutdown,
            self.start.source.clone(),
            self.start.folder.clone(),
            Some(&self.start.library.shelf),
        );
        self.show(opening, window, cx);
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
        if self.picking {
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

    /// Goes on with a saved chat: the engine that runs is stopped and
    /// another is started that has the chat, as it does for a model the
    /// engine was not started with. The next engine has its tools in the
    /// folder the chat was started in, where that can be used.
    fn go_on_with(
        &mut self,
        chat: &Entity<ChatWindow>,
        ChatAllowed { reopened, folder }: ChatAllowed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The engine was taken meanwhile, for another model or folder.
        let Some(shutdown) = chat.update(cx, |chat, cx| chat.take_shutdown(cx)) else {
            self.let_go(&reopened);
            return;
        };
        let from = self.start.folder.clone();
        // It was looked at when the chat was read, and after a question.
        let to = folder.map_or_else(|| from.clone(), Ok);
        let moves = to != from;
        self.leave_for(&Some(reopened.chat.id().clone()), to, chat, cx);
        self.brought.from = moves.then_some(from);
        let carried = Carried::from(reopened);
        self.between = Some(Between::new(carried.clone(), None));
        let opening = engine::reopen_carrying(
            shutdown,
            self.start.source.clone(),
            self.start.folder.clone(),
            carried,
        );
        self.show(opening, window, cx);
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
        let effort = goes.as_ref().map_or(last, |goes| goes.effort);
        let opening = engine::begin_carrying(
            self.start.source.clone().reasoning(effort),
            self.start.folder.clone(),
            &self.start.workers,
            goes.map(|goes| goes.chat),
            Some(&self.start.library.shelf),
            Some(&self.start.spent),
        );
        self.show(opening, window, cx);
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
        let effort = goes.as_ref().map_or(last, |goes| goes.effort);
        let opening = engine::begin_carrying(
            self.start.source.clone().reasoning(effort),
            self.start.folder.clone(),
            &self.start.workers,
            goes.map(|goes| goes.chat),
            Some(&self.start.library.shelf),
            Some(&self.start.spent),
        );
        self.tried_again = true;
        self.show(opening, window, cx);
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
        Screen::Setup(setup)
    }

    fn starting(starting: Starting, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        let Starting {
            source,
            engine,
            workers,
        } = starting;

        // Nothing of the app's own runs yet, so closing ends the app.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });

        let engine = cx.spawn_in(window, async move |this, cx| {
            let mut opened = engine.opened().await;
            // What the person had written is there before the window is.
            if let Ok(Some(naming)) = this.update(cx, |this, _| this.naming.take()) {
                naming.await;
            }
            let kept = opened.as_mut().ok();
            let kept = kept.and_then(|opened| opened.bridge.feed.latest().unsent.here);
            if let Some(kept) = kept {
                Self::bring_back(&this, &kept, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.screen = match opened {
                    Ok(Opened {
                        engine,
                        bridge,
                        tools,
                        running,
                        joins_again,
                        gone,
                        ..
                    }) => {
                        this.tried_again = false;
                        // The chat that was between two engines is in
                        // this one now, and has given up what it went
                        // without.
                        let went_without = this
                            .between
                            .take()
                            .and_then(|between| between.went_without().effort);
                        if went_without.is_some() {
                            this.remember_effort(None);
                        }
                        let chats = Chats {
                            library: this.start.library.clone(),
                            open: engine.chat().cloned(),
                        };
                        let behind = Behind {
                            bridge,
                            settings: engine.settings(),
                            changes: engine.settings_intents(),
                            catalog: engine.catalog(),
                            files: engine.instructions(),
                            answers: engine.instruction_intents(),
                            skills: engine.skills(),
                            calls: engine.calls(),
                            memory: engine.memory(),
                            facts: engine.facts(),
                            evals: engine.evals(),
                            mentions: engine.mentions(),
                            pictures: engine.pictures(),
                            own_instructions: engine.own_instructions(),
                            shutdown: Shutdown::new(engine, workers).guarded_by(&this.start.end),
                            running,
                            tools,
                            joins_again,
                            gone,
                        };
                        let account = this.start.account.clone();
                        let brought = Brought {
                            waits_in: this.put_by.chats(),
                            ..std::mem::take(&mut this.brought)
                        };
                        let chat = cx.new(|cx| {
                            ChatWindow::new(behind, account.as_ref(), chats, brought, window, cx)
                        });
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
                                this.start_in(chat, folder.clone(), window, cx);
                            },
                        )
                        .detach();
                        Screen::Chat(chat)
                    }
                    Err(problem) => Self::setup(&problem, &this.start, this.before(), window, cx),
                };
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

    /// The window while the engine starts. It is laid out like the window
    /// that explains a missing setup: the two are what there is to see
    /// before a chat.
    fn starting_screen(&self, what: &SharedString, elapsed: Duration, palette: Palette) -> Div {
        v_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(
                chrome::title_bar(self.folder.clone(), palette)
                    .on_close_window(|_, _, cx| cx.quit()),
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
                .starting_screen(what, since.elapsed(), theme::palette(cx))
                .into_any_element(),
            Screen::Chat(chat) => chat.clone().into_any_element(),
            Screen::Setup(setup) => setup.clone().into_any_element(),
        };
        div().size_full().child(screen)
    }
}
