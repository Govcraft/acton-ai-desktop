//! The chat window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use acton_ai::again::follow::Batch;
use acton_ai::agents::{ChosenAgent, FoundAgent};
use acton_ai::agreements::{Answer as FileAnswer, FileShown};
use acton_ai::attention::Standing as Stood;
use acton_ai::config::conversation::NotChosen;
use acton_ai::input::{self, PlanWords, Recall, chats_searched, sent_list};
use acton_ai::instructions::{InstructionsView, LeftOutNews};
use acton_ai::mention::{FilesFound, Pick, Put, ReadPaste};
use acton_ai::messages::Image;
use acton_ai::pictures::{Feed, Pictures};
use acton_ai::prelude::{Remedy, skill_tool_names};
use acton_ai::providers::ProviderLocation;
use acton_ai::record::HistoryRoom;
use acton_ai::session::choices::ChatSettings;
use acton_ai::session::note::{AnsweredBy, Dollars, Sent};
use acton_ai::session::row::Question;
use acton_ai::session::view::Leaving;
use acton_ai::shell;
use acton_ai::tools::present_plan;
use acton_ai::types::{ConversationId, ProposalId, TurnId};
use acton_reactive::prelude::runtime::sync::watch;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Enter, IndentInline, InputEvent, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp, Paste,
    Textarea, TextareaState,
};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::{
    Disableable as _, IconName, Selectable as _, Sizable as _, TitleBar, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, DragMoveEvent, ElementId, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable as _, KeyBinding, PathPromptOptions, Pixels, PlatformInput, ScrollHandle,
    SharedString, StyleRefinement, Subscription, Task, Window, actions, div, point, px,
};

use super::account::{AccountPanel, Lists};
use super::agents::choosing::{self, Choosing, NextAgent};
use super::agents::{self, AgentsPage, Unsaved};
use super::back::{self, GoesBack, Returns};
use super::calling;
use super::calls::{CallKey, Tooling};
use super::chat_lines::{self, Stop};
use super::check::{self, CheckPage};
use super::code;
use super::copied::{self, Beside, Looked, Unsent};
use super::drops::{self, Pasted};
use super::escape::Layer;
use super::facts::FactsPanel;
use super::found::{self, Finding, Found};
use super::going::{self, Going, NextModel, Picked, Yes};
use super::in_the_way;
use super::kept::{self, KeptPage};
use super::leaving::{self, Other, Stakes};
use super::more::More;
use super::named::{self, Taken};
use super::others;
use super::picker::{self, Shown};
use super::pictures::Hanging;
use super::plan;
use super::press::{Press, Presses};
use super::projects::{self, ProjectsPage};
use super::put_by::{KeepWords, OfTheKept, Unsaid, WrittenIn};
use super::queued::{self, Waits, WaitsFor};
use super::reason::{self, About, Asked, Reason, Written};
use super::remedy::{self, Fix};
use super::remembered;
use super::reveal::Reveal;
use super::searching::{self, Searching};
use super::sections::{self, Begun, InView, Query, Section};
use super::shell::Awaits;
use super::skills::{Skills, Then};
use super::to_answer::{OnScreen, ToAnswer};
use super::turns::{self, Turn};
use super::wordmark::wordmark;
use super::{
    alone, chrome, format, guidance, help, mentions, moved, own_command, page, scrolls, sent,
    settings, sidebar, transcript,
};
use crate::account::{AccountBridge, AccountIntent, AccountIntents, AccountView, Choice, Effort};
use crate::between::Agreed;
use crate::bridge::{Bridge, Intents};
use crate::calling::{Bridge as CallsBridge, Calls};
use crate::caps::Caps;
use crate::catalog::{self, Again, Catalog, Stands as Joins, Typed, Wanted};
use crate::chat::state::{Answers, OPENS_AFTER};
use crate::chat::{
    Answer, ApprovalId, Back, Came, ChatView, Checking, EntryId, GoOnWith, Intent, NotTaken, Queue,
    Returned, Stands as Checked, Step, TakesOver, ToolCall, Verdict, WasSent, Went, Which,
};
use crate::engine::{self, Engine, Next, Opened};
use crate::engines::{EnginesNow, Loses, Questions};
use crate::evals::desk::EvalsBridge;
use crate::evals::state::Whole;
use crate::instructions::{
    Feed as FilesFeed, Intent as FilesIntent, Intents as FilesIntents, Off as FilesOff,
};
use crate::library::{
    ChatId, Held, LibraryBridge, LibraryIntent, LibraryIntents, LibraryView, Listed, NotOpened,
    Reopened,
};
use crate::memory::MemoryView;
use crate::memory::desk::FactsBridge;
use crate::mention;
use crate::models::{self, Leaves, Line, Menu, Offer, Origin, Place, Running, Standing};
use crate::moving::{self, Move, Moves, Own};
use crate::open_chats::{AtStake, Chat, OpenId, OpenNow, Runs, Seen, Stands};
use crate::opening;
use crate::own_model::Comes;
use crate::plan_first::{self, Guard};
use crate::records::News;
use crate::settings::{
    Entry, Feed as SettingsFeed, ForEyes, Intent as SettingsIntent, Intents as SettingsIntents,
    Keep, Offer as SettingOffer, Price, SettingsView, Standing as ChangeStanding,
    Takes as SettingTakes, offer,
};
use crate::setup::Problem;
use crate::skills::{self, SkillsView};
use crate::theme::{self, Palette, Type, Typeset as _, size, space};
use crate::trust::started::StartedIn;
use crate::trust::{Folder, Tools};
use crate::typed;

actions!(
    chat,
    [
        /// Stop the turn in flight.
        StopTurn,
        /// Open the page that says what a person can do, or close it.
        ToggleHelp,
        /// Go to the field that finds a saved chat.
        FindChat,
        /// Find a message that was sent earlier, or the one before it.
        FindMessage,
        /// Go to the question that waits for the person, or back to the
        /// message box.
        GoToQuestion,
        /// Start a chat with nothing in it.
        StartChat,
        /// Open the settings, or go back to the chat.
        ToggleSettings,
        /// Open the list of models, or close it.
        ToggleModels,
        /// Go a page up in what there is to read.
        PageUp,
        /// Go a page down in it.
        PageDown
    ]
);

/// How long a model may take to join again before the window says that it
/// does. Most are there sooner, and a line that comes and goes is noise.
const SAID_AFTER: Duration = Duration::from_secs(1);

/// What the empty message box says.
const ASK: &str = "Message the model";

/// What the empty message box says while something runs.
const ASK_NEXT: &str = "Type the next message. Enter queues it";

/// What the empty message box says of a chat that `works` or does not.
const fn asks_for(works: bool) -> &'static str {
    if works { ASK_NEXT } else { ASK }
}

/// The key context of the chat window, for its shortcuts.
const KEY_CONTEXT: &str = "Chat";

/// Registers the window's shortcuts. Call once, when the app starts.
pub fn init(cx: &mut App) {
    code::install(cx);
    chat_lines::install(cx);
    cx.bind_keys([
        KeyBinding::new("escape", StopTurn, Some(KEY_CONTEXT)),
        KeyBinding::new("f1", ToggleHelp, Some(KEY_CONTEXT)),
        KeyBinding::new("f3", FindChat, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-r", FindMessage, Some(KEY_CONTEXT)),
        KeyBinding::new("f6", GoToQuestion, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-n", StartChat, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-,", ToggleSettings, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-m", ToggleModels, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
    ]);
}

/// The question about a project's `AGENTS.md`. A question about another file,
/// or about a changed one, is made anew.
pub(super) struct FileAsked {
    pub(super) shown: FileShown,
    /// Since when it stands. One that has only just appeared takes no answer
    /// yet.
    pub(super) since: Instant,
    /// Its first answer.
    pub(super) focus: FocusHandle,
    /// How far its text was read.
    pub(super) read: ScrollHandle,
}

/// What the window shows beside the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Front {
    /// The chat.
    Chat,
    /// The settings.
    Settings,
    /// What a person can do.
    Help,
    /// What the model was sent.
    Sent,
    /// An answer, and what a right one must have.
    Check,
    /// The questions the project keeps.
    Kept,
    /// Who a chat can run as.
    Agents,
    /// What the person works on.
    Projects,
}

impl Front {
    /// Where the way to `page` leads from here: there, or back to the chat
    /// when it is open.
    fn toggled(self, page: Self) -> Self {
        if self == page { Self::Chat } else { page }
    }
}

/// The person picked a folder for the model's tools to work in, or goes
/// back to where there was none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderChosen(pub Folder);

impl EventEmitter<FolderChosen> for ChatWindow {}

/// The person picked what answers, and the engine that runs has it: the
/// chat's session was told, and this is for whoever remembers the pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answering(pub Choice);

impl EventEmitter<Answering> for ChatWindow {}

/// The person picked a model the engine that runs was not started with.
/// It takes an engine that has it, and the chat goes on behind that one,
/// without what the person agreed to give up for the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineNeeded(pub Agreed);

impl EventEmitter<EngineNeeded> for ChatWindow {}

/// The person picked how much the model reasons. The chat's session was
/// told, and this is for whoever remembers the pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reasoning(pub Effort);

impl EventEmitter<Reasoning> for ChatWindow {}

/// The person picked a saved chat to go on with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatPicked(pub Listed);

impl EventEmitter<ChatPicked> for ChatWindow {}

/// The person picked a chat that works in the engine that runs, and that
/// the list of saved ones does not have yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPicked(pub OpenId);

impl EventEmitter<OpenPicked> for ChatWindow {}

/// A saved chat may be gone on with: there was nothing to ask, or the
/// person said yes. The chat has been read and is held open for this window.
#[derive(Clone, Debug)]
pub struct ChatAllowed {
    /// The chat.
    pub reopened: Reopened,
    /// The other folder it goes on in, where it was started. `None` when
    /// the window stays in the folder it is in.
    pub folder: Option<PathBuf>,
}

impl EventEmitter<ChatAllowed> for ChatWindow {}

/// The person asked for a chat with nothing in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewChat;

impl EventEmitter<NewChat> for ChatWindow {}

/// The person wants to see the kept questions of another folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptPicked(pub Folder);

impl EventEmitter<KeptPicked> for ChatWindow {}

/// The person does not wait for the chat that is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaysHere;

impl EventEmitter<StaysHere> for ChatWindow {}

/// The window closes, and everything behind it is to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closes;

impl EventEmitter<Closes> for ChatWindow {}

/// What the list calls a chat that is open, which it may not have yet.
pub(super) fn name_of(chat: &Chat, listed: Option<&Listed>) -> String {
    listed.map_or_else(
        || {
            let turns = turns::turns(&chat.bridge().feed.latest());
            format::chat_title(turns::opening(&turns).as_deref())
        },
        format::chat_name,
    )
}

/// The folder an engine is in, as a person writes it.
fn folder_name(folder: &Folder) -> String {
    in_the_way::folder(folder, chrome::home().as_deref())
}

/// A way to a page with kept questions.
fn kept_button(
    id: impl Into<ElementId>,
    says: SharedString,
    tip: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .accessibility_label(says.clone())
        .tooltip(tip)
        .ghost()
        .small()
        .min_w_0()
        .max_w_full()
        .child(
            h_flex()
                .min_w_0()
                .child(div().min_w_0().truncate().child(says)),
        )
}

/// What can go back to an earlier message in the chat a view is of.
const fn goes_back(view: &ChatView) -> GoesBack {
    GoesBack {
        chat: view.saved,
        files: view.goes_back,
    }
}

/// The running engine a chat window is built on.
#[derive(Debug)]
pub struct Behind {
    /// The window's connection to the session.
    pub bridge: Bridge,
    /// The engine the chat is in.
    pub opened: Arc<Opened>,
    /// All engines that run, as they are published.
    pub engines: watch::Receiver<EnginesNow>,
    /// What the engine can answer with.
    pub running: Running,
    /// The model that was picked and that this engine has to take in once
    /// more.
    pub joins_again: Option<Wanted>,
    /// The chat's own model, by the engine's name for it, when the setup
    /// does not have it any more.
    pub gone: Option<String>,
    /// The tools the model has.
    pub tools: Tools,
    /// What the engine holds, as its settings actor publishes it.
    pub settings: SettingsFeed,
    /// Where the window says what the person does on the settings page.
    pub changes: SettingsIntents,
    /// Every model the setup's providers have, and the way to have one
    /// more of them answer.
    pub catalog: catalog::Bridge,
    /// The agents there are, and the way to change them.
    pub agents: crate::agents::Bridge,
    /// The projects there are, and the way to change them. `None` where
    /// nobody has a home folder to keep them in.
    pub projects: Option<crate::projects::Bridge>,
    /// What agents do in them, and the way to give them work.
    pub tasks: Option<crate::tasks::Bridge>,
    /// The `AGENTS.md` files, as the instructions actor publishes them.
    pub files: FilesFeed,
    /// Where the window says what the person answers about them.
    pub answers: FilesIntents,
    /// The skills there are, and the way to answer about a project's.
    pub skills: skills::Bridge,
    /// How the chat stands and what the person is to be told, and where
    /// the window says whether they are at it.
    pub calls: CallsBridge,
    /// The project's memory, as this chat was given it.
    pub memory: MemoryView,
    /// The window's ends of the project's facts, where it has any.
    pub facts: Option<FactsBridge>,
    /// The window's ends of the project's kept questions, where they can be
    /// asked.
    pub evals: Option<EvalsBridge>,
    /// The window's ends of the project's files, where the model has any.
    pub mentions: Option<mention::Bridge>,
    /// The pictures that the answers show.
    pub pictures: Feed,
    /// What the person's setup has the model told with every message.
    pub own_instructions: Option<Arc<str>>,
    /// Which opening of a chat this is.
    pub id: OpenId,
    /// What the person has seen of what the chat gave back to them.
    pub seen: Seen,
}

/// The saved chats, as a chat window is given them.
#[derive(Clone, Debug)]
pub struct Chats {
    /// The window's ends of the saved chats.
    pub library: LibraryBridge,
    /// The saved chat the window's engine writes to, if its chat is one.
    pub open: Option<ChatId>,
}

/// What a chat window brings along from the one before it.
#[derive(Clone, Debug, Default)]
pub struct Brought {
    /// What was typed and not sent.
    pub draft: String,
    /// What the person dropped or pasted of the pictures the draft names,
    /// with where it stands in the draft when it stands there as a path.
    pub dropped: Vec<(Option<usize>, ReadPaste)>,
    /// The pictures beside the draft.
    pub pictures: Vec<Unsent>,
    /// What the draft names behind an `@` as it was in another folder.
    pub names: Vec<String>,
    /// Where the window worked before the chat was opened in the folder it
    /// was started in. `None` when the window has not moved for it.
    pub from: Option<Folder>,
    /// What the person sent in this chat until then, the oldest first, also
    /// what is not part of the chat any more. Empty for another chat.
    pub typed: Vec<Arc<str>>,
    /// Where the chat may be sent without a question, if anything was said
    /// in it.
    pub at: Option<Place>,
    /// The other chats in which something waits that was not sent.
    pub(super) waits_in: HashSet<WrittenIn>,
    /// What was typed for a setting and not used.
    pub(super) setting: Option<TypedSetting>,
    /// What was typed of agents and not saved.
    pub(super) agents: Vec<Unsaved>,
    /// What was typed of a project and not saved.
    pub(super) project: Option<projects::Unsaved>,
    /// Whether the window had this very chat before, and knows better than
    /// anybody what is written in it.
    pub(super) stays: bool,
    /// What to say of a draft that was written before the app was closed.
    pub(super) back: Option<OfTheKept>,
}

impl Brought {
    /// Whether the window knows nothing of what is written in the chat.
    pub(super) fn is_nothing(&self) -> bool {
        !self.stays && self.draft.trim().is_empty() && self.pictures.is_empty()
    }

    /// The same with a draft that was taken out of the folder it was
    /// written in.
    pub(super) fn takes(&mut self, taken: Taken) {
        let Taken {
            text,
            dropped,
            mut names,
        } = taken;
        self.draft = text;
        self.dropped = dropped;
        names.append(&mut self.names);
        self.names = names;
    }
}

/// A model that takes over when the answer that is arriving has finished.
struct Waiting {
    /// The engine's name for it.
    provider: String,
    /// What the person knows it as.
    name: String,
    /// What the person agreed to for it.
    yes: Yes,
}

impl From<&TakesOver> for Waiting {
    fn from(next: &TakesOver) -> Self {
        Self {
            provider: next.provider.to_string(),
            name: next.name.to_string(),
            yes: Yes {
                gives_up: next.gives_up,
                goes_to: next.agreed.clone(),
            },
        }
    }
}

/// A model the chat was handed to, until the engine says that it answers.
struct Handed {
    offer: Offer,
    /// What the chat gave up for it. It gets that back if the model does
    /// not take over.
    gave_up: Own,
}

/// A way through the message box and the earlier messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    Up,
    Down,
}

/// What a change of the card about going back means for the list of turns,
/// which are counted from 0.
#[derive(Default)]
struct CardMoved {
    /// The turns that are drawn taller or shorter for it.
    resized: Vec<usize>,
    /// The turn whose card has something new to say.
    shown: Option<usize>,
}

/// A chat the person turned away from, and the engine it is in.
pub(super) struct TurnedFrom {
    pub(super) opened: Arc<Opened>,
    pub(super) id: OpenId,
    /// What they have seen of what it gave back to them.
    pub(super) seen: Seen,
    /// What the engine can answer with by now.
    pub(super) running: Running,
    /// The tools the model has in it.
    pub(super) tools: Tools,
    /// What the chat still waits for.
    pub(super) awaits: Awaits,
    /// What was typed for a setting and not used.
    pub(super) setting: Option<TypedSetting>,
    /// What was typed of agents and not saved.
    pub(super) agents: Vec<Unsaved>,
    /// What was typed of a project and not saved.
    pub(super) project: Option<projects::Unsaved>,
    /// Which chat it is, as what is written in it is kept.
    pub(super) written_in: WrittenIn,
    /// What stands in its message box.
    pub(super) written: Unsaid,
}

/// The chat window.
///
/// It holds what the session last published, grouped into turns, and the
/// state of the two controls it owns itself: where the transcript is
/// scrolled to and what is typed in the input box.
pub struct ChatWindow {
    /// Which opening of a chat this is.
    id: OpenId,
    /// The chats that are open in the engine, as it last published them.
    open_now: OpenNow,
    /// Follows them.
    _open_now: Task<()>,
    intents: Intents,
    /// The engine the chat is in. `None` once it is to stop.
    within: Option<Arc<Opened>>,
    /// All engines that run, each with the folder it is in.
    engines: EnginesNow,
    /// Follows them.
    _engines: Task<()>,
    folder: SharedString,
    /// What the engine can answer with, and what the setup offers.
    running: Running,
    /// What answers the next message, as the session last published it.
    answers: Answers,
    /// Where the setup's caps stand, as the session last
    /// published it.
    caps: Arc<Caps>,
    /// What was spent so far, as the session last published it.
    spend: Option<Dollars>,
    /// The providers whose answers cost money and that have no price, as
    /// the session last published it.
    unpriced: Arc<[String]>,
    /// What may put the last turn right, where it failed.
    remedies: Arc<[Remedy]>,
    /// Whether the last turn failed before anything was sent.
    sent_nothing: bool,
    /// Who answers for now in the place of the model that was picked.
    stand_in: Option<Arc<AnsweredBy>>,
    /// The sign-in as it stands, for the plan's part of the list of models.
    signed: Option<AccountView>,
    /// For telling the sign-in that the person has read about their plan.
    account_intents: Option<AccountIntents>,
    /// Whether the list of models is open.
    listing: bool,
    /// The list of whom the chat can run as.
    whom: Choosing,
    /// What the chat has for itself. See [`ChatView::settings`].
    of_the_chat: ChatSettings,
    /// Where the list of models is scrolled to. It opens at its top.
    models_scroll: ScrollHandle,
    /// The models the setup's providers have besides the ones in it.
    more: More,
    /// What the engine holds, as the settings actor last published it.
    settings: SettingsView,
    /// Where the window says what the person does on the settings page.
    changes: SettingsIntents,
    /// The `AGENTS.md` files, as the instructions actor last published
    /// them.
    files: InstructionsView,
    /// Why this chat uses no such file, where it does not.
    files_off: Option<FilesOff>,
    /// Where the window says what the person answers about them.
    file_answers: FilesIntents,
    /// How the chat stands, and what the person was last to be told.
    calls: Calls,
    /// The project's memory, as this chat was given it.
    memory: MemoryView,
    /// Where the person goes through what is remembered.
    facts: Option<Entity<FactsPanel>>,
    /// The list of files for what is typed behind an `@`. `None` where the
    /// model has no files.
    picks: Option<mentions::Files>,
    /// The pictures in the answers.
    hung: Hanging,
    /// The skills, the list of their names while one is typed, and the
    /// question about one of the project's.
    skills: Skills,
    /// The person's own instructions, as the model has them.
    own_instructions: Option<Arc<str>>,
    /// The question about a project's `AGENTS.md`, while there is one.
    file_asked: Option<FileAsked>,
    /// What the person is writing to go with a no, by the question it
    /// answers.
    reasons: HashMap<Asked, Reason>,
    /// The setting the person is changing, with what they have typed.
    editing: Option<Editing>,
    /// The setting whose choices are open, by its key, where a setting
    /// takes one of a few words.
    choosing: Option<Arc<str>>,
    /// The field for the word of a change the engine holds, while it
    /// holds one.
    wording: Option<Wording>,
    /// Where the settings page is scrolled to. What opens on it is brought
    /// into view.
    reveal: Reveal,
    /// The section of the settings page that is open, and the field a
    /// setting is found by.
    settings_find: SettingsFind,
    /// What stands beside the sidebar: the chat, or a page in its place.
    front: Front,
    /// Where the page in front is scrolled to, for the pages other than the
    /// settings. One of them is in front at a time, and it opens at its top.
    page_scroll: ScrollHandle,
    /// What has the keyboard while the help is open.
    help_focus: FocusHandle,
    /// The first answer of the question the chat waits on.
    answer_focus: FocusHandle,
    /// The first answer of the question whether the chat may be left. Each
    /// such question has its own, so that a key meant for one never answers
    /// the next.
    leave_focus: FocusHandle,
    /// The first answer of the question about a skill.
    skill_focus: FocusHandle,
    /// The answer that keeps a chat somebody thinks of deleting.
    keep_focus: FocusHandle,
    /// Where the keys are in the earlier versions of the chat that is open.
    versions: Stop,
    /// Has the keyboard when the list of models was opened by a key.
    models_focus: FocusHandle,
    /// What has the keyboard while the page of figures is open.
    sent_focus: FocusHandle,
    /// What a turn sent the model: the last one, or the one the person
    /// looks at.
    sent: Option<WasSent>,
    /// How much of the model's room the chat took, as the session last
    /// published it.
    room: Option<HistoryRoom>,
    /// The page that checks an answer.
    check: Entity<CheckPage>,
    /// What has the keyboard while that page is open and nothing is written
    /// on it.
    check_focus: FocusHandle,
    /// The page that asks the project's kept questions.
    kept: Option<Entity<KeptPage>>,
    /// What has the keyboard while that page is open.
    kept_focus: FocusHandle,
    /// The page with the agents.
    agents: Entity<AgentsPage>,
    agents_focus: FocusHandle,
    /// The page with the projects.
    projects: Option<Entity<ProjectsPage>>,
    projects_focus: FocusHandle,
    /// Whether an answer in this chat can be checked.
    checks: bool,
    /// The runs of a turn that are being made, or that ended while the
    /// person looked at something else.
    runs: Option<Arc<Batch>>,
    /// What there is to say about the records of the turns.
    records: Option<News>,
    /// What can go back to an earlier message in this chat.
    goes_back: GoesBack,
    /// The message the person thinks of going back to.
    back: Option<Rc<Back>>,
    /// The files the person marked to go back although somebody else
    /// changed them.
    marked: Vec<PathBuf>,
    /// Whether the chat goes back now, or is being opened again after that.
    going_back: bool,
    /// What came of taking the chat back, until the person has read it or
    /// sends something.
    came: Option<Came>,
    /// How often the chat was opened again, as the turns on screen have it.
    reopened: usize,
    /// Why the chat could not be opened again after it went back.
    not_reopened: Option<Arc<str>>,
    /// What has the keyboard while the settings are open, so that the
    /// window's shortcuts go on working with the message box away.
    settings_focus: FocusHandle,
    /// The model the person picked while an answer was arriving and the
    /// engine could not take it yet. It takes over when the answer has
    /// finished, unless the person takes the pick back first.
    queued: Option<Waiting>,
    /// Whether the session was told to keep what waits for that model.
    pausing: bool,
    /// The model that was picked last, while this engine does not have it,
    /// and since when that is so.
    again: Option<(Again, Instant)>,
    /// What the chat is moving to, from the moment the session is told to
    /// get ready until it is. Nothing is sent in between: what is typed
    /// stays in the box and goes along.
    leaving: Option<Agreed>,
    /// The messages that wait for their turn, as the session last
    /// published them.
    queue: Queue,
    /// See [`ChatView::choosing`].
    picking: bool,
    /// See [`ChatView::not_made`].
    not_made: Option<Arc<NotChosen>>,
    /// Which of the picks that were not taken the window has told of.
    not_taken: usize,
    /// See [`ChatView::guard`].
    guard: Guard,
    /// How often the window has told that the chat could not be held to a
    /// plan first.
    not_held: usize,
    /// The answer under which the person was told what a typed yes does.
    told_of_yes: Option<EntryId>,
    /// The message the person wants back, until the session has taken it
    /// out of the queue or has sent it.
    awaited: Option<EntryId>,
    /// Where the person is among the messages they sent earlier.
    recall: Recall,
    /// What the person sent in this chat before this window had it, and
    /// how many of its turns are among that.
    typed: (Vec<Arc<str>>, usize),
    /// What was being written when a message that was found took its place,
    /// each with how many messages had been sent by then.
    aside: Vec<(usize, Arc<str>)>,
    /// The search for an earlier message, while the person is in one.
    searching: Option<Searching>,
    /// The chats whose earlier versions the person wants to see.
    unfolded: HashSet<ChatId>,
    /// The field that finds a saved chat, and where the person is in what
    /// it finds.
    finding: Finding,
    /// Why a model that waited did not take over, until the person has
    /// read it or does something else about the model.
    missed: Option<String>,
    /// Why the message that was put back in the box did not go, or what was
    /// pasted can't.
    not_sent: Option<String>,
    /// What there is to say about words that were kept, until the person has
    /// read it.
    of_the_kept: Option<OfTheKept>,
    /// Why what is written here is not kept, as far as this window was told.
    not_kept: Option<Arc<str>>,
    /// Has what is written here kept.
    keep: KeepWords,
    /// The other chats of which the engine has kept something.
    kept_of: Arc<[ConversationId]>,
    /// The pictures beside the message box.
    beside: Beside,
    /// How many of the messages the chat gave back are in the box, or were.
    given_back: usize,
    /// The other chats that work in the same folder, and which of them the
    /// person was told of here.
    work_beside: others::WorkBeside,
    /// The tools the model has.
    tools: Tools,
    /// Where a tool call runs, as the question about one says it.
    place: SharedString,
    /// The tool calls the person opened.
    opened: HashSet<CallKey>,
    /// The tool calls the person asked to see all of, however long.
    whole: HashSet<CallKey>,
    /// Where the person signs in with ChatGPT.
    account: Option<Entity<AccountPanel>>,
    /// The model the person picked, while the window asks whether the chat
    /// may go on with it, for all that this means.
    asking: Option<Going>,
    /// Where the window says what the person does about the saved chats.
    library: LibraryIntents,
    /// The saved chats, as the library last published them.
    saved: LibraryView,
    /// The saved chat this window has open, if its chat is one.
    open_chat: Option<ChatId>,
    /// The chat the person asked to delete, until they say yes or no.
    confirming: Option<ChatId>,
    /// Why a chat was not opened, until the person has read it.
    chat_note: Option<SharedString>,
    /// The chat the person is giving a title, with what they have typed.
    renaming: Option<Renaming>,
    /// The saved chat the person picked, read and held open, while the
    /// window asks whether this one may be left for it, or whether it may
    /// be sent where the model that answers runs.
    opening: Option<Opening>,
    /// Whether the window asks if the app may be closed.
    closing: bool,
    /// The folder an engine starts in for the chat that is on its way here.
    starts_in: Option<Folder>,
    /// What leaving this chat now would cut short, as the engine says.
    cut_short: Option<Leaving>,
    /// Where the saved chat that is opened next may be sent without a
    /// question.
    opens_at: Option<Place>,
    /// Where the window worked before it went to the folder this chat was
    /// started in, until the person has read that it did.
    from: Option<Folder>,
    /// What came along in the message box that names files of the folder
    /// before this one.
    names: Vec<String>,
    /// The other chats in which something waits that was not sent.
    waits_in: HashSet<WrittenIn>,
    /// What was typed for a setting in the window before this one, until
    /// its field is open again.
    setting_before: Option<TypedSetting>,
    /// Whether a saved chat is being read to go on with.
    fetching: bool,
    /// The model the person picked a moment ago, until the engine says
    /// that it answers. Either may get the next message until then.
    handed: Option<Handed>,
    turns: Rc<[Turn]>,
    /// The questions that belong to none of them.
    alone: Arc<[ToolCall]>,
    scroller: Entity<MessageScrollerState>,
    composer: Entity<TextareaState>,
    _feed: Task<()>,
    _settings: Task<()>,
    _files: Task<()>,
    _skills: Task<()>,
    _calls: Task<()>,
    _signed: Option<Task<()>>,
    _saved: Task<()>,
    _composer_events: Subscription,
    _composer_moves: Subscription,
    _finding: Option<Task<()>>,
    _hanging: Task<()>,
    _activation: Subscription,
}

/// A saved chat the person picked and is being asked about.
struct Opening {
    /// The chat as the list has it, for its name.
    listed: Listed,
    /// The chat, read and held open for this window. Letting go of this
    /// lets go of the chat.
    reopened: Held,
    /// What answers it.
    next: Next,
    /// Where its latest question was answered, if its own record says.
    last: Option<Sent>,
    /// Where all of it would be sent and by which model, as the question
    /// says. `None` when it would reach nobody new.
    leaves: Option<Leaves>,
    /// Where it was started, seen from here.
    started: StartedIn,
    /// Whether the person was told that this folder can't be used. It may
    /// be back since.
    was_lost: bool,
}

/// A setting that is being given a new value.
struct Editing {
    /// The setting, by the key the page shows it under.
    key: Arc<str>,
    fields: settings::Fields,
    /// What the fields held when they opened.
    had: String,
    _events: Vec<Subscription>,
}

/// What is typed for a setting and not used yet, for the window after this
/// one.
#[derive(Clone, Debug)]
pub(super) struct TypedSetting {
    key: Arc<str>,
    /// The value, or the first of the two amounts.
    first: String,
    /// The second amount.
    second: Option<String>,
}

/// Which section of the settings page is open, and what is typed to find a
/// setting. Both stay while the page is closed, until the window closes.
struct SettingsFind {
    input: Entity<InputState>,
    /// The section the person picked. `None` for the first.
    section: Option<Section>,
    _events: Subscription,
}

impl SettingsFind {
    /// What is looked for, while something is typed.
    fn query(&self, cx: &App) -> Option<Query> {
        Query::new(&self.input.read(cx).value())
    }

    /// Whether what the person types goes into the field.
    fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }
}

/// The field for the word of a change the engine holds. It starts empty
/// and the app never writes to it.
struct Wording {
    input: Entity<InputState>,
    _events: Subscription,
}

/// A chat that is being given a title.
struct Renaming {
    chat: ChatId,
    input: Entity<InputState>,
    _events: Subscription,
}

impl ChatWindow {
    /// Builds the window on its end of the bridge.
    pub fn new(
        behind: Behind,
        account: Option<&AccountBridge>,
        chats: Chats,
        brought: Brought,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Behind {
            bridge: Bridge { intents, mut feed },
            opened,
            engines: mut all,
            running,
            joins_again,
            gone,
            tools,
            settings: mut held,
            changes,
            catalog,
            agents,
            projects,
            tasks,
            files: mut steering,
            answers: file_answers,
            skills:
                skills::Bridge {
                    answers: skill_answers,
                    feed: mut skills,
                },
            calls:
                CallsBridge {
                    here,
                    feed: mut calls,
                },
            memory,
            facts,
            evals,
            mentions,
            pictures: mut hung,
            own_instructions,
            id,
            seen,
        } = behind;
        let engines = all.borrow_and_update().clone();
        let following_the_engines = cx.spawn(async move |this, cx| {
            while all.changed().await.is_ok() {
                let now = all.borrow_and_update().clone();
                let shown = this.update(cx, |this, cx| {
                    this.engines = now;
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let mut chats_now = opened.engine.chats().watch();
        let open_now = chats_now.borrow_and_update().clone();
        // The marks in the list follow the other chats, and what waits until
        // none of them works goes then.
        let following_the_others = cx.spawn_in(window, async move |this, cx| {
            while chats_now.changed().await.is_ok() {
                let now = chats_now.borrow_and_update().clone();
                let shown = this.update_in(cx, |this, window, cx| {
                    this.follow_the_others(now, window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        here.is(calling::presence(window));
        let calls_now = calls.latest();
        // The mark, the title and the notifications follow the caller.
        let listening = cx.spawn_in(window, async move |this, cx| {
            while calls.changed().await {
                let view = calls.latest();
                let shown = this.update_in(cx, |this, window, cx| {
                    this.called(view, window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let settings_focus = cx.focus_handle();
        let facts = facts
            .map(|facts| cx.new(|cx| FactsPanel::new(facts, settings_focus.clone(), window, cx)));
        let files_now = steering.latest();
        let files_off = steering.off();
        // The files follow the actor that reads them.
        let reading = cx.spawn(async move |this, cx| {
            while steering.changed().await {
                let view = steering.latest();
                let shown = this.update(cx, |this, cx| {
                    this.files = view;
                    this.ask_about_the_next_file(cx);
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let skills_now = Skills::new(skills.latest(), skill_answers);
        let following = cx.spawn_in(window, async move |this, cx| {
            while skills.changed().await {
                let view = skills.latest();
                let shown = this.update_in(cx, |this, window, cx| {
                    this.show_skills(view, window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let mut more = More::new(catalog, window, cx);
        let settings_now = held.latest();
        // The settings follow the engine's own keeper, through the actor
        // that listens to it.
        let holding = cx.spawn_in(window, async move |this, cx| {
            while held.changed().await {
                let view = held.latest();
                let shown = this.update_in(cx, |this, window, cx| {
                    // What the engine answers stands under the line it is
                    // about: the box for a word, or a sentence.
                    if let Some(asked) = view.asked.as_ref()
                        && this.settings.asked.as_ref() != Some(asked)
                    {
                        this.reveal.show(&asked.key);
                    }
                    this.settings = view;
                    this.bring_back_a_setting(window, cx);
                    this.close_a_change_that_was_made();
                    this.field_for_a_held_change(window, cx);
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let Chats {
            library:
                LibraryBridge {
                    intents: library,
                    feed: mut saved,
                    ..
                },
            open: open_chat,
        } = chats;
        let saved_now = saved.latest();
        // The list follows the library.
        let listing = cx.spawn(async move |this, cx| {
            while saved.changed().await {
                let view = saved.latest();
                let shown = this.update(cx, |this, cx| {
                    this.saved = view;
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        // Another window of the app may have saved or deleted a chat
        // since, and nothing tells this one. Coming back to the window is
        // when the person looks at the list again.
        let activation = cx.observe_window_activation(window, move |this, window, cx| {
            here.is(calling::presence(window));
            if window.is_window_active() {
                calling::take_back(cx);
                this.library.send(LibraryIntent::Refresh);
                // A file may have been written in an editor meanwhile.
                this.file_answers.send(FilesIntent::Look);
                this.agents.read(cx).look();
                if let Some(projects) = &this.projects {
                    projects.read(cx).look();
                }
            }
        });
        // The window lists every model itself, so the panel only signs in.
        let panel =
            account.map(|account| cx.new(|cx| AccountPanel::new(account, Lists::SignInOnly, cx)));
        let mut signed = account.map(|account| account.feed.clone());
        let signed_now = signed.as_mut().map(crate::account::AccountFeed::latest);
        // The plan's part of the list follows the sign-in.
        let signing = signed.map(|mut signed| {
            cx.spawn(async move |this, cx| {
                while signed.changed().await {
                    let view = signed.latest();
                    let shown = this.update(cx, |this, cx| {
                        this.signed = Some(view);
                        cx.notify();
                    });
                    if shown.is_err() {
                        break;
                    }
                }
            })
        });
        let view = feed.latest();
        let keep = KeepWords::new(!brought.is_nothing());
        let first: Rc<[Turn]> = turns::turns(&view).into();
        let (goes_back, going_back) = (goes_back(&view), view.is_putting_back());
        // A chat they come back to may be at work.
        let works = first.last().is_some_and(Turn::is_live) || going_back;
        let Brought {
            draft,
            dropped,
            pictures,
            names,
            from,
            typed,
            at,
            waits_in,
            setting,
            agents: unsaved,
            project: unsaved_project,
            stays: _,
            back,
        } = brought;
        // What this window had of the chat knows more than what is kept: the
        // drafts too. Without either, the turns say all there is.
        let typed = if typed.is_empty() {
            view.typed_before.to_vec()
        } else {
            typed
        };
        let before = if typed.is_empty() { 0 } else { first.len() };

        let scroller = cx.new(|cx| MessageScrollerState::new(first.len(), cx));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();

        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(asks_for(works))
                .submit_on_enter(true)
        });
        let composer_events = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
                    // The line under the box says when a command is typed,
                    // and an earlier message that is changed is a new one.
                    InputEvent::Change => {
                        this.recall.forget();
                        this.beside.goes_on();
                        // A name that is typed here is meant for here.
                        let text = this.composer.read(cx).value();
                        if !named::names_any(&text, &this.names) {
                            this.names.clear();
                        }
                        this.keep_soon(cx);
                        cx.notify();
                    }
                    // The person went on writing.
                    InputEvent::Focus => this.leave_the_search(cx),
                    _ => {}
                }
            },
        );
        composer.update(cx, |composer, cx| composer.focus(window, cx));
        // Which mention the cursor is in changes with the text and with the
        // cursor alone.
        let composer_moves = cx.observe(&composer, |this, _, cx| this.follow_the_cursor(cx));
        let (picks, finding) = mentions
            .map(|mentions| {
                let mention::Bridge { intents, mut feed } = mentions;
                let finding = cx.spawn_in(window, async move |this, cx| {
                    while feed.changed().await {
                        let Some(found) = feed.latest() else {
                            continue;
                        };
                        let shown = this.update_in(cx, |this, window, cx| {
                            this.show_files(found, window, cx);
                        });
                        if shown.is_err() {
                            break;
                        }
                    }
                });
                (mentions::Files::new(intents), finding)
            })
            .unzip();
        let hanging = cx.spawn_in(window, async move |this, cx| {
            loop {
                let now = hung.latest();
                let shown = this.update(cx, |this, cx| this.hang(now, cx));
                if shown.is_err() || !hung.changed().await {
                    break;
                }
            }
        });
        let again = match (joins_again, gone) {
            (Some(wanted), _) => {
                more.add(wanted.clone());
                Some(Again::new(wanted, at))
            }
            (None, Some(name)) => {
                let answering = running.offers.iter();
                let mut answering =
                    answering.filter(|offer| *offer.provider == *view.answers.provider);
                let instead = answering.next().map(|offer| &offer.place);
                let why = Arc::from(format::NOT_IN_THE_SETUP);
                Some(Again::gone(&name, why, at, instead, first.is_empty()))
            }
            (None, None) => None,
        };
        let again = again.map(|again| (again, Instant::now()));
        // The person had picked a model that was to take over, and has left
        // the chat before it could.
        let queued = view.takes_over.as_ref().map(Waiting::from);
        if queued.is_some() {
            intents.send(Intent::TakeOver { next: None });
        }
        let pausing = queued.is_some() || again.as_ref().is_some_and(|(again, _)| again.holds());
        if pausing {
            // What the person sends is for the model the chat is to have,
            // and that is not there.
            intents.send(Intent::Pause);
        } else if view.queue.is_paused() {
            // The chat came from another engine, and its messages with it.
            intents.send(Intent::GoOn);
        }

        let chat = cx.weak_entity();
        let kept = evals.map(|evals| cx.new(|cx| KeptPage::new(evals, chat, window, cx)));
        if let Some(kept) = &kept {
            // The way to the page says how many there are and how far it is.
            cx.observe(kept, |_, _, cx| cx.notify()).detach();
        }
        let agents_focus = cx.focus_handle();
        let here = match &tools {
            Tools::On { folder, .. } => Some(folder.clone()),
            Tools::Off(_) => None,
        };
        let agents = cx.new(|cx| {
            let project = here.clone();
            AgentsPage::new(agents, project, unsaved, agents_focus.clone(), window, cx)
        });
        cx.observe(&agents, |_, _, cx| cx.notify()).detach();
        let projects_focus = cx.focus_handle();
        let projects = projects.map(|projects| {
            let rest = projects_focus.clone();
            let ends = projects::Ends {
                projects,
                tasks,
                here,
                unsaved: unsaved_project,
                rest,
            };
            cx.new(|cx| ProjectsPage::new(ends, window, cx))
        });
        if let Some(projects) = &projects {
            cx.observe(projects, |_, _, cx| cx.notify()).detach();
        }
        let to_the_kept = kept.is_some().then(|| cx.weak_entity());
        let check = cx.new(|_| CheckPage::new(intents.clone(), to_the_kept));
        let unseen = seen.runs.as_ref().and_then(|turn| {
            let running = &view.check.as_ref()?.running;
            running.of(turn).map(Arc::as_ref)
        });
        let runs = runs_to_say(view.check.as_ref(), unseen, false);
        let mut work_beside = others::WorkBeside::after(seen.beside);
        work_beside.follow(&view.others_at_work, works);
        // The one place the window listens to the actors. Each pass takes the
        // newest conversation, however many changes were published since the
        // last one.
        let feed = cx.spawn_in(window, async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                let shown = this.update_in(cx, |this, window, cx| this.show(&view, window, cx));
                if shown.is_err() {
                    break;
                }
            }
        });

        // Closing the window stops the actors first and quits when they have
        // stopped, so the window stays until then.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.ask_to_close(window, cx))
                .is_err()
        });

        let mut this = Self {
            id,
            open_now,
            _open_now: following_the_others,
            intents,
            within: Some(opened),
            engines,
            _engines: following_the_engines,
            // The folder the window names is the one the tools work in.
            folder: chrome::folder_named(match &tools {
                Tools::On { folder, .. } => Some(folder),
                Tools::Off(_) => None,
            }),
            running,
            answers: view.answers,
            of_the_chat: view.settings,
            caps: view.caps,
            spend: view.spend,
            unpriced: view.unpriced,
            remedies: view.remedies,
            sent_nothing: view.sent_nothing,
            stand_in: view.stand_in,
            signed: signed_now,
            account_intents: account.map(|account| account.intents.clone()),
            listing: false,
            whom: Choosing::new(cx.focus_handle()),
            models_scroll: ScrollHandle::new(),
            more,
            settings: settings_now,
            changes,
            files: files_now,
            files_off,
            file_answers,
            calls: calls_now,
            memory,
            facts,
            picks,
            hung: Hanging::default(),
            skills: skills_now,
            own_instructions,
            file_asked: None,
            reasons: HashMap::new(),
            editing: None,
            choosing: None,
            wording: None,
            reveal: Reveal::default(),
            front: Front::Chat,
            page_scroll: ScrollHandle::new(),
            help_focus: cx.focus_handle(),
            answer_focus: cx.focus_handle(),
            leave_focus: cx.focus_handle(),
            skill_focus: cx.focus_handle(),
            keep_focus: cx.focus_handle(),
            versions: Stop::new(cx),
            models_focus: cx.focus_handle(),
            sent_focus: cx.focus_handle(),
            check,
            check_focus: cx.focus_handle(),
            kept,
            kept_focus: cx.focus_handle(),
            agents,
            agents_focus,
            projects,
            projects_focus,
            checks: view.check.is_some(),
            runs,
            sent: view.sent,
            room: view.room,
            records: view.records,
            goes_back,
            back: view.back.map(Rc::new),
            marked: Vec::new(),
            going_back,
            came: view.came,
            reopened: view.opening,
            not_reopened: None,
            settings_focus,
            queued,
            pausing,
            again,
            leaving: None,
            queue: view.queue,
            picking: view.choosing,
            not_made: view.not_made,
            not_taken: seen.not_taken,
            guard: view.guard,
            not_held: view.not_held,
            told_of_yes: None,
            awaited: None,
            recall: Recall::default(),
            typed: (typed, before),
            aside: Vec::new(),
            searching: None,
            missed: None,
            not_sent: None,
            of_the_kept: back,
            not_kept: None,
            keep,
            kept_of: Arc::clone(&view.unsent.elsewhere),
            beside: Beside::default(),
            given_back: seen.returned,
            work_beside,
            unfolded: HashSet::new(),
            finding: Self::finding(window, cx),
            settings_find: Self::settings_find(window, cx),
            place: format::place(&tools, chrome::home().as_deref()).into(),
            tools,
            opened: HashSet::new(),
            whole: HashSet::new(),
            account: panel,
            asking: None,
            library,
            saved: saved_now,
            open_chat,
            confirming: None,
            chat_note: None,
            renaming: None,
            opening: None,
            closing: false,
            starts_in: None,
            cut_short: view.leaving,
            opens_at: None,
            from,
            names,
            waits_in,
            setting_before: setting,
            fetching: false,
            handed: None,
            turns: first,
            alone: Arc::clone(&view.alone),
            scroller,
            composer,
            _feed: feed,
            _settings: holding,
            _files: reading,
            _skills: following,
            _calls: listening,
            _signed: signing,
            _saved: listing,
            _composer_events: composer_events,
            _composer_moves: composer_moves,
            _finding: finding,
            _hanging: hanging,
            _activation: activation,
        };
        this.name_the_commands();
        this.ask_about_the_next_file(cx);
        this.say_that_it_joins(cx);
        this.write(&draft, window, cx);
        for (at, paste) in dropped {
            this.ask_about(at, paste, window, cx);
        }
        this.put_pictures(pictures, false, window, cx);
        this.hear_of_the_kept(view.unsent.trouble.as_ref());
        this.has_checked(view.check.as_ref(), window, cx);
        this.bring_back_a_setting(window, cx);
        // What came of the chat while the person was elsewhere.
        this.hear_what_was_not_taken(view.not_taken.as_ref(), cx);
        this.get_back(&view.returned, window, cx);
        if this.queued.is_some() {
            // Whoever builds the window listens to it by then.
            cx.defer_in(window, |this, _, cx| this.take_over_if_it_can(cx));
        }
        cx.on_release(|this, cx| {
            this.take_pictures(cx);
            this.hung.clear(cx);
        })
        .detach();
        cx.on_focus_lost(window, |this, window, cx| {
            // A button or a field went away as it was used, and the keyboard
            // with it. What is in front has it back: with nothing in reach
            // of it, no shortcut would work either.
            this.focus_front(window, cx);
        })
        .detach();
        this
    }

    /// Notes since when the window has asked about the file it asks about
    /// now, and draws once more when the question can be answered.
    fn ask_about_the_next_file(&mut self, cx: &mut Context<Self>) {
        let next = self.files.next().map(|file| file.shown.clone());
        if next.as_ref() == self.file_asked.as_ref().map(|asked| &asked.shown) {
            return;
        }
        self.file_asked = next.map(|shown| FileAsked {
            shown,
            since: Instant::now(),
            focus: cx.focus_handle(),
            read: ScrollHandle::new(),
        });
        if self.file_asked.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The person answered about a file. The card and the settings page
    /// show the answer when it is kept.
    pub(super) fn answer_about(
        &mut self,
        shown: FileShown,
        answer: FileAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_answers
            .send(FilesIntent::Answer { shown, answer });
        // The button goes away with the press.
        self.focus_front(window, cx);
        cx.notify();
    }

    /// The person wants another look at a file they left out: the chat
    /// asks about it, so the window goes back there.
    pub(super) fn ask_again_about(
        &mut self,
        shown: FileShown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_answers.send(FilesIntent::AskAgain { shown });
        self.back_to_the_chat(window, cx);
    }

    /// The person decides about a project's `AGENTS.md` later.
    pub(super) fn put_off(
        &mut self,
        shown: FileShown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_answers.send(FilesIntent::Later { shown });
        self.focus_front(window, cx);
        cx.notify();
    }

    /// The person has read which `AGENTS.md` files cannot be used.
    pub(super) fn has_read_about_files(&mut self, news: LeftOutNews, cx: &mut Context<Self>) {
        self.file_answers.send(FilesIntent::Told { news });
        cx.notify();
    }

    /// The question about a project's `AGENTS.md`, while one waits for an
    /// answer.
    fn file_question(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let asked = self.file_asked.as_ref()?;
        let presses = Self::presses(cx);
        guidance::card(
            &self.files,
            asked,
            chrome::home().as_deref(),
            &presses,
            palette,
        )
    }

    /// Draws once more when the model that joins again has taken long
    /// enough to say so.
    fn say_that_it_joins(&self, cx: &Context<Self>) {
        if self.kept_for().is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The model that was picked last, while what the person sends is kept
    /// back for it.
    fn kept_for(&self) -> Option<&Again> {
        self.again
            .as_ref()
            .map(|(again, _)| again)
            .filter(|again| again.holds())
    }

    /// Where the chat may be sent without a question: where it was let
    /// through for, or else where the model runs that answers.
    pub(super) fn stands_at(&self) -> Option<Place> {
        if let Some(again) = self.kept_for() {
            return again.at().cloned();
        }
        self.handed.as_ref().map_or_else(
            || self.menu().answering().map(|line| line.offer.place.clone()),
            |handed| Some(handed.offer.place.clone()),
        )
    }

    /// The same of the saved chat that is opened next.
    pub(super) fn opens_at(&self) -> Option<Place> {
        self.opens_at.clone()
    }

    /// The engine the chat is in. `None` once that is to stop.
    pub(super) fn engine(&self) -> Option<&Engine> {
        self.within.as_ref().map(|opened| &opened.engine)
    }

    /// Which opening of a chat this window shows.
    pub(super) const fn id(&self) -> &OpenId {
        &self.id
    }

    /// The person picked the chat they are in, or stays in it.
    pub(super) fn is_there_already(&mut self, cx: &mut Context<Self>) {
        self.fetching = false;
        self.starts_in = None;
        cx.notify();
    }

    /// Another chat is on its way here. `starts` is the folder an engine is
    /// started in for it, which takes a while.
    pub(super) fn is_leaving_for(&mut self, starts: Option<&Folder>, cx: &mut Context<Self>) {
        self.fetching = true;
        self.starts_in = starts.cloned();
        cx.notify();
    }

    /// The engine for the chat the person picked did not start, in a folder
    /// that had none.
    pub(super) fn did_not_start(
        &mut self,
        why: &Problem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.does_not_leave(in_the_way::not_started(why), window, cx);
    }

    /// The chat the person picked needs another engine in its folder than
    /// the one that runs there, and something in that one would be lost.
    /// Where it is not known what, that went to work just then.
    pub(super) fn is_in_the_way(
        &mut self,
        lost: Option<(&Folder, &Loses)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let says = lost.map_or_else(
            || in_the_way::AT_WORK.to_owned(),
            |(folder, loses)| {
                let chats = loses.chats.iter();
                let mut chats: Vec<_> = chats
                    .map(|(chat, at)| (self.name_of(chat), at.clone()))
                    .collect();
                let is_here = self
                    .engine()
                    .and_then(|engine| self.engines.with(engine.id()))
                    .is_some_and(|(here, _)| here == folder);
                // This chat keeps its runs to itself while it is open.
                let runs = self.runs.as_deref().filter(|_| is_here).map(Runs::of);
                if let Some(runs) = runs {
                    let id = &self.id;
                    if !loses.chats.iter().any(|(chat, _)| chat.id() == id) {
                        let at = AtStake {
                            runs: Some(runs),
                            ..AtStake::default()
                        };
                        chats.push((self.title(), at));
                    }
                }
                in_the_way::said(&folder_name(folder), &chats, loses.questions)
            },
        );
        self.does_not_leave(says, window, cx);
    }

    /// Whether turns of this chat are run again, or have been and were not
    /// looked at.
    pub(super) const fn has_runs(&self) -> bool {
        self.runs.is_some()
    }

    /// No other chat comes after all, and why.
    fn does_not_leave(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.fetching = false;
        self.starts_in = None;
        self.joined(window, cx);
        self.chat_note = Some(why.into());
        cx.notify();
    }

    /// Turns to the page with the project's kept questions.
    pub(super) fn show_the_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(Front::Kept, window, cx);
    }

    /// Another chat of this folder went to work before the engine could be
    /// replaced for the model the person picked. The model waits for that,
    /// as it would have.
    pub(super) fn waits_after_all(&mut self, agreed: Agreed, cx: &mut Context<Self>) {
        let menu = self.menu();
        let mut lines = menu.lines.iter();
        let line = lines.find(|line| line.offer.choice() == agreed.choice);
        self.queued = line.map(|line| Waiting {
            provider: line.offer.provider.clone(),
            name: line.offer.name.clone(),
            yes: Yes {
                gives_up: agreed.gives_up,
                goes_to: None,
            },
        });
        // What waits is kept for that model already.
        self.pausing = self.queued.is_some();
        if self.queued.is_none() {
            self.intents.send(Intent::Hold);
        }
        cx.notify();
    }

    /// Whether nobody answers in the chat any more, because what runs it
    /// failed too often.
    pub(super) fn has_failed(&self) -> bool {
        let one = self.open_now.opened(&self.id);
        one.is_some_and(|one| one.stands == Stands::Failed)
    }

    /// The other chats that would lose something if everything stopped.
    fn others_at_stake(&self) -> Vec<Other> {
        let others = self.open_now.at_stake_beside(&self.id).into_iter();
        others
            .map(|(one, at)| Other {
                name: self.named(&one.chat),
                saved: one.chat.saved_as().is_some(),
                at,
            })
            .collect()
    }

    /// The other chats that wait for an answer of the person, each with what
    /// the list calls it.
    fn others_that_ask(&self) -> Vec<(OpenId, String)> {
        let others = self.open_now.chats.iter();
        others
            .filter(|one| *one.chat.id() != self.id && one.shows() == Stood::NeedsAnswer)
            .map(|one| (one.chat.id().clone(), self.named(&one.chat)))
            .collect()
    }

    /// What the list calls the chats that hold `conversations`.
    fn names_of(&self, conversations: &[ConversationId]) -> Vec<String> {
        let chats = conversations.iter();
        chats
            .filter_map(|held| Some(self.name_of(&self.open_now.holding(held)?.chat)))
            .collect()
    }

    /// The other chats that work and are not in the list of saved ones yet.
    fn not_listed_yet(&self) -> Vec<sidebar::Unlisted> {
        let others = self.open_now.chats.iter();
        others
            .filter(|one| *one.chat.id() != self.id)
            .filter(|one| !matches!(one.shows(), Stood::Quiet | Stood::Failed))
            .filter(|one| {
                let saved = one.chat.saved_as();
                saved.is_none_or(|id| self.as_listed(id).is_none())
            })
            .map(|one| sidebar::Unlisted {
                id: one.chat.id().clone(),
                name: self.name_of(&one.chat),
                shows: one.into(),
            })
            .collect()
    }

    /// Whether another chat would lose something with this chat's engine:
    /// what it is at, or the runs of a turn that nobody has looked at.
    fn others_lose(&self) -> bool {
        let here = self.engine().map(Engine::id);
        let others = self.open_now.at_stake_beside(&self.id);
        others
            .iter()
            .any(|(one, _)| Some(one.chat.engine()) == here)
    }

    /// The folder another chat works in, where that is not the one of this
    /// chat.
    fn elsewhere(&self, chat: &Chat) -> Option<String> {
        let here = self.engine().map(Engine::id);
        let (folder, _) = self.engines.with(chat.engine())?;
        (Some(chat.engine()) != here).then(|| folder_name(folder))
    }

    /// Another chat, by what the list calls it and where it works.
    fn named(&self, chat: &Chat) -> String {
        others::named(&self.name_of(chat), self.elsewhere(chat).as_deref())
    }

    /// What the list calls a chat that is open.
    fn name_of(&self, chat: &Chat) -> String {
        let listed = chat.saved_as().and_then(|id| self.as_listed(id));
        name_of(chat, listed.as_ref())
    }

    /// The folder a chat works in that is saved, for whoever is told of it.
    fn folder_of(&self, id: &ChatId) -> SharedString {
        let one = self.open_now.saved(id);
        let here = one.and_then(|one| self.elsewhere(&one.chat));
        // One that is done is closed, and only the list has it.
        let done = || {
            let listed = self.as_listed(id).filter(|_| one.is_none())?;
            let folder = listed.folder?;
            Some(format::folder(
                Path::new(&*folder),
                chrome::home().as_deref(),
            ))
        };
        here.or_else(done)
            .map_or_else(|| self.folder.clone(), SharedString::from)
    }

    /// The other chats changed: one is done, or asks.
    fn follow_the_others(&mut self, now: OpenNow, window: &Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.open_now, now);
        let news = others::news(
            &before.others_stand(&self.id),
            &self.open_now.others_stand(&self.id),
        );
        // Who is at the window sees it in the list.
        if let Some((about, id)) = news.filter(|_| !window.is_window_active()) {
            calling::call(about, &self.folder_of(&id), cx);
        }
        // One that failed with nothing saved is in no list.
        let mut others = self.open_now.chats.iter();
        let lost = others.find(|one| {
            let id = one.chat.id();
            let is_new = before
                .opened(id)
                .is_some_and(|one| one.stands != Stands::Failed);
            let is_listed = one
                .chat
                .saved_as()
                .is_some_and(|id| self.as_listed(id).is_some());
            *id != self.id && one.stands == Stands::Failed && is_new && !is_listed
        });
        if let Some(lost) = lost.map(|one| others::lost(&self.name_of(&one.chat))) {
            self.chat_note = Some(lost.into());
        }
        self.take_over_if_it_can(cx);
        cx.notify();
    }

    /// Has the model that waits take over, once nothing it waits for runs.
    fn take_over_if_it_can(&mut self, cx: &mut Context<Self>) {
        if self.queued.is_some() && !self.is_working() && !self.others_lose() {
            self.take_over(cx);
        }
    }

    /// Whether another chat is better opened in an engine that is started
    /// for it: something was changed that only the next one has, and nothing
    /// that runs would stop.
    pub(super) fn starts_over(&self, cx: &App) -> bool {
        let waits = self.settings.waits_for_an_engine() || self.tools.missing().is_some();
        waits && !self.stakes(cx).stops_something()
    }

    /// Turns away from the chat, which goes on without the person, for
    /// another one. `None` once the window is closing.
    pub(super) fn turn_away(&mut self, cx: &mut Context<Self>) -> Option<TurnedFrom> {
        let opened = self.take_engine(cx)?;
        if let Some(waited) = self.queued.take() {
            let next = Box::new(self.takes_over(waited));
            self.intents.send(Intent::TakeOver { next: Some(next) });
        }
        let again = self.again.as_ref().map(|(again, _)| again);
        let is_gone = again.filter(|again| again.wanted().is_none());
        Some(TurnedFrom {
            running: self.running.clone(),
            tools: self.tools.clone(),
            awaits: Awaits {
                joins_again: again.and_then(Again::wanted).cloned(),
                gone: is_gone.map(|again| again.name().to_owned()),
                at: again.and_then(Again::at).cloned(),
            },
            setting: self.typed_setting(cx),
            agents: self.unsaved_agents(cx),
            project: self.unsaved_project(cx),
            written_in: self.written_in(),
            written: self.in_the_box(cx),
            opened,
            id: self.id.clone(),
            seen: Seen {
                returned: self.given_back,
                not_taken: self.not_taken,
                runs: self.runs.as_ref().map(|batch| batch.plan.turn.clone()),
                beside: self.work_beside.told(),
            },
        })
    }

    /// What the chat is told of a pick that waits, as nobody is there to
    /// see it through.
    fn takes_over(&self, waited: Waiting) -> TakesOver {
        let menu = self.menu();
        let line = menu.after_waiting(&waited.provider);
        let is_there = line.is_ok_and(|line| line.standing == Standing::Ready);
        TakesOver {
            by_itself: is_there && waited.yes.gives_up == Own::default(),
            provider: waited.provider.into(),
            name: waited.name.into(),
            gives_up: waited.yes.gives_up,
            agreed: waited.yes.goes_to,
        }
    }

    /// Lets go of the engine, for whoever replaces this chat with another.
    /// The window says it is closing from then on.
    pub(super) fn take_engine(&mut self, cx: &mut Context<Self>) -> Option<Arc<Opened>> {
        self.keep_now(cx);
        cx.notify();
        self.within.take()
    }

    /// Goes on with a saved chat. The shell takes it from here: it reads
    /// the chat, which holds it open for this window, and hands it back
    /// to [`read`](Self::read). What runs here goes on, also without the
    /// person.
    pub(super) fn open_saved(&mut self, chat: &Listed, cx: &mut Context<Self>) {
        if self.is_moving() || self.fetching || self.within.is_none() {
            return;
        }
        self.confirming = None;
        self.renaming = None;
        self.chat_note = None;
        // A chat that was being asked about is let go.
        self.opening = None;
        self.closing = false;
        self.fetching = true;
        cx.notify();
        cx.emit(ChatPicked(chat.clone()));
    }

    /// Goes to another chat that is open, whether the list of saved ones
    /// has it by now or not.
    pub(super) fn go_to(&mut self, id: &OpenId, cx: &mut Context<Self>) {
        let one = self.open_now.opened(id);
        let saved = one.and_then(|one| one.chat.saved_as());
        if let Some(listed) = saved.and_then(|id| self.as_listed(id)) {
            self.open_saved(&listed, cx);
        } else if !self.is_moving() && !self.fetching && self.within.is_some() {
            self.opening = None;
            self.closing = false;
            self.chat_note = None;
            self.fetching = true;
            cx.notify();
            cx.emit(OpenPicked(id.clone()));
        }
    }

    /// The shell has read the saved chat the person picked. Gives it back
    /// when the shell may go on with it at once. Keeps it, and asks, when
    /// the person has to say so first.
    ///
    /// The chat's own model gets all of it with the next message, and `next`
    /// says what that is.
    /// With a model on this machine nothing leaves. With any other the
    /// person is asked, as the picker asks, unless the chat's own record
    /// says that its latest question was answered from the same place.
    /// They are asked too when the chat can't go on in the folder it was
    /// started in. Nothing is sent and no engine is started on the chat until
    /// they say yes.
    pub(super) fn read(
        &mut self,
        listed: Listed,
        reopened: Reopened,
        started: StartedIn,
        next: Next,
        cx: &mut Context<Self>,
    ) -> Option<ChatAllowed> {
        self.fetching = false;
        cx.notify();
        let last = reopened.last_sent();
        let leaves = self.opens_away(&next.comes, last.as_ref());
        let lost = matches!(started, StartedIn::Lost(_));
        if leaves.is_none() && !lost {
            self.opens_at = next.comes.lets_to(last.as_ref());
            return Some(ChatAllowed {
                reopened,
                folder: started.elsewhere().map(Path::to_path_buf),
            });
        }
        // One question at a time.
        self.asking = None;
        self.closing = false;
        self.leave_focus = cx.focus_handle();
        self.opening = Some(Opening {
            listed,
            reopened: Held::new(reopened, self.library.clone()),
            next,
            last,
            leaves,
            started,
            was_lost: lost,
        });
        None
    }

    /// Where the chat that is asked about would be sent with the next
    /// message: `None` when that is nobody new.
    ///
    /// A chat keeps the model it is on, and the engine that goes on with it
    /// is started on that one. So neither what answers here nor what was
    /// picked here counts, but for a chat that keeps no model.
    fn opens_away(&self, comes: &Comes, last: Option<&Sent>) -> Option<Leaves> {
        let named = comes.clone().named_like(|provider| {
            let menu = self.menu();
            menu.line(provider).map(|line| line.offer.name.clone())
        });
        named.leaves(last)
    }

    /// The person's answer to whether a saved chat may be gone on with,
    /// although its folder can't be used or the model that answers would be
    /// sent all of it somewhere new. A no lets go of the chat.
    fn settle_opening(&mut self, send: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.opening.take() else {
            return;
        };
        self.focus_the_box(window, cx);
        cx.notify();
        if !send || self.is_moving() || self.within.is_none() {
            self.joined(window, cx);
            return;
        }
        // The folder may have gone while the question stood, or be back.
        // The disk may be a slow one, so the window looks beside its own
        // work, and the chat is on its way here until then.
        self.fetching = true;
        let before = asked.started.clone();
        let next = asked.next.clone();
        let looking = cx.background_spawn(async move { (before.again(), next.again()) });
        cx.spawn_in(window, async move |this, cx| {
            let (started, next) = looking.await;
            let asked = Opening { next, ..asked };
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_in(asked, started, window, cx);
            });
        })
        .detach();
    }

    /// Goes on with the chat the person said yes to, now that its folder
    /// was looked at. Asks again when something is not as the question
    /// said.
    fn open_in(
        &mut self,
        asked: Opening,
        started: StartedIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fetching = false;
        cx.notify();
        if self.is_moving() || self.within.is_none() {
            self.joined(window, cx);
            return;
        }
        if started != asked.started {
            self.leave_focus = cx.focus_handle();
            self.opening = Some(Opening {
                was_lost: asked.was_lost || matches!(started, StartedIn::Lost(_)),
                started,
                ..asked
            });
            return;
        }
        // The setup may have changed too. A yes counts for the place that
        // was named and for no other.
        let now = self.opens_away(&asked.next.comes, asked.last.as_ref());
        let new = match &asked.leaves {
            Some(leaves) => models::asks_again(leaves, now),
            None => now,
        };
        match new {
            Some(leaves) => {
                self.leave_focus = cx.focus_handle();
                self.opening = Some(Opening {
                    leaves: Some(leaves),
                    ..asked
                });
            }
            None => {
                self.opens_at = asked.next.comes.lets_to(asked.last.as_ref());
                if let Some(reopened) = asked.reopened.go_on() {
                    cx.emit(ChatAllowed {
                        reopened,
                        folder: started.elsewhere().map(Path::to_path_buf),
                    });
                }
            }
        }
    }

    /// Starts a chat with nothing in it, unless this is one. What runs here
    /// goes on, so nothing is asked.
    pub(super) fn new_chat(&mut self, cx: &mut Context<Self>) {
        if self.turns.is_empty() || !self.can_open_another() || self.within.is_none() {
            return;
        }
        // A saved chat that was being asked about is let go.
        self.opening = None;
        self.closing = false;
        self.chat_note = None;
        self.fetching = true;
        cx.notify();
        cx.emit(NewChat);
    }

    /// Starts a chat in another folder, or without tools. What runs here goes
    /// on. The folder is looked at first. The disk may be a slow one, so that
    /// is done beside the window's own work.
    fn go_in(&mut self, folder: Folder, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_another() || self.within.is_none() {
            return;
        }
        // A saved chat that was being asked about is let go.
        self.opening = None;
        self.closing = false;
        self.chat_note = None;
        self.fetching = true;
        cx.notify();
        let looking = cx.background_spawn(async move {
            folder.and_then(|folder| engine::folder_here(Some(&folder)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let folder = looking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.is_moving() || this.within.is_none() {
                    this.fetching = false;
                    cx.notify();
                    this.joined(window, cx);
                } else {
                    cx.emit(FolderChosen(folder));
                }
            });
        })
        .detach();
    }

    /// The person's answer to whether the app may be closed. The question
    /// named what runs as it stood, so a yes counts for all of it.
    fn settle_closing(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.closing) {
            return;
        }
        self.focus_front(window, cx);
        cx.notify();
        if close && self.within.is_some() {
            self.close(cx);
        } else {
            self.joined(window, cx);
        }
    }

    /// What is at stake when everything stops now, in this chat, in the
    /// others and with the kept questions of other folders.
    fn stakes(&self, cx: &App) -> Stakes<'_> {
        Stakes {
            leaving: self.cut_short.as_ref(),
            saved: self.goes_back.chat,
            next: self.queued.as_ref().map(|waited| waited.name.as_str()),
            compared: self.compared(cx),
            runs: self.runs.as_deref().map(Runs::of),
            others: self.others_at_stake(),
            kept: self
                .kept_elsewhere()
                .map(|(folder, stand)| (folder_name(folder), stand))
                .collect(),
            agents: self.agents.read(cx).typed_of(cx),
            project: self
                .projects
                .as_ref()
                .and_then(|projects| projects.read(cx).typed_of(cx)),
            to_agents: self
                .projects
                .as_ref()
                .is_some_and(|projects| projects.read(cx).has_words(cx)),
            tasks: self
                .projects
                .as_ref()
                .map_or(0, |projects| projects.read(cx).at_work()),
        }
    }

    /// How many models have a whole result, while several are compared
    /// behind the engine that runs. That goes with the engine.
    fn compared(&self, cx: &App) -> Option<Whole> {
        self.kept.as_ref()?.read(cx).at_stake()
    }

    /// The other folders that have something of their kept questions, and how
    /// these stand.
    fn kept_elsewhere(&self) -> impl Iterator<Item = (&Folder, Questions)> {
        let here = self.engine().map(Engine::id);
        let there = here.map(|here| self.engines.questions_beside(here));
        there.into_iter().flatten()
    }

    /// What a new engine in this folder would cost of the kept questions.
    fn kept_goes(&self, cx: &App) -> Option<String> {
        self.compared(cx).map(leaving::comparison).or_else(|| {
            let stand = Questions::of(self.engine()?)?;
            Some(leaving::kept_here(stand).to_owned())
        })
    }

    /// Whether the chat goes back or to another engine just now. It can't
    /// be left until that is done.
    const fn is_moving(&self) -> bool {
        self.going_back || self.leaving.is_some()
    }

    /// Asks before a chat is deleted.
    /// The keyboard goes to the answer that keeps it, so that a key pressed
    /// once too often deletes nothing.
    pub(super) fn ask_delete(
        &mut self,
        chat: &ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A chat this window holds for a question cannot be deleted, so
        // the question goes and the chat is let go.
        if self
            .opening
            .as_ref()
            .is_some_and(|asked| &asked.listed.id == chat)
        {
            self.opening = None;
        }
        self.renaming = None;
        self.library
            .send(LibraryIntent::ThinkOfDeleting(chat.clone()));
        self.confirming = Some(chat.clone());
        self.finding.reveal.show(&chat.to_string());
        window.focus(&self.keep_focus, cx);
        cx.notify();
    }

    /// The person said yes: the library deletes the chat, unless a window
    /// has it open.
    pub(super) fn delete(&mut self, chat: &ChatId, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming = None;
        // An earlier note would stand in front of what the library says.
        self.chat_note = None;
        self.library.send(LibraryIntent::Delete(chat.clone()));
        self.focus_front(window, cx);
        cx.notify();
    }

    /// The person said no.
    pub(super) fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming = None;
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Opens a field for a chat's title, with the title it has.
    pub(super) fn ask_rename(
        &mut self,
        chat: &Listed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has = chat.title.clone().unwrap_or_default();
        let named = format::chat_name(chat);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(SharedString::from(has))
                .placeholder(SharedString::from(named))
        });
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.rename(window, cx);
            }
        });
        // The title it has is selected, so typing takes its place.
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.confirming = None;
        self.finding.reveal.show(&chat.id.to_string());
        self.renaming = Some(Renaming {
            chat: chat.id.clone(),
            input,
            _events: events,
        });
        cx.notify();
    }

    /// Gives the chat the title that was typed. Nothing typed takes its
    /// title away, and the chat is named by how it begins again.
    pub(super) fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let typed = renaming.input.read(cx).value();
        self.library.send(LibraryIntent::Rename {
            chat: renaming.chat,
            title: format::typed_title(&typed).map(Into::into),
        });
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    /// The person does not want another title after all.
    pub(super) fn keep_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    /// Says why the chat the person picked was not opened. The list is
    /// read again: it showed a chat that could not be had.
    pub(super) fn not_opened(
        &mut self,
        why: &NotOpened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fetching = false;
        self.joined(window, cx);
        self.chat_note = Some(format::not_opened(why).into());
        self.library.send(LibraryIntent::Refresh);
        cx.notify();
    }

    /// The person has read what the sidebar said about the saved chats.
    pub(super) fn read_note(&mut self, cx: &mut Context<Self>) {
        if self.chat_note.take().is_none() {
            self.library.send(LibraryIntent::NoticeRead);
        }
        cx.notify();
    }

    /// The person has read what is left of the chats they deleted.
    pub(super) fn read_remains(&self) {
        self.library.send(LibraryIntent::RemainsRead);
    }

    /// Asks the person for a folder and tells whoever listens which one
    /// they picked. Nothing changes if they pick none.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(folders))) = picked.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.go_in(Ok(folder), window, cx);
            });
        })
        .detach();
    }

    /// Every model the person can have answer, and what picking each does
    /// right now.
    fn menu(&self) -> Menu {
        models::menu(
            &self
                .running
                .with_the_sign_in(self.settings.keeps_the_sign_in()),
            self.signed.as_ref(),
            &self.answers.provider,
            self.is_working() || self.others_lose(),
        )
        .held_to(&self.caps)
        .reasoning(|provider| self.settings.effort_of(provider))
    }

    /// Opens the list of whom the chat can run as, or closes it again.
    pub(super) fn toggle_agents_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opens = !self.whom.open;
        self.close_the_lists(window, cx);
        if opens {
            self.whom.open = true;
            self.whom.scrolled.set_offset(point(px(0.0), px(0.0)));
            self.agents.read(cx).look();
        }
        cx.notify();
    }

    /// Closes the lists that open above the message box.
    fn close_the_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing {
            self.stop_finding(window, cx);
        }
        self.listing = false;
        self.whom.open = false;
    }

    /// Opens the list of models, or closes it again.
    pub(super) fn toggle_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing {
            self.stop_finding(window, cx);
            self.listing = false;
        } else {
            self.list_models();
        }
        cx.notify();
    }

    /// The same by a key, from any page. The keyboard goes to the list, so
    /// that Tab goes through it, and back to the message box after it.
    fn models_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_in_sight = self.front == Front::Chat && self.listing;
        self.back_to_the_chat(window, cx);
        if was_in_sight {
            self.toggle_models(window, cx);
            self.focus_the_box(window, cx);
            return;
        }
        if !self.listing {
            self.list_models();
        }
        window.focus(&self.models_focus, cx);
        cx.notify();
    }

    /// Gives the keyboard back to the message box where it is in the field
    /// that finds a model, which is about to go: what is typed next would
    /// reach nothing.
    fn stop_finding(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.more.has_keyboard(window, cx) {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        }
    }

    /// Opens the list of models and has the providers' services asked
    /// which others they have.
    fn list_models(&mut self) {
        self.whom.open = false;
        self.listing = true;
        self.models_scroll.set_offset(point(px(0.0), px(0.0)));
        self.more.look();
    }

    /// The catalog published what there is now. A model that joined is one
    /// the engine has, and the one the person picked gets the chat.
    pub(super) fn catalogued(
        &mut self,
        catalog: Catalog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(running) = &catalog.running {
            self.running.offers = running.offers.to_vec();
            self.running.providers = (*running.providers).clone();
            self.running.windows = (*running.windows).clone();
            self.running.listed = Arc::clone(&running.listed);
        }
        self.more.follow(catalog);
        self.joined(window, cx);
        cx.notify();
    }

    /// Goes to the model the engine took in, if there is one the chat is
    /// to go to, or says why there is none.
    fn joined(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A model that joins again comes by itself, so it does not take
        // the place of a question or of a chat that is on its way here. It
        // is looked at again after that.
        let busy = self.fetching
            || self.leaving.is_some()
            || self.opening.is_some()
            || self.closing
            || self.asking.is_some();
        if busy && self.kept_for().is_some() {
            return;
        }
        match self.more.came() {
            Some(Ok(name)) => {
                self.stop_finding(window, cx);
                let kept_out = self
                    .menu()
                    .after_waiting(&name)
                    .err()
                    .map(|why| format::missed(&name, &why));
                match kept_out {
                    Some(why) => self.did_not_join(why.into(), cx),
                    None => self.pick(&name, cx),
                }
            }
            Some(Err(why)) => self.did_not_join(why, cx),
            None => {}
        }
    }

    /// The engine did not take in the model that was picked last. The
    /// setup's own answers, unless the chat would go somewhere new with
    /// that: then the person is asked. The pick stays on record, so the
    /// next engine is asked for the model again.
    fn did_not_join(&mut self, why: Arc<str>, cx: &mut Context<Self>) {
        // Of a pick by hand the list says why.
        if self.kept_for().is_none() {
            return;
        }
        let Some((again, since)) = self.again.take() else {
            return;
        };
        let menu = self.menu();
        let instead = menu.answering().map(|line| &line.offer.place);
        let again = again.refused(why, instead, self.turns.is_empty());
        if !again.holds() {
            // What waits was for the other model, so the person says
            // whether it goes to this one.
            self.pausing = false;
            self.intents.send(Intent::Hold);
        }
        self.again = Some((again, since));
        cx.notify();
    }

    /// Asks the engine once more for the model that did not join.
    fn try_joining_again(&mut self, cx: &mut Context<Self>) {
        if let Some((again, _)) = &self.again {
            self.wait_for(again.clone().once_more(), cx);
        }
    }

    /// Asks the engine for `wanted`, which the person picked, in the place
    /// of the model that joins again or did not.
    fn join_in_place(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        if let Some((again, _)) = &self.again {
            self.wait_for(again.clone().asks_for(wanted), cx);
        }
    }

    /// Asks the engine for the model `again` is about, and keeps what the
    /// person sends until it is there.
    fn wait_for(&mut self, again: Again, cx: &mut Context<Self>) {
        let Some(wanted) = again.wanted().cloned() else {
            return;
        };
        self.again = Some((again, Instant::now()));
        self.pausing = true;
        self.intents.send(Intent::Pause);
        self.more.add(wanted);
        self.say_that_it_joins(cx);
        cx.notify();
    }

    /// The person has the model that answers go on, in place of the one
    /// they had picked. That is a pick like any other.
    fn stay_with_what_answers(&mut self, cx: &mut Context<Self>) {
        if self.kept_for().is_some() {
            let provider = Arc::clone(&self.answers.provider);
            self.pick(&provider, cx);
            return;
        }
        // It answers already, and only the record of the pick changes.
        self.again = None;
        if let Some(line) = self.menu().answering() {
            self.keep_what_answers(&line.offer, None, cx);
        }
        cx.notify();
    }

    /// Has the chat keep the model that answers in it, and new chats start
    /// with it. It may answer in the place of another one until now, and then
    /// the chat goes there with that, if the person `agreed`.
    fn keep_what_answers(
        &self,
        offer: &Offer,
        agreed: Option<ProviderLocation>,
        cx: &mut Context<Self>,
    ) {
        self.intents.send(Intent::AnswerWith {
            provider: offer.provider.clone(),
            agreed: going::may_go(agreed, offer, &self.running),
        });
        cx.emit(Answering(offer.choice()));
    }

    /// The person said that the chat may go to the model that answers. The
    /// one they had picked stays on record: the next engine may have it. One
    /// that is gone does not come back, so the chat keeps what answers.
    fn fall_back(&mut self, cx: &mut Context<Self>) {
        let before = self.again.take();
        if before.is_some_and(|(again, _)| again.is_left())
            && let Some(line) = self.menu().answering()
        {
            let agreed = self.running.sends_to(&line.offer);
            self.keep_what_answers(&line.offer, agreed, cx);
        }
        self.more.picked_another();
        self.go_on();
        cx.notify();
    }

    /// The person does not want the chat sent where the model runs that
    /// joined again. What answers goes on, if the chat may go there.
    fn stay_away(&mut self, cx: &mut Context<Self>) {
        self.did_not_join("You kept this chat from it.".into(), cx);
        if self.kept_for().is_none() {
            self.again = None;
            self.intents.send(Intent::GoOn);
        }
    }

    /// Whether `offer` is the model that joins again.
    fn is_kept_for(&self, offer: &Offer) -> bool {
        self.kept_for().is_some_and(|again| {
            matches!(
                offer.choice(),
                Choice::Provider { further: Some(further), .. }
                    if again.wanted() == Some(&Wanted::from(&further))
            )
        })
    }

    /// The person went on, so what was said about a model was read.
    fn has_read_about_models(&mut self) {
        self.missed = None;
        if self.kept_for().is_none() {
            self.again = None;
        }
    }

    /// Lists the other models of a provider in full, or puts them away.
    pub(super) fn more_of(
        &mut self,
        provider: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_finding(window, cx);
        self.more.toggle(provider, window, cx);
        cx.notify();
    }

    /// The person picked a model the engine does not have yet. The chat
    /// goes to it like to any other once the engine has taken it in.
    pub(super) fn add(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        self.has_read_about_models();
        if self.kept_for().is_some() {
            self.join_in_place(wanted, cx);
            return;
        }
        self.more.add(wanted);
        cx.notify();
    }

    /// The person pressed Enter on a model's name.
    pub(super) fn name_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(typed) = self.more.entered(cx) {
            self.take_typed(typed, window, cx);
        }
    }

    /// Goes to the model the person named: one the engine has like any
    /// other in the list, and one it does not have once it has taken it in.
    pub(super) fn take_typed(&mut self, typed: Typed, window: &mut Window, cx: &mut Context<Self>) {
        match typed {
            Typed::Nothing => {}
            Typed::Runs(name) => {
                self.stop_finding(window, cx);
                self.more.put_away();
                self.pick(&name, cx);
            }
            Typed::Listed(wanted) | Typed::Other(wanted) => self.add(wanted, cx),
        }
    }

    /// Goes back to the chat if something else is in front. Picking a chat
    /// in the sidebar does: what the window says or asks about a chat
    /// stands where the chat is.
    pub(super) fn back_to_the_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(Front::Chat, window, cx);
    }

    /// Opens the settings in the place of the chat, or goes back to the
    /// chat.
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Settings), window, cx);
    }

    /// Opens the page that says what a person can do, or goes back to the
    /// chat.
    fn toggle_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Help), window, cx);
    }

    /// Opens the page that says what the model was sent, or goes back to
    /// the chat.
    pub(super) fn toggle_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Sent), window, cx);
    }

    /// Opens the page that checks an answer, with that of the last turn, or
    /// goes back to the chat.
    pub(super) fn toggle_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Check), window, cx);
    }

    /// Whether the last answer can be checked: the button for it is under the
    /// answer then.
    pub(super) fn has_one_to_check(&self) -> bool {
        self.checks
            && self
                .turns
                .last()
                .is_some_and(|turn| turn.retry.is_some() && turn.command().is_none())
    }

    /// Opens the page with the project's kept questions, or goes back to the
    /// chat.
    pub(super) fn toggle_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Kept), window, cx);
    }

    /// Opens the page with the agents, or goes back to the chat.
    pub(super) fn toggle_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Agents), window, cx);
    }

    /// Opens the page with the projects, or goes back to the chat.
    pub(super) fn toggle_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(self.front.toggled(Front::Projects), window, cx);
    }

    /// Opens the page with the agents at the question about this one.
    pub(super) fn look_at_agent(
        &mut self,
        found: &FoundAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.turn_to(Front::Agents, window, cx);
        self.agents
            .update(cx, |agents, cx| agents.ask_about(found, window, cx));
    }

    /// What of the engine's can answer for an agent.
    fn can_answer(&self) -> agents::Answering {
        let has = |offer: &&Offer| self.running.providers.contains(&offer.provider);
        let offers = self.running.offers.iter().filter(has).cloned().collect();
        agents::Answering {
            offers,
            listed: Arc::clone(&self.running.listed),
        }
    }

    /// Has the agents looked at again, and says to their page what can
    /// answer here and which tools there are.
    fn come_to_the_agents(&self, cx: &mut Context<Self>) {
        let there = self.can_answer();
        // Those that read skills are not sent while there is none to read.
        let has_skills = self.skills.view().has_any();
        let tools = self.of_the_chat.tools.iter();
        let tools = tools.filter(|name| has_skills || !skill_tool_names().contains(&name.as_str()));
        let tools = tools.map(|name| Arc::from(name.as_str())).collect();
        self.agents
            .update(cx, |agents, cx| agents.come_to(there, tools, cx));
    }

    /// Has the projects looked at again, and says to their page which agents
    /// and which providers there are to name.
    fn come_to_the_projects(&self, cx: &mut Context<Self>) {
        let Some(projects) = &self.projects else {
            return;
        };
        let agents = self.agents.read(cx).there_are().cloned();
        let agents = agents.iter().flat_map(|list| list.iter());
        let agents = agents.map(|found| (Arc::from(found.agent.name.as_str()), found.source));
        let agents = agents.collect();
        let listed = Arc::clone(&self.running.listed);
        projects.update(cx, |projects, cx| projects.come_to(agents, listed, cx));
    }

    /// Has the page show what another turn sent, or the last one.
    pub(super) fn look_at(&self, turn: Option<TurnId>) {
        self.intents.send(Intent::Look { turn });
    }

    /// Puts `front` in the window. The chat goes on behind a page: an
    /// answer that is arriving keeps arriving.
    fn turn_to(&mut self, front: Front, window: &mut Window, cx: &mut Context<Self>) {
        if self.front == front {
            return;
        }
        if self.front == Front::Settings {
            self.let_go_of_the_settings(cx);
        }
        if self.front == Front::Sent {
            // The page opens with the last turn the next time.
            self.look_at(None);
        }
        if self.front == Front::Projects
            && let Some(projects) = &self.projects
        {
            projects.update(cx, |projects, cx| projects.goes_away(cx));
        }
        self.front = front;
        self.page_scroll.set_offset(point(px(0.0), px(0.0)));
        self.leave_the_search(cx);
        match front {
            Front::Chat | Front::Help | Front::Sent => {}
            Front::Settings => {
                self.skills.look();
                self.reveal.rewind();
                // A change that waits for a word is what the page is open
                // for.
                if let Some(asked) = self
                    .settings
                    .asked
                    .as_ref()
                    .filter(|_| self.wording.is_some())
                {
                    let key = Arc::clone(&asked.key);
                    self.show_setting(&key, window, cx);
                } else if let Some(editing) = &self.editing {
                    // What was typed here before is shown again.
                    let key = Arc::clone(&editing.key);
                    self.show_setting(&key, window, cx);
                }
            }
            Front::Check => {
                // What they came to is on the page.
                self.runs = self.runs.take().filter(|batch| batch.is_out());
                self.check.read(cx).reveal.rewind();
                self.intents.send(Intent::Check { which: Which::Last });
            }
            Front::Kept => self.come_to_the_kept(cx),
            Front::Agents => self.come_to_the_agents(cx),
            Front::Projects => self.come_to_the_projects(cx),
        }
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Has the project's kept questions read again, and says to their page
    /// which model answers here.
    fn come_to_the_kept(&self, cx: &mut Context<Self>) {
        if let Some(kept) = &self.kept {
            let menu = self.menu();
            let answering = menu.answering().map(|line| line.offer.provider.as_str());
            kept.update(cx, |kept, _| kept.come_to(answering));
        }
    }

    /// Gives the keyboard to what is in front.
    fn focus_front(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.front {
            Front::Chat => self
                .composer
                .update(cx, |composer, cx| composer.focus(window, cx)),
            Front::Settings => self.focus_the_settings(window, cx),
            Front::Help => window.focus(&self.help_focus, cx),
            Front::Sent => window.focus(&self.sent_focus, cx),
            Front::Check => window.focus(&self.check_focus, cx),
            Front::Kept => window.focus(&self.kept_focus, cx),
            Front::Agents => {
                let focus = self.agents.read(cx).focus(cx);
                window.focus(&focus, cx);
            }
            Front::Projects => {
                let focus = self.projects.as_ref();
                let focus = focus.map(|projects| projects.read(cx).focus(cx));
                window.focus(focus.as_ref().unwrap_or(&self.projects_focus), cx);
            }
        }
    }

    /// Gives the keyboard to the settings page: to the field for a word or
    /// for a value where that is on the screen, and else to the page.
    fn focus_the_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        let input = match self.begun_in_view(cx) {
            Some(Begun::Word) => self.wording.as_ref().map(|wording| &wording.input),
            Some(Begun::Value) => self.editing.as_ref().map(|editing| &editing.fields.first),
            Some(Begun::Fact) | None => None,
        };
        match input {
            Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            None => window.focus(&self.settings_focus, cx),
        }
    }

    /// The setting under `key`, while the engine lists it.
    fn setting(&self, key: &str) -> Option<&Entry> {
        let mut entries = self.settings.entries.iter();
        entries.find(|entry| &*entry.key == key)
    }

    /// What of the settings page is on the screen while it is in front.
    fn settings_in_view(&self, cx: &App) -> InView {
        let all = sections::sections(&self.settings.entries);
        let open = sections::chosen(self.settings_find.section.as_ref(), &all);
        InView::new(open, self.settings_find.query(cx))
    }

    /// The sections with something typed in them that is not used yet, or
    /// with a change that waits for the person's word.
    fn unused_sections(&self, cx: &App) -> Vec<Section> {
        let value = self
            .editing
            .as_ref()
            .filter(|_| self.has_typed_a_setting(cx))
            .and_then(|editing| self.setting(&editing.key));
        let facts = self.facts.as_ref();
        let typed_a_fact = facts.is_some_and(|facts| facts.read(cx).has_typed(cx));
        [value, self.held_setting()]
            .into_iter()
            .flatten()
            .map(Section::of)
            .chain(typed_a_fact.then_some(Section::Memory))
            .collect()
    }

    /// The setting whose change waits for the person's word.
    fn held_setting(&self) -> Option<&Entry> {
        self.wording.as_ref()?;
        self.setting(&self.settings.asked.as_ref()?.key)
    }

    /// Lets go of what was begun on the settings page. A value that was
    /// typed and not sent stays in its field until the page is open again,
    /// and a change that waits for the person's word is given back: nobody
    /// types a word for a change they no longer see.
    fn let_go_of_the_settings(&mut self, cx: &mut Context<Self>) {
        if !self.has_typed_a_setting(cx) {
            self.editing = None;
        }
        self.choosing = None;
        self.wording = None;
        self.changes.send(SettingsIntent::Leave);
        if let Some(facts) = &self.facts {
            facts.update(cx, FactsPanel::leave);
        }
    }

    /// Whether a value was typed in a setting's field and is not used yet.
    fn has_typed_a_setting(&self, cx: &App) -> bool {
        self.editing.as_ref().is_some_and(|editing| {
            // One that is no longer in the list has no field to come back to.
            let mut entries = self.settings.entries.iter();
            entries.any(|entry| entry.key == editing.key)
                && editing.fields.written(cx) != editing.had
        })
    }

    /// Whether anything typed on the settings page is not used yet.
    fn has_unused_settings(&self, cx: &App) -> bool {
        let facts = self.facts.as_ref();
        self.has_typed_a_setting(cx) || facts.is_some_and(|facts| facts.read(cx).has_typed(cx))
    }

    /// Goes to what is picked under the message box: back to the chat,
    /// with the list of models and the effort levels open.
    pub(super) fn show_the_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to_the_chat(window, cx);
        self.list_models();
        cx.notify();
    }

    /// What the window can do now about the last turn, where it failed.
    fn fixes(&self) -> Vec<Fix> {
        let signs_in = self.account_intents.is_some()
            && self
                .signed
                .as_ref()
                .is_some_and(|signed| signed.phase.takes_a_sign_in());
        remedy::fixes(&self.remedies, signs_in, |key| {
            let entry = self
                .settings
                .entries
                .iter()
                .find(|entry| *entry.key == *key);
            entry.is_some_and(|entry| {
                offer(entry, &self.answers, &self.tools) == SettingOffer::Change
            })
        })
    }

    /// Takes a step the person pressed the button of. None of them sends
    /// the message again: that is the person's to do.
    pub(super) fn take(&mut self, fix: &Fix, window: &mut Window, cx: &mut Context<Self>) {
        match fix {
            // The settings open at the setting with its field open, and the
            // person decides what it becomes.
            Fix::ChangeTheCap(key) | Fix::AllowRepeats(key) | Fix::AllowRounds(key) => {
                self.turn_to(Front::Settings, window, cx);
                self.edit_setting(key, window, cx);
            }
            Fix::SignIn => {
                if let Some(account) = &self.account_intents {
                    account.send(AccountIntent::SignIn { another: false });
                }
            }
            Fix::PickModel => self.show_the_pick(window, cx),
            Fix::NewChat => self.new_chat(cx),
        }
    }

    /// Opens a field for a new value of the setting under `key`, holding
    /// the value it has. Enter in the field saves the value where the app
    /// has a file of its own ([`sections::keeps_on_enter`]).
    pub(super) fn edit_setting(
        &mut self,
        key: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.settings.entries.iter().find(|entry| entry.key == *key) else {
            return;
        };
        // One of a few words is picked from its choices, with no field.
        if matches!(entry.takes, SettingTakes::OneOf(_)) {
            self.editing = None;
            self.choosing = Some(Arc::clone(key));
            self.show_setting(key, window, cx);
            cx.notify();
            return;
        }
        self.choosing = None;
        let entry = entry.clone();
        let editing = Self::editing(&entry, None, window, cx);
        // The value it has is selected, so typing takes its place.
        editing.fields.first.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editing = Some(editing);
        self.show_setting(key, window, cx);
        cx.notify();
    }

    /// Brings the setting under `key` into view: its section is opened, and
    /// a search that leaves it out is let go of.
    fn show_setting(&mut self, key: &Arc<str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.settings.entries.iter().find(|entry| entry.key == *key) else {
            return;
        };
        let section = Section::of(entry);
        let hidden = self
            .settings_find
            .query(cx)
            .is_some_and(|query| !query.matches(entry));
        if hidden {
            self.settings_find
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.settings_find.section.as_ref() != Some(&section) {
            self.settings_find.section = Some(section);
            self.reveal.rewind();
        }
        self.reveal.show(key);
    }

    /// The field a setting is found by. The page goes back to its top as
    /// what is typed changes.
    fn settings_find(window: &mut Window, cx: &mut Context<Self>) -> SettingsFind {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(settings::FIND));
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.reveal.rewind();
                cx.notify();
            }
        });
        SettingsFind {
            input,
            section: None,
            _events: events,
        }
    }

    /// Opens `section` of the settings page, at its top. A search is let go
    /// of: the person went to the section instead.
    pub(super) fn open_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_find.query(cx).is_some() {
            self.settings_find
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.settings_find.section = Some(section);
        self.reveal.rewind();
        // Not the field of the section that was left: nobody types where
        // they do not see it.
        self.focus_the_settings(window, cx);
        cx.notify();
    }

    /// Lets go of the search for a setting, or gives the keyboard back to
    /// the page when nothing is typed.
    fn leave_settings_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_find.query(cx).is_some() {
            self.settings_find
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.reveal.rewind();
        } else {
            self.focus_front(window, cx);
        }
    }

    /// Opens the field with what was typed in the window before this one,
    /// once the settings are there. The page stays as it is, and so does
    /// the keyboard.
    fn bring_back_a_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries = self.settings.entries.iter();
        let Some(entry) = self
            .setting_before
            .as_ref()
            .and_then(|typed| entries.find(|entry| entry.key == typed.key))
            .cloned()
        else {
            return;
        };
        let typed = self.setting_before.take();
        if self.editing.is_none() {
            self.editing = Some(Self::editing(&entry, typed, window, cx));
        }
    }

    /// What is typed for a setting and not used yet, for the window after
    /// this one.
    pub(super) fn typed_setting(&self, cx: &App) -> Option<TypedSetting> {
        let editing = self.editing.as_ref();
        let typed = editing
            .filter(|_| self.has_typed_a_setting(cx))
            .map(|editing| TypedSetting {
                key: Arc::clone(&editing.key),
                first: editing.fields.first.read(cx).value().to_string(),
                second: editing
                    .fields
                    .second
                    .as_ref()
                    .map(|second| second.read(cx).value().to_string()),
            });
        typed.or_else(|| self.setting_before.clone())
    }

    /// What is typed of agents and not saved yet, for the window after this
    /// one.
    pub(super) fn unsaved_agents(&self, cx: &App) -> Vec<Unsaved> {
        self.agents.read(cx).unsaved(cx)
    }

    /// The same of a project.
    pub(super) fn unsaved_project(&self, cx: &App) -> Option<projects::Unsaved> {
        self.projects.as_ref()?.read(cx).unsaved(cx)
    }

    /// The fields for a new value of `entry`, with the value it has in them
    /// or with what was `typed` before.
    fn editing(
        entry: &Entry,
        typed: Option<TypedSetting>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editing {
        let has = entry.value.as_deref().unwrap_or_default();
        let (first, second) = match entry.takes {
            SettingTakes::Price => {
                let (input, output) = Price::amounts(has);
                (input.to_owned(), Some(output.to_owned()))
            }
            _ => (has.to_owned(), None),
        };
        let had = second
            .as_deref()
            .map_or_else(|| first.clone(), |second| Price::typed(&first, second));
        let (first, second) = match typed {
            Some(typed) => (typed.first, second.map(|has| typed.second.unwrap_or(has))),
            None => (first, second),
        };
        let takes = SharedString::from(settings::takes_line(&entry.takes));
        let mut events = Vec::new();
        let mut field = |has: String| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(SharedString::from(has))
                    .placeholder(takes.clone())
            });
            events.push(cx.subscribe_in(
                &input,
                window,
                |this, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.enter_setting(input, window, cx);
                    }
                },
            ));
            input
        };
        let fields = settings::Fields {
            first: field(first),
            second: second.map(field),
        };
        Editing {
            key: Arc::clone(&entry.key),
            had,
            fields,
            _events: events,
        }
    }

    /// Enter in a field of the setting that is open: on to the second
    /// amount while that is still to be typed, and else the change.
    fn enter_setting(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to_type = self
            .editing
            .as_ref()
            .and_then(|editing| editing.fields.still_to_type(input, cx));
        match to_type {
            Some(second) => second.update(cx, |input, cx| input.focus(window, cx)),
            None => self.change_setting(self.keeps_on_enter(), cx),
        }
    }

    /// How Enter keeps what is typed for the setting that is open: saved to
    /// the app's own file where there is one, and for now where there is
    /// none.
    fn keeps_on_enter(&self) -> Keep {
        let open = self.editing.as_ref().and_then(|editing| {
            let mut entries = self.settings.entries.iter();
            entries.find(|entry| entry.key == editing.key)
        });
        let saves = self.settings.saves_to.is_some();
        open.map_or(Keep::Saved, |entry| sections::keeps_on_enter(entry, saves))
    }

    /// Asks the engine for the way back from the value of the setting under
    /// `key`.
    pub(super) fn take_setting_back(&mut self, key: &Arc<str>, cx: &mut Context<Self>) {
        self.changes.send(SettingsIntent::Back {
            key: Arc::clone(key),
        });
        cx.notify();
    }

    /// Asks the engine for the change that was typed. The field stays
    /// until the engine has made the change, so that a value it refuses
    /// can be put right.
    pub(super) fn change_setting(&mut self, keep: Keep, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let written = editing.fields.written(cx);
        self.changes.send(SettingsIntent::Change {
            key: Arc::clone(&editing.key),
            written: Arc::from(written),
            keep,
        });
        cx.notify();
    }

    /// Asks the engine for the choice the person picked for the setting
    /// whose choices are open. The choices stay until the engine has made
    /// the change.
    pub(super) fn choose_setting(&mut self, word: &Arc<str>, keep: Keep, cx: &mut Context<Self>) {
        let Some(key) = &self.choosing else {
            return;
        };
        self.changes.send(SettingsIntent::Change {
            key: Arc::clone(key),
            written: Arc::clone(word),
            keep,
        });
        cx.notify();
    }

    /// The person leaves the setting as it is after all.
    pub(super) fn keep_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.choosing = None;
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    /// Sends the engine what the person typed for the word of the change
    /// it holds, as they typed it. The engine compares it: the app never
    /// looks at what was typed and never types the word itself.
    pub(super) fn confirm_setting(&mut self, cx: &mut Context<Self>) {
        let Some(wording) = &self.wording else {
            return;
        };
        let typed = wording.input.read(cx).value();
        self.changes.send(SettingsIntent::Confirm {
            typed: ForEyes::new(Arc::from(typed.as_ref())),
        });
        cx.notify();
    }

    /// The person leaves the setting as it is: the engine gets the change
    /// it holds back.
    pub(super) fn leave_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wording = None;
        self.editing = None;
        self.choosing = None;
        self.changes.send(SettingsIntent::Leave);
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    /// Opens an empty field for the word when the engine holds a change,
    /// and lets it go when it holds none. Enter in the field goes ahead.
    fn field_for_a_held_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self
            .settings
            .asked
            .as_ref()
            .is_some_and(|asked| matches!(asked.standing, ChangeStanding::Held(_)));
        if !held {
            // The keyboard goes back to where the person was: the field
            // for the value if it is still open, or the page.
            if self.wording.take().is_some() && self.front == Front::Settings {
                self.focus_the_settings(window, cx);
            }
            return;
        }
        if self.wording.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.confirm_setting(cx);
            }
        });
        // Only where the person sees it. In another section its tab is
        // marked.
        let shown = self.settings_in_view(cx);
        let asked = self.settings.asked.as_ref();
        let sees = asked
            .and_then(|asked| self.setting(&asked.key))
            .is_some_and(|entry| shown.has(entry));
        if self.front == Front::Settings && sees {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.wording = Some(Wording {
            input,
            _events: events,
        });
    }

    /// Closes the field of a change the engine has made. One it refused
    /// keeps its field.
    fn close_a_change_that_was_made(&mut self) {
        let Some(made) = self
            .settings
            .asked
            .as_ref()
            .filter(|asked| matches!(asked.standing, ChangeStanding::Made { .. }))
        else {
            return;
        };
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.key == made.key)
        {
            self.editing = None;
        }
        if self.choosing.as_ref() == Some(&made.key) {
            self.choosing = None;
        }
    }

    /// The person picked a model in the list.
    ///
    /// The chat stays and goes to the model with the next message, all of
    /// it. So a chat with messages in it is only handed to a place it has
    /// not been sent to when the person says so once more. They are asked
    /// as well where the model has no room for the chat, or does not take
    /// what the chat sends of itself.
    pub(super) fn pick(&mut self, provider: &str, cx: &mut Context<Self>) {
        // A saved chat is on its way here, let through for the model
        // that answers now. Another model is picked once it is open, and
        // is then asked about like any other.
        if self.fetching || self.leaving.is_some() {
            return;
        }
        // A question about a saved chat named the model that answers. It
        // is asked again for whatever answers when the chat is picked.
        self.opening = None;
        self.closing = false;
        cx.notify();
        self.has_read_about_models();
        if self.kept_for().is_none() {
            self.more.picked_another();
        }
        let menu = self.menu();
        let Some(line) = menu.line(provider) else {
            return;
        };
        // Where what answers now is not in the list any more, it is not
        // known where the chat has been. Anywhere but here is new then.
        let at = match self.kept_for() {
            Some(again) => again.at().cloned(),
            None => menu.answering().map(|from| from.offer.place.clone()),
        };
        let chat = Moves {
            at: at.as_ref(),
            answering: match self.kept_for() {
                Some(_) => None,
                None => Some(&self.answers.provider),
            },
            has_turns: !self.turns.is_empty(),
            room: self.room,
            own: Own {
                effort: self.answers.effort,
                temperature: self.answers.temperature,
            },
        };
        let means = moving::moving(&chat, &line.offer, &self.running);
        if means.asks() {
            let goes = means.elsewhere.then(|| self.running.sends_to(&line.offer));
            self.ask(
                Going::new(Picked::Model(Box::new(NextModel {
                    offer: line.offer.clone(),
                    means,
                    to: goes.flatten(),
                }))),
                cx,
            );
        } else {
            self.hand_to(line, Yes::default(), false, cx);
        }
    }

    /// Puts a question about where the chat goes over the message box.
    fn ask(&mut self, question: Going, cx: &mut Context<Self>) {
        self.leave_focus = cx.focus_handle();
        self.asking = Some(question);
        cx.notify();
    }

    /// Puts away the list the person picked from, while they are asked about
    /// the pick: it would stand over the question, with other picks in it.
    /// The keyboard goes to the message box if it was in there.
    pub(super) fn make_room_for_the_question(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking.is_none() || !(self.listing || self.whom.open) {
            return;
        }
        let was_there = [&self.models_focus, &self.whom.focus]
            .into_iter()
            .any(|list| list.contains_focused(window, cx));
        self.listing = false;
        self.whom.open = false;
        if was_there {
            self.focus_the_box(window, cx);
        }
        cx.notify();
    }

    /// The person's answer to whether the chat may go on with the model
    /// they picked.
    fn settle(&mut self, send: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.asking.take() else {
            return;
        };
        self.focus_the_box(window, cx);
        cx.notify();
        // What was sent for a pick the chat refused waits there, and is what
        // the person says yes for.
        let sends = send && question.refused && self.not_made.is_some();
        let next = match question.picked {
            Picked::Model(next) => next,
            Picked::Agent(next) => {
                if send {
                    self.runs_as(next.agent, Some(next.to));
                }
                if sends {
                    self.intents.send(Intent::SendNext);
                }
                return;
            }
        };
        if !send {
            if self.is_kept_for(&next.offer) {
                self.stay_away(cx);
            } else {
                // The model that joins again may be there by now.
                self.joined(window, cx);
            }
            return;
        }
        // What picking it does may have changed while the question stood.
        if let Some(line) = self.menu().line(&next.offer.provider) {
            self.hand_to(line, next.yes(), true, cx);
        }
        if sends && self.handed.is_some() {
            self.intents.send(Intent::SendNext);
        }
    }

    /// The person has the chat run as `agent`, or as none any more. They are
    /// asked first where that takes the whole chat somewhere else: they may
    /// know the agent, and not where it answers.
    pub(super) fn run_as(
        &mut self,
        agent: Option<ChosenAgent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // As with a model, a chat that is on its way here comes first.
        if self.fetching || self.leaving.is_some() {
            return;
        }
        self.opening = None;
        self.closing = false;
        let settings = &self.of_the_chat;
        let goes = (!self.turns.is_empty())
            .then(|| {
                settings.sent_elsewhere_as(
                    agent.as_ref().map(|chosen| &chosen.agent),
                    &self.running.listed,
                )
            })
            .flatten();
        let Some(to) = goes else {
            self.asking = None;
            self.runs_as(agent, None);
            cx.notify();
            return;
        };
        let next = NextAgent {
            agent,
            was: settings.own.agent().map(|was| was.name.clone()),
            place: Place::of(&to),
            to,
        };
        self.ask(Going::new(Picked::Agent(Box::new(next))), cx);
        self.make_room_for_the_question(window, cx);
    }

    fn runs_as(&self, agent: Option<ChosenAgent>, agreed: Option<ProviderLocation>) {
        let agent = agent.map(Box::new);
        self.intents.send(Intent::RunAs { agent, agreed });
    }

    /// Hands the chat to a model, the way its line says. What the model
    /// does not take, and the person agreed to do without, goes first: the
    /// chat does not go to a model that lacks its effort.
    ///
    /// A model that takes another engine ends the asking of kept questions,
    /// and what came of it goes too. The person is asked about that first,
    /// unless they `agreed` to it.
    fn hand_to(&mut self, line: &Line, yes: Yes, agreed: bool, cx: &mut Context<Self>) {
        if !agreed && line.standing == Standing::Restart && self.kept_goes(cx).is_some() {
            self.ask(
                Going::new(Picked::Model(Box::new(NextModel {
                    offer: line.offer.clone(),
                    means: Move {
                        refused: yes.gives_up,
                        ..Move::default()
                    },
                    to: yes.goes_to,
                }))),
                cx,
            );
            // What waited for the model waits for the answer to this.
            if std::mem::take(&mut self.pausing) {
                self.intents.send(Intent::Hold);
            }
            cx.notify();
            return;
        }
        let told = || {
            // The notice about the plan stands above its models, so
            // somebody who picks one has been shown it.
            if let (Origin::Plan, Some(account)) = (line.offer.origin, &self.account_intents) {
                account.send(AccountIntent::Told);
            }
        };
        // A model that joins again is what the chat had. It is not a pick
        // that new chats start with, unless the person made it one.
        let had = self.is_kept_for(&line.offer)
            && self.kept_for().is_some_and(|again| !again.is_picked());
        if self.kept_for().is_some() {
            // One that cannot answer now does not take the place of the
            // model that joins again.
            if matches!(line.standing, Standing::Blocked(_)) {
                return;
            }
            self.again = None;
            self.more.picked_another();
        }
        // A newer pick takes the place of one that was waiting.
        self.queued = None;
        match line.standing {
            Standing::Blocked(models::Blocked::Busy) => {
                self.queued = Some(Waiting {
                    provider: line.offer.provider.clone(),
                    name: line.offer.name.clone(),
                    yes,
                });
                // What the person sends from here on, and what waits
                // already, is for the model they picked.
                self.pausing = true;
                self.intents.send(Intent::Pause);
            }
            Standing::Answering => {
                self.keep_what_answers(&line.offer, yes.goes_to, cx);
                self.go_on();
            }
            Standing::Blocked(_) => self.go_on(),
            Standing::Ready => {
                told();
                if yes.gives_up.effort.is_some() {
                    self.intents.send(Intent::Reason { effort: None });
                }
                if yes.gives_up.temperature.is_some() {
                    self.intents.send(Intent::Vary { temperature: None });
                }
                self.handed = Some(Handed {
                    offer: line.offer.clone(),
                    gave_up: yes.gives_up,
                });
                self.intents.send(Intent::AnswerWith {
                    provider: line.offer.provider.clone(),
                    agreed: going::may_go(yes.goes_to, &line.offer, &self.running),
                });
                self.more.used(&line.offer.provider);
                if !had {
                    cx.emit(Answering(line.offer.choice()));
                }
                self.go_on();
            }
            // The session says when nothing that was sent is still on its
            // way to it. Then the chat can move. It gives nothing up here:
            // the next engine may not start.
            Standing::Restart => {
                told();
                self.leaving = Some(Agreed {
                    choice: line.offer.choice(),
                    gives_up: yes.gives_up,
                });
                self.intents.send(Intent::HandOver);
            }
        }
        cx.notify();
    }

    /// The model that was picked answers now. Going without an effort is
    /// what new chats start with too, as they start with the model.
    fn has_taken_over(&mut self, cx: &mut Context<Self>) {
        let provider = self.answers.provider.as_ref();
        let taken = self
            .handed
            .take_if(|handed| handed.offer.provider == provider);
        if taken.is_some_and(|handed| handed.gave_up.effort.is_some()) {
            cx.emit(Reasoning(None));
        }
    }

    /// Gives the chat back what it gave up for a model that did not take
    /// over.
    fn give_back(&self, own: Own) {
        if let Some(effort) = own.effort {
            self.intents.send(Intent::Reason {
                effort: Some(effort),
            });
        }
        if let Some(temperature) = own.temperature {
            self.intents.send(Intent::Vary {
                temperature: Some(temperature),
            });
        }
    }

    /// The person took back a pick that waits for the answer to finish.
    /// What answers now goes on answering.
    pub(super) fn keep_answering(&mut self, cx: &mut Context<Self>) {
        self.queued = None;
        self.go_on();
        cx.notify();
    }

    /// Lets what waits go again, if it was kept for a model.
    fn go_on(&mut self) {
        if std::mem::take(&mut self.pausing) {
            self.intents.send(Intent::GoOn);
        }
    }

    /// The answer has finished: the model that waited takes over, or the
    /// window says why it does not.
    fn take_over(&mut self, cx: &mut Context<Self>) {
        let Some(waited) = self.queued.take() else {
            return;
        };
        match self.menu().after_waiting(&waited.provider) {
            Ok(line) => self.hand_to(line, waited.yes, false, cx),
            // What waits was for that model, so the person says whether
            // it goes to the one that answers.
            Err(why) => {
                self.missed = Some(format::missed(&waited.name, &why));
                self.pausing = false;
                self.intents.send(Intent::Hold);
            }
        }
    }

    /// The chat did not take what the person picked last, so what answered
    /// goes on answering. Where all that is missing is their yes to the place
    /// it goes to, they are asked for it. Otherwise the window says why,
    /// unless that stands with the messages that were meant for the model.
    fn hear_what_was_not_taken(&mut self, last: Option<&NotTaken>, cx: &mut Context<Self>) {
        if let Some(last) = last.filter(|last| last.nth != self.not_taken) {
            self.not_taken = last.nth;
            let of_a_model = matches!(last.pick, Some(GoOnWith::Model(_)));
            let handed = of_a_model.then(|| self.handed.take()).flatten();
            let gave_up = handed.as_ref().map(|handed| handed.gave_up);
            let gave_up = gave_up.unwrap_or_default();
            self.give_back(gave_up);
            if !self.asks_after_a_refusal(last, gave_up, cx) {
                let name = handed.as_ref().map(|handed| handed.offer.name.as_str());
                self.missed = Some(format::not_taken(name, &last.why));
            }
        }
        if self.not_made.is_some() {
            self.missed = None;
        }
    }

    /// Asks the person about a pick the chat did not take for want of their
    /// yes. Whether it did: another question or a chat that is on its way
    /// here comes first, and they can pick again.
    fn asks_after_a_refusal(
        &mut self,
        last: &NotTaken,
        gave_up: Own,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_busy = self.fetching
            || self.leaving.is_some()
            || self.opening.is_some()
            || self.closing
            || self.asking.is_some();
        if is_busy {
            return false;
        }
        let offers = self.menu().lines.into_iter().map(|line| line.offer);
        let was = self.of_the_chat.own.agent().map(|was| was.name.as_str());
        let Some(picked) = going::after_a_refusal(last, gave_up, was, offers) else {
            return false;
        };
        self.ask(
            Going {
                picked,
                refused: true,
                opens: Instant::now() + OPENS_AFTER,
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        true
    }

    /// Takes over what the chat is held to, and what can be typed about a
    /// plan now.
    fn follow_the_guard(&mut self, view: &ChatView) {
        self.guard = view.guard;
        if self.not_held != view.not_held {
            self.not_held = view.not_held;
            self.missed = Some(plan::NOT_HELD.to_owned());
        }
        self.name_the_commands();
    }

    /// Has the list of names say which commands do something now.
    fn name_the_commands(&mut self) {
        let held_to = self.can_plan().then_some(self.guard);
        let commands = plan_first::commands(held_to, self.may_be_a_plan().is_some());
        self.skills.beside_commands(commands);
    }

    /// Whether the model could change anything here, so that a plan first
    /// means something.
    const fn can_plan(&self) -> bool {
        matches!(self.tools, Tools::On { .. })
    }

    /// The last answer, when it may be a plan the person can agree to.
    fn may_be_a_plan(&self) -> Option<&EntryId> {
        let last = self.turns.last().filter(|turn| turn.may_be_a_plan)?;
        last.answer_id()
    }

    /// The person pressed the switch for a plan first.
    pub(super) fn switch_plan_first(&self, cx: &mut Context<Self>) {
        self.hold_to(plan_first::switched(self.guard));
        cx.notify();
    }

    /// Asks for the chat to be held to `guard`. The window shows it once it
    /// is.
    fn hold_to(&self, guard: Guard) {
        self.intents.send(Intent::Guard { guard });
    }

    /// The person agrees to the plan in the last answer. What is typed in
    /// the message box stays there.
    pub(super) fn go_ahead(&mut self, asks: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() || self.leaving.is_some() {
            return;
        }
        self.has_read_about_models();
        self.intents.send(Intent::GoAhead { asks });
        // The note about a typed yes has said its thing.
        self.not_sent = None;
        // The button goes away with the press.
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Does what was typed about a plan, where no message goes with it.
    /// What means nothing now stays in the box, with a note.
    fn do_about_a_plan(
        &mut self,
        typed: PlanWords<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why_not = match typed {
            PlanWords::TurnOver | PlanWords::First(_) if !self.can_plan() => Some(plan::NO_TOOLS),
            PlanWords::TurnOver | PlanWords::First(_) => {
                self.hold_to(self.guard.turned_over());
                None
            }
            PlanWords::GoAhead { .. } if self.may_be_a_plan().is_none() => Some(plan::NO_PLAN),
            PlanWords::GoAhead { asks } => {
                self.go_ahead(asks, window, cx);
                None
            }
            _ => Some(plan::UNCLEAR),
        };
        self.not_sent = why_not.map(str::to_owned);
        if why_not.is_none() {
            self.composer
                .update(cx, |composer, cx| composer.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Whether `message` is only a yes under an answer that may be a plan,
    /// and the person has not been told yet that it agrees to nothing.
    fn doubts_a_yes(&mut self, message: &str) -> bool {
        if !present_plan::is_bare_yes(message) || !self.beside.is_empty() {
            return false;
        }
        let answer = self.may_be_a_plan().cloned();
        if answer.is_none() || answer == self.told_of_yes {
            return false;
        }
        self.told_of_yes = answer;
        true
    }

    /// Why a model that waited did not take over, with the way to put the
    /// line away.
    fn missed_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let ok = Button::new("missed-ok")
            .accessibility_label("Put this note away")
            .on_click(cx.listener(|this, _, _, cx| {
                this.missed = None;
                cx.notify();
            }));
        Some(note(self.missed.clone()?, ok, palette))
    }

    /// Why a message is back in the box, with the way to put the line away.
    fn not_sent_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let ok = Button::new("not-sent-ok")
            .accessibility_label("Put the note about your message away")
            .on_click(cx.listener(|this, _, _, cx| {
                this.not_sent = None;
                cx.notify();
            }));
        Some(note(self.not_sent.clone()?, ok, palette))
    }

    /// A saved chat as the list has it. It can be opened once it is there,
    /// and while it is.
    fn as_listed(&self, id: &ChatId) -> Option<Listed> {
        let mut chats = self.saved.chats.iter();
        chats.find(|chat| chat.id == *id).cloned()
    }

    /// Whether nothing is on the way already that opens another chat.
    fn can_open_another(&self) -> bool {
        !self.is_moving() && !self.fetching
    }

    /// The chat the card about going back leads to, after an undoing.
    fn before_it_went_back(&self) -> Option<Listed> {
        match &self.back.as_ref()?.stands {
            Checked::Done { earlier, .. } => self.as_listed(earlier.as_ref()?),
            _ => None,
        }
    }

    /// What came of taking the chat back to an earlier message, with the
    /// way to what the chat held until then.
    fn came_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let came = self.came.as_ref()?;
        let (went, earlier) = match &came.went {
            Went::Back(earlier) => (true, earlier.as_ref()),
            Went::Stayed(_) | Went::Unknown(_) => (false, None),
        };
        let open = earlier.and_then(|id| self.as_listed(id)).map(|earlier| {
            Button::new("came-open")
                .label(back::OPEN_EARLIER)
                .outline()
                .disabled(!self.can_open_another())
                .on_click(cx.listener(move |this, _, _, cx| this.open_saved(&earlier, cx)))
        });
        let read = Button::new("came-ok")
            .label("OK")
            .accessibility_label("Put the note about going back away")
            .ghost()
            .on_click(cx.listener(|this, _, window, cx| this.stay(window, cx)));
        // Only the files come forward again, so the button says so beside
        // the one that opens the chat as it was.
        let undo = came.undo.as_ref().map(|_| {
            Button::new("came-undo")
                .label("Undo for files")
                .outline()
                .disabled(self.is_working() || self.leaving.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.undo_back(window, cx)))
        });
        let is_known = !matches!(came.undone, Some(Checked::Refused(_) | Checked::Unknown));
        let color = if went && is_known {
            palette.mute
        } else {
            palette.warn
        };
        Some(line_above(
            back::came(came),
            color,
            undo.into_iter().chain(open).chain([read]),
        ))
    }

    /// How far the runs of a turn are, or what they came to, with the ways
    /// to stop them and to look at them.
    fn runs_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let batch = self.runs.as_ref()?;
        let turn = batch.plan.turn.clone();
        let number = turns::number_of(&self.turns, &turn.to_string());
        let says = check::over_the_box(batch, number);
        let stop = check::stop_here(batch, &self.intents);
        let read = (!batch.is_out()).then(|| {
            Button::new("runs-read")
                .label("OK")
                .accessibility_label("Put the note about the runs away")
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.runs = None;
                    cx.notify();
                }))
        });
        let show = Button::new("runs-show")
            .label("Show")
            .accessibility_label("Show the runs")
            .outline()
            .on_click(cx.listener(move |this, _, window, cx| {
                let which = Which::Turn(turn.clone());
                this.turn_to(Front::Check, window, cx);
                this.intents.send(Intent::Check { which });
            }));
        Some(line_above(
            says,
            palette.mute,
            stop.into_iter().chain([show]).chain(read),
        ))
    }

    /// That the window went to the folder this chat was started in, with the
    /// way back.
    fn moved_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let from = self.from.as_ref()?;
        let home = chrome::home();
        let home = home.as_deref();
        let says = moved::said(from, &self.tools, home)?;
        let to = from.clone();
        let back = Button::new("moved-back")
            .label(moved::back(from, self.tools_folder(), home))
            .outline()
            .disabled(!self.can_open_another())
            .on_click(cx.listener(move |this, _, window, cx| this.go_in(to.clone(), window, cx)));
        let read = Button::new("moved-ok")
            .label("OK")
            .accessibility_label("Put the note about the folder away")
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| {
                this.from = None;
                cx.notify();
            }));
        Some(line_above(says, palette.warn, [back, read]))
    }

    /// The folder the tools work in, if there are any.
    fn tools_folder(&self) -> Option<&Path> {
        match &self.tools {
            Tools::On { folder, .. } => Some(folder),
            Tools::Off(_) => None,
        }
    }

    /// Why the chat is not open after it went back, with the way to try
    /// that again.
    fn not_reopened_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let why = self.not_reopened.as_ref()?;
        let again = Button::new("reopen")
            .label("Open it again")
            .outline()
            .disabled(self.is_working())
            .on_click(cx.listener(|this, _, _, _| this.intents.send(Intent::OpenAgain)));
        Some(line_above(back::not_opened(why), palette.warn, [again]))
    }

    /// That an engine starts for the chat that is on its way here. The person
    /// can go on in this one until then, or stay.
    fn leaving_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let folder = self.starts_in.as_ref()?;
        let stay = Button::new("leaving-stay")
            .label("Stay here")
            .tooltip("The other chat is not shown when it is there.")
            .outline()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(StaysHere)));
        let says = in_the_way::starts(folder, chrome::home().as_deref());
        Some(line_above(says, palette.mute, [stay]))
    }

    /// That another chat waits for an answer, with the way there.
    fn others_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let asking = self.others_that_ask();
        let names: Vec<&str> = asking.iter().map(|(_, name)| &**name).collect();
        let says = others::ask(&names)?;
        let (id, name) = asking.first().cloned()?;
        let there = Button::new("others-ask")
            .label("Go to it")
            .accessibility_label(format!("Go to the chat {name}, which needs an answer"))
            .tooltip("What runs in this chat goes on.")
            .outline()
            .disabled(!self.can_open_another())
            .on_click(cx.listener(move |this, _, _, cx| this.go_to(&id, cx)));
        Some(line_above(says, palette.warn, [there]))
    }

    /// That another chat works in the same folder while this one does. A
    /// call that nobody is asked about would not say so. A question says it
    /// itself, so the line waits until that is answered. A chat that waits
    /// for an answer has a line of its own, and one without tools changes
    /// nothing in the folder.
    fn beside_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        self.tools_folder()
            .filter(|_| self.first_asked().is_none())?;
        let asks = |held: &ConversationId| {
            let one = self.open_now.holding(held);
            one.is_some_and(|one| one.shows() == Stood::NeedsAnswer)
        };
        let to_say = self.work_beside.to_say().iter();
        let working: Vec<_> = to_say.filter(|held| !asks(held)).cloned().collect();
        let says = others::same_files(&self.names_of(&working))?;
        let read = Button::new("beside-read")
            .accessibility_label("Put the note about the other chats away")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.work_beside.put_away(&working);
                cx.notify();
            }));
        Some(note(says, read, palette))
    }

    /// That nobody answers in this chat any more, with the way on.
    fn failed_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        if !self.has_failed() {
            return None;
        }
        let way = Button::new("failed-again")
            .outline()
            .disabled(!self.can_open_another());
        let way = match self.listed().cloned() {
            Some(chat) => way
                .label("Open it again")
                .on_click(cx.listener(move |this, _, _, cx| this.open_saved(&chat, cx))),
            None => way
                .label("New chat")
                .on_click(cx.listener(|this, _, _, cx| this.new_chat(cx))),
        };
        Some(line_above(others::FAILED.to_owned(), palette.warn, [way]))
    }

    /// What there is to say of the model that was picked last, while this
    /// engine does not have it, with the ways out.
    fn again_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let (again, since) = self.again.as_ref()?;
        // One question at a time.
        if self.asking.is_some() || self.opening.is_some() || self.closing {
            return None;
        }
        let model = again.name();
        let menu = self.menu();
        let answering = menu.answering().map(|line| &line.offer);
        let instead = answering.map_or(&*self.answers.model, |offer| offer.name.as_str());
        let once_more = || {
            Button::new("again-try")
                .label("Try again")
                .accessibility_label(format!("Try again to get {model} ready"))
                .on_click(cx.listener(|this, _, _, cx| this.try_joining_again(cx)))
        };
        // A model that is gone cannot be tried again.
        let other = || match again.wanted() {
            Some(_) => once_more(),
            None => Button::new("again-other")
                .label("Pick another model")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.list_models();
                    cx.notify();
                })),
        };
        let stay = || {
            Button::new("again-stay")
                .label(format!("Stay with {instead}"))
                .tooltip("New chats start with it too.")
                .on_click(cx.listener(|this, _, _, cx| this.stay_with_what_answers(cx)))
        };
        let (said, color, ways) = match again.stands() {
            Joins::Joining if since.elapsed() < SAID_AFTER => return None,
            Joins::Joining => (
                format::joins_again(model),
                palette.mute,
                h_flex().child(stay().ghost().small()),
            ),
            Joins::FellBack(why) => (
                format::fell_back(model, why, instead),
                palette.warn,
                h_flex()
                    .child(other().outline().small())
                    .child(stay().ghost().small()),
            ),
            Joins::Asks(why) => {
                let elsewhere = Place::Away(models::UNLISTED.to_owned());
                let place = answering.map_or(&elsewhere, |offer| &offer.place);
                let asks = if again.is_left() {
                    format::gone_question
                } else {
                    format::fall_back_question
                };
                let said = asks(model, why, instead, place, self.turns.len());
                let send = Button::new("again-send")
                    .label("Send the chat there")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.fall_back(cx)));
                return Some(Self::question(
                    [said],
                    send,
                    other().outline().small(),
                    palette,
                ));
            }
        };
        // The engine's reasons run to several lines, so the ways out stand
        // under them.
        Some(
            v_flex()
                .flex_none()
                .mx(space::S7)
                .mb(space::S3)
                .gap(space::S2)
                .typeset(Type::SMALL)
                .text_color(color)
                .child(said)
                .child(ways.gap(space::S3)),
        )
    }

    /// Shows the earlier versions of a chat in the list, or puts them away.
    pub(super) fn unfold_versions(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        if !self.unfolded.remove(chat) {
            self.unfolded.insert(chat.clone());
        }
        cx.notify();
    }

    /// The field that finds a saved chat, with nothing typed in it.
    fn finding(window: &mut Window, cx: &mut Context<Self>) -> Finding {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(found::FIND));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.finding.rewind();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.open_found(window, cx),
                    _ => {}
                },
            );
        Finding {
            input,
            stop: Stop::new(cx),
            reveal: Reveal::default(),
            _events: events,
        }
    }

    /// What is typed to find a chat, and the chats it finds. `None` when
    /// nothing is typed.
    fn found(&self, cx: &App) -> Option<(SharedString, Found<'_>)> {
        let words = self.finding.words(cx)?;
        let found = Found::among(&self.saved.chats, self.open_chat.as_ref(), &words);
        Some((words, found))
    }

    /// Whether the field that finds a chat is there: it is when there is a
    /// chat beside the open one, and as long as something is typed.
    fn can_find(&self, cx: &App) -> bool {
        let open = self.open_chat.as_ref();
        self.saved.chats.iter().any(|chat| open != Some(&chat.id))
            || self.finding.words(cx).is_some()
    }

    /// Goes to the field that finds a saved chat. What was typed there is
    /// selected, so typing takes its place.
    fn find_chat(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_find(cx) {
            self.finding.input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    /// Clears the field that finds a chat, or goes back to the message box
    /// when nothing is typed in it.
    fn leave_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finding.input.read(cx).value().is_empty() {
            self.finding
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.finding.rewind();
            cx.notify();
        } else if self.front == Front::Chat {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        } else {
            self.back_to_the_chat(window, cx);
        }
    }

    /// Escape was pressed in the field that finds a chat, or on one of those
    /// it found. What was typed goes first, before anything the key closes
    /// elsewhere: with the keyboard on a chat that was found, it must not stop
    /// an answer.
    pub(super) fn leave_the_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let finds = self.finding.words(cx).is_some();
        if !finds || self.renaming.is_some() || self.confirming.is_some() {
            cx.propagate();
            return;
        }
        self.leave_finding(window, cx);
        let input = self.finding.input.clone();
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// A key went one `step` through the list of saved chats, which has these
    /// `lines`: from the list, or from the field while something is typed
    /// there.
    pub(super) fn step_saved(
        &mut self,
        lines: &[chat_lines::Line],
        step: chat_lines::Step,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let types = self.finding.is_focused(window, cx) && self.finding.words(cx).is_some();
        if !types && !self.finding.stop.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.finding.stop.at.step(lines, step);
        self.finding.reveal.show(found::AT_THE_KEYS);
        // The field is not to move its cursor for the same key.
        cx.stop_propagation();
        cx.notify();
    }

    /// The same in the earlier versions of the chat that is open, which stand
    /// under its card.
    pub(super) fn step_versions(
        &mut self,
        lines: &[chat_lines::Line],
        step: chat_lines::Step,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.versions.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.versions.at.step(lines, step);
        cx.notify();
    }

    /// Opens the chat the keys are at. The field keeps the keyboard, so
    /// pressing the key once more sends no message that is still written.
    fn open_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let marked = self.found(cx).and_then(|(_, found)| {
            let place = found.place(self.finding.stop.at.chat());
            found.chats.get(place).map(|chat| (*chat).clone())
        });
        let Some(chat) = marked else {
            return;
        };
        self.back_to_the_chat(window, cx);
        self.finding
            .input
            .update(cx, |input, cx| input.focus(window, cx));
        self.open_saved(&chat, cx);
    }

    /// The person picked how much the model reasons.
    pub(super) fn reason(&mut self, effort: Effort, cx: &mut Context<Self>) {
        // A pick of the person's own counts more than what a model costs.
        if let Some(handed) = &mut self.handed {
            handed.gave_up.effort = None;
        }
        self.intents.send(Intent::Reason { effort });
        cx.emit(Reasoning(effort));
    }

    /// The person leaves the temperature to the settings again.
    pub(super) fn leave_temperature(&mut self) {
        if let Some(handed) = &mut self.handed {
            handed.gave_up.temperature = None;
        }
        self.intents.send(Intent::Vary { temperature: None });
    }

    /// The question whether the chat may be left or sent somewhere new,
    /// with its two answers. Only its own buttons answer it, as with a
    /// question about a tool call.
    fn leave_question(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        if let Some(asked) = &self.opening {
            // A saved chat that was picked, before it is opened: where its
            // tools would work, where it would be sent, or both.
            let leaves = asked.leaves.as_ref();
            let (here, home) = (self.tools_folder(), chrome::home());
            let home = home.as_deref();
            let lost = match &asked.started {
                StartedIn::Lost(lost) => Some(lost),
                StartedIn::Here | StartedIn::Elsewhere(_) => None,
            };
            let is_back = (asked.was_lost && lost.is_none()).then(|| moved::BACK.to_owned());
            let folder = lost.map(|lost| moved::lost(lost, here, home));
            let moves = asked
                .started
                .elsewhere()
                .map(|to| moved::would_move(to, here, home));
            let last = asked.last.as_ref().and_then(models::place_of);
            let sent = leaves.map(|leaves| {
                format::open_question(
                    leaves.model.as_deref(),
                    &leaves.place,
                    &format::chat_name(&asked.listed),
                    last.as_ref(),
                )
            });
            let said = folder
                .into_iter()
                .flatten()
                .chain(is_back)
                .chain(moves)
                .chain(sent);
            let yes = match leaves {
                _ if lost.is_some() => moved::open_here(here, leaves.is_some(), home),
                Some(_) => "Send the chat there".to_owned(),
                None => "Open the chat".to_owned(),
            };
            let send = Button::new("open-send")
                .track_focus(&self.leave_focus)
                .label(yes)
                .small()
                .on_click(cx.listener(|this, _, window, cx| this.settle_opening(true, window, cx)));
            let stay = Button::new("open-stay")
                .label("Leave it closed")
                .outline()
                .small()
                .on_click(
                    cx.listener(|this, _, window, cx| this.settle_opening(false, window, cx)),
                );
            return Some(Self::question(said, send, stay, palette));
        }
        if self.closing {
            return Some(self.closing_question(palette, cx));
        }
        let question = self.asking.as_ref()?;
        let is_open = question.is_open(Instant::now());
        let NextModel { offer, means, .. } = match &question.picked {
            Picked::Model(next) => &**next,
            Picked::Agent(next) => return Some(self.agent_question(next, is_open, palette, cx)),
        };
        let menu = self.menu();
        let line = menu.line(&offer.provider);
        let restarts = line.is_some_and(|line| line.standing == Standing::Restart);
        let stops = restarts.then(|| self.kept_goes(cx)).flatten();
        let said = format::move_question(offer, *means, self.turns.len())
            .into_iter()
            .chain(stops);
        let yes = if means.elsewhere {
            "Send the chat there".to_owned()
        } else {
            format!("Go on with {}", offer.name)
        };
        let send = Button::new("leave-send")
            .track_focus(&self.leave_focus)
            .label(yes)
            .small()
            .disabled(!is_open)
            .on_click(cx.listener(|this, _, window, cx| this.settle(true, window, cx)));
        // With a model still on its way, a no is no word on which answers.
        let stays = if self.kept_for().is_some() && !self.is_kept_for(offer) {
            "Don't send it".to_owned()
        } else {
            format!("Stay with {}", self.answers.model)
        };
        let stay = Button::new("leave-stay")
            .label(stays)
            .outline()
            .small()
            .disabled(!is_open)
            .on_click(cx.listener(|this, _, window, cx| this.settle(false, window, cx)));
        Some(Self::question(said, send, stay, palette))
    }

    /// The question before the chat goes elsewhere for an agent.
    fn agent_question(
        &self,
        next: &NextAgent,
        is_open: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let send = Button::new("leave-send")
            .track_focus(&self.leave_focus)
            .label("Send the chat there")
            .small()
            .disabled(!is_open)
            .on_click(cx.listener(|this, _, window, cx| this.settle(true, window, cx)));
        let stay = Button::new("leave-stay")
            .label("Leave it as it is")
            .outline()
            .small()
            .disabled(!is_open)
            .on_click(cx.listener(|this, _, window, cx| this.settle(false, window, cx)));
        Self::question([next.question(self.turns.len())], send, stay, palette)
    }

    /// A question about leaving a chat or sending it somewhere, with its
    /// yes and its no.
    fn question(
        said: impl IntoIterator<Item = String>,
        send: Button,
        stay: Button,
        palette: Palette,
    ) -> Div {
        h_flex()
            .flex_none()
            .flex_wrap()
            .mx(space::S7)
            .mb(space::S3)
            .px(space::S4)
            .py(space::S3)
            .gap(space::S4)
            .justify_between()
            .rounded(size::RADIUS)
            .bg(palette.surf)
            .border_1()
            .border_color(palette.warn)
            .child(
                v_flex()
                    .min_w_0()
                    .gap(space::S1)
                    .typeset(Type::UI)
                    .children(said.into_iter().map(|line| div().child(line))),
            )
            .child(h_flex().flex_none().gap(space::S3).child(send).child(stay))
    }

    /// Whether the app may close, with what stops then.
    fn closing_question(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let leave = Button::new("closing-close")
            .track_focus(&self.leave_focus)
            .label("Close the app")
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.settle_closing(true, window, cx)));
        let stay = Button::new("closing-stay")
            .label("Stay here")
            .outline()
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.settle_closing(false, window, cx)));
        Self::question(self.stakes(cx).said(), leave, stay, palette)
    }

    /// The same under a page that is in front of the chat.
    fn closing_under_a_page(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        self.closes_on_a_page()
            .then(|| self.closing_question(palette, cx).mt(space::S3))
    }

    /// Whether the person is asked about closing while a page is in front.
    fn closes_on_a_page(&self) -> bool {
        self.closing && self.front != Front::Chat
    }

    /// The list of models and the effort levels, while it is open.
    fn models(
        &self,
        window: Pixels,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if !self.listing {
            return None;
        }
        let menu = self.menu();
        let home = chrome::home();
        let kept = self.settings.keeps_the_sign_in();
        let shown = Shown {
            ends_the_cap: menu.ends_the_sign_ins_cap(&self.caps, kept),
            menu: &menu,
            effort: self.answers.effort,
            temperature: self.answers.temperature,
            queued: self
                .queued
                .as_ref()
                .map(|waiting| waiting.provider.as_str()),
            untold: self
                .signed
                .as_ref()
                .and_then(AccountView::on_plan)
                .is_some_and(|who| who.untold),
            failed: turns::last_failure(&self.turns),
            home: home.as_deref(),
            ledger: self.running.ledger.as_deref(),
            spend: self.spend,
            more: &self.more,
            answers: &self.answers.provider,
            scrolled: &self.models_scroll,
            focus: &self.models_focus,
            window,
        };
        Some(picker::panel(&shown, palette, cx))
    }

    /// The list of whom the chat can run as, while it is open.
    fn whom(
        &self,
        window: Pixels,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let shown = choosing::Shown {
            chat: &self.of_the_chat,
            list: self.agents.read(cx).there_are().map(Arc::as_ref),
            there: &self.can_answer(),
            choosing: &self.whom,
            window,
        };
        self.whom.open.then(|| choosing::panel(&shown, palette, cx))
    }

    /// What answers, in one line: the model, then where it is from.
    fn using(&self) -> String {
        self.menu().answering().map_or_else(
            || self.answers.model.to_string(),
            |line| format::answering(&line.offer, &self.running, chrome::home().as_deref()),
        )
    }

    /// What an empty chat says about the model that will answer.
    fn start_note(&self) -> String {
        format::start_note(
            self.menu()
                .answering()
                .map_or(Origin::Setup, |line| line.offer.origin),
            self.saved.keeps,
        )
    }

    fn is_working(&self) -> bool {
        self.turns.last().is_some_and(Turn::is_live) || self.going_back
    }

    /// Marks how the chat stands, and tells the person what there is to
    /// tell.
    fn called(&mut self, calls: Calls, window: &mut Window, cx: &mut Context<Self>) {
        if calls.standing != self.calls.standing {
            window.set_window_title(&calling::title(calls.standing, &self.folder));
        }
        // Someone who came back in this very moment sees it for themself.
        if let Some(call) = calls.last.filter(|_| calls.last != self.calls.last)
            && !window.is_window_active()
        {
            calling::call(call.about, &self.folder, cx);
        }
        self.calls = calls;
        cx.notify();
    }

    /// Has the page that checks an answer show how far the chat is with it.
    /// Says whether a question was kept since.
    fn has_checked(
        &self,
        checking: Option<&Checking>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let turns = Rc::clone(&self.turns);
        self.check.update(cx, |page, cx| {
            let number = |turn: &TurnId| turns::number_of(&turns, &turn.to_string());
            page.take(checking, number, window, cx)
        })
    }

    /// Draws what the session published.
    fn show(&mut self, view: &ChatView, window: &mut Window, cx: &mut Context<Self>) {
        let was_working = self.is_working();
        let asked_before = self.first_asked();
        let turns: Rc<[Turn]> = turns::turns(view).into();
        let change = if self.reopened == view.opening {
            turns::Change::between(&self.turns, &turns)
        } else {
            // What came after the message is not in the chat any more, and
            // the person can still bring it back to the box.
            self.typed = (self.sent_here(), turns.len());
            self.aside.clear();
            self.reopened = view.opening;
            turns::Change::Replaced { count: turns.len() }
        };
        self.turns = turns;
        self.alone = Arc::clone(&view.alone);
        // The key that would answer the question before must not answer the
        // one that came in its place.
        if self.answer_focus.is_focused(window) && self.first_asked() != asked_before {
            self.focus_the_box(window, cx);
        }
        self.cut_short.clone_from(&view.leaving);
        self.answers = view.answers.clone();
        self.of_the_chat = view.settings.clone();
        self.caps = Arc::clone(&view.caps);
        self.spend = view.spend;
        self.unpriced = Arc::clone(&view.unpriced);
        self.remedies = Arc::clone(&view.remedies);
        self.sent_nothing = view.sent_nothing;
        self.stand_in.clone_from(&view.stand_in);
        self.sent.clone_from(&view.sent);
        self.room = view.room;
        self.checks = view.check.is_some();
        let looks = self.front == Front::Check;
        self.runs = runs_to_say(view.check.as_ref(), self.runs.as_deref(), looks);
        if self.has_checked(view.check.as_ref(), window, cx) {
            self.come_to_the_kept(cx);
        }
        self.records.clone_from(&view.records);
        if let (Some(searching), Some(typed)) = (&mut self.searching, &view.typed_elsewhere) {
            searching.hears(typed);
        }
        let card = self.follow_back(view, window, cx);
        // The rule about changes is the session's: the settings page can
        // change it while the engine runs.
        if let Some(changes) = view.changes {
            self.tools.rule(changes);
        }
        self.has_taken_over(cx);
        let ids = |queue: &Queue| -> Vec<EntryId> {
            let waiting = queue.waiting().iter();
            waiting.map(|message| message.id.clone()).collect()
        };
        // They may name pictures.
        if ids(&self.queue) != ids(&view.queue) {
            self.keep_soon(cx);
        }
        self.queue = view.queue.clone();
        self.hear_of_the_kept(view.unsent.trouble.as_ref());
        self.picking = view.choosing;
        self.not_made.clone_from(&view.not_made);
        self.hear_what_was_not_taken(view.not_taken.as_ref(), cx);
        self.make_room_for_the_question(window, cx);
        self.follow_the_guard(view);
        self.receive(window, cx);
        self.get_back(&view.returned, window, cx);
        self.drop_reasons(window, cx);
        let works = self.is_working();
        // A question says who else works in the folder, so it is higher then.
        let asks = self.turns.last().is_some_and(Turn::asks);
        let asks_anew = self.work_beside.follow(&view.others_at_work, works) && asks;
        if works != was_working {
            self.composer.update(cx, |composer, cx| {
                composer.set_placeholder(asks_for(works), window, cx);
            });
        }
        // The turn may have changed the file of the agent the chat runs as.
        if was_working && !works && self.of_the_chat.own.agent().is_some() {
            self.agents.read(cx).look();
        }
        // The answer has finished: the model picked meanwhile takes over.
        self.take_over_if_it_can(cx);
        if !self.is_working() {
            self.move_on(cx);
        }
        self.scroller.update(cx, |scroller, cx| match change {
            turns::Change::Replaced { count } => scroller.reset(count, cx),
            turns::Change::Grew { added, resized } => {
                if added > 0 {
                    let _ = scroller.append(added, cx);
                }
                for index in resized.into_iter().chain(card.resized) {
                    let _ = scroller.remeasure_items(index..index + 1, cx);
                }
                // What the card has to say may be out of sight: below the
                // window as it opens, above it once it is shorter.
                if let Some(index) = card.shown {
                    let _ = scroller.scroll_to_item(index, cx);
                }
            }
        });
        if let Some(last) = self.turns.len().checked_sub(1).filter(|_| asks_anew) {
            self.scroller.update(cx, |scroller, cx| {
                let _ = scroller.remeasure_items(last..last + 1, cx);
            });
        }
        cx.notify();
    }

    /// Moves the chat to the engine it goes on behind, once the session is
    /// ready for that.
    fn move_on(&mut self, cx: &mut Context<Self>) {
        if self.leaving.is_none() {
            return;
        }
        if !self.queue.is_handed_over() {
            // Asked again, in case a session that was started again since
            // never heard it. Asking twice does nothing more.
            self.intents.send(Intent::HandOver);
        } else if let Some(agreed) = self.leaving.take() {
            cx.emit(EngineNeeded(agreed));
        }
    }

    /// Sends what is typed: a question, or behind a `!` a command of the
    /// person's own, or what they say about a plan. While something runs a
    /// question or a command waits its turn. A `!` with no command behind it
    /// stays where it is. With nothing typed, the next
    /// message that is held goes.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // In a chat that failed nobody would get it.
        if self.leaving.is_some() || self.has_failed() {
            return;
        }
        let text = self.composer.read(cx).value();
        let sent = text.trim();
        if sent.is_empty() && self.beside.is_empty() {
            self.send_next(window, cx);
            return;
        }
        let about_a_plan = PlanWords::read(sent);
        let message = match about_a_plan {
            Some(PlanWords::First(message)) if self.can_plan() => message,
            Some(typed) => {
                self.do_about_a_plan(typed, window, cx);
                return;
            }
            None => sent,
        };
        let command = shell::command_in(message);
        if command == Some("") {
            return;
        }
        if command.is_none() && self.doubts_a_yes(message) {
            self.not_sent = Some(plan::TYPED_YES.to_owned());
            cx.notify();
            return;
        }
        // The person reads a project's skill before the model does.
        if command.is_none() && self.skills.asks_first(message) {
            self.not_sent = None;
            self.open_the_card_in_time(cx);
            return;
        }
        if command.is_none() && self.beside.has_to_wait() {
            cx.notify();
            return;
        }
        let pictures = match command {
            Some(_) => Vec::new(),
            None => self.take_pictures(cx),
        };
        self.recall.forget();
        self.not_sent = None;
        if self.not_kept.is_none() {
            self.of_the_kept = None;
        }
        self.has_read_about_models();
        self.from = None;
        let text = if about_a_plan.is_some() {
            // The message is held to it, for it is sent behind this.
            self.hold_to(Guard::PlanFirst);
            message.to_owned()
        } else {
            text.to_string()
        };
        // The list would cover what comes of the message.
        self.listing = false;
        self.whom.open = false;
        if !self.is_working() {
            self.show_the_end(cx);
        }
        // The message is not in the box any more by the time it waits.
        self.composer
            .update(cx, |composer, cx| composer.set_value("", window, cx));
        self.keep_soon(cx);
        self.keep_now(cx);
        self.intents.send(if pictures.is_empty() {
            Intent::Submit { text }
        } else {
            Intent::SubmitWith { text, pictures }
        });
    }

    /// Shows the end of the chat and follows it: what was sent, and what
    /// comes of it, arrives there.
    fn show_the_end(&self, cx: &mut Context<Self>) {
        self.scroller
            .update(cx, |scroller, cx| scroller.scroll_to_end(cx));
    }

    /// The first question that waits for the person's answer: one of the
    /// turn that runs, or else one that belongs to no turn.
    fn first_asked(&self) -> Option<Asked> {
        let of_the_turn = self.turns.last().and_then(turns::Turn::first_asked);
        of_the_turn.or_else(|| {
            let mut alone = self.alone.iter();
            alone.find_map(|call| call.asking().cloned().map(Asked::Call))
        })
    }

    /// The question `F6` leads to, of all that are on the screen.
    fn first_question(&self) -> Option<ToAnswer> {
        let leaving = self.opening.is_some() || self.closing || self.asking.is_some();
        let waiting = OnScreen {
            asked: self.first_asked(),
            leaving,
            skill: self.skills.asks(),
            file: self.file_asked.is_some(),
        };
        waiting.first()
    }

    /// Whether the keyboard is at the first answer of a question.
    fn is_at_an_answer(&self, window: &Window) -> bool {
        let file = self.file_asked.as_ref().map(|asked| &asked.focus);
        [&self.answer_focus, &self.leave_focus, &self.skill_focus]
            .into_iter()
            .chain(file)
            .any(|focus| focus.is_focused(window))
    }

    /// Takes the keyboard to the first answer of the question that waits,
    /// wherever the person is, and back to the message box from there. It
    /// answers nothing: that takes another key.
    fn go_to_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_on_a_page() {
            if self.leave_focus.is_focused(window) {
                self.focus_front(window, cx);
            } else {
                window.focus(&self.leave_focus, cx);
            }
            cx.notify();
            return;
        }
        // A question on the page in front is the one the person looks at.
        if self.front == Front::Agents
            && let Some(first) = self.agents.read(cx).first_answer()
            && !first.is_focused(window)
        {
            window.focus(&first, cx);
            cx.notify();
            return;
        }
        if self.front == Front::Projects
            && let Some(projects) = &self.projects
            && projects.update(cx, |projects, cx| projects.go_to_question(window, cx))
        {
            return;
        }
        self.back_to_the_chat(window, cx);
        self.leave_the_search(cx);
        let was_there = self.is_at_an_answer(window) || self.writing_no(window, cx).is_some();
        let Some(question) = self.first_question().filter(|_| !was_there) else {
            self.focus_the_box(window, cx);
            return;
        };
        self.listing = false;
        self.whom.open = false;
        let focus = match &question {
            // The field for what goes with a no stands in place of the
            // answers.
            ToAnswer::Answers(asked) => self.reasons.get(asked).map_or_else(
                || self.answer_focus.clone(),
                |reason| reason.input.focus_handle(cx),
            ),
            ToAnswer::Leaving => self.leave_focus.clone(),
            ToAnswer::Skill => self.skill_focus.clone(),
            ToAnswer::File => match &self.file_asked {
                Some(asked) => asked.focus.clone(),
                None => return,
            },
        };
        if matches!(question, ToAnswer::Answers(_))
            && self.turns.last().is_some_and(turns::Turn::asks)
        {
            self.show_the_end(cx);
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    /// What there is to read in front of the person: a page, the list of
    /// models, or the file a question is about.
    fn in_front_to_read(&self, cx: &App) -> Option<ScrollHandle> {
        match self.front {
            Front::Settings => Some(self.reveal.scrolled().clone()),
            Front::Help | Front::Sent => Some(self.page_scroll.clone()),
            Front::Check => Some(self.check.read(cx).reveal.scrolled().clone()),
            Front::Kept => {
                let kept = self.kept.as_ref()?;
                Some(kept.read(cx).reveal().scrolled().clone())
            }
            Front::Agents => Some(self.agents.read(cx).read_to().clone()),
            Front::Projects => {
                let projects = self.projects.as_ref()?;
                projects.read(cx).read_to(cx)
            }
            Front::Chat if self.listing => Some(self.models_scroll.clone()),
            Front::Chat if self.whom.open => Some(self.whom.scrolled.clone()),
            Front::Chat if self.skills.asks() => self.skills.read_to().cloned(),
            Front::Chat => self.file_asked.as_ref().map(|asked| asked.read.clone()),
        }
    }

    /// Goes a page `way` in what is in front, from wherever the keyboard is.
    /// With nothing there to read, the key is left to others.
    fn read_on(&self, way: Way, cx: &mut Context<Self>) {
        let Some(scrolled) = self.in_front_to_read(cx) else {
            cx.propagate();
            return;
        };
        scrolls::page(&scrolled, way);
        cx.stop_propagation();
        cx.notify();
    }

    /// Sends the next message that is held.
    pub(super) fn send_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() || self.leaving.is_some() || !self.queue.is_held() {
            return;
        }
        self.has_read_about_models();
        self.show_the_end(cx);
        self.intents.send(Intent::SendNext);
        // The button goes away with the press.
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    /// Asks the session for a message that waits. It may be sent before
    /// the session hears this, so the text is put in the box only when the
    /// session says that it has taken the message out.
    pub(super) fn take_back(
        &mut self,
        message: &EntryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.awaited.is_some() || self.leaving.is_some() {
            return;
        }
        self.awaited = Some(message.clone());
        self.intents.send(Intent::TakeBack {
            id: message.clone(),
        });
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Puts the message the person wanted back in the box, once the
    /// session has taken it out of the queue.
    fn receive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(awaited) = &self.awaited else {
            return;
        };
        let taken = self
            .queue
            .taken()
            .filter(|message| &message.id == awaited)
            .cloned();
        if let Some(message) = taken {
            self.awaited = None;
            self.recall.forget();
            let typed = self.composer.read(cx).value();
            self.write(&typed::joined(&message.text, &typed), window, cx);
            self.put_beside(Question::from(message).attached(), window, cx);
        } else if self
            .queue
            .waiting()
            .iter()
            .all(|message| &message.id != awaited)
            || self.queue.is_on_the_way(awaited)
        {
            // It has been sent, or is on its way into the answer.
            self.awaited = None;
        }
    }

    /// Puts the messages the chat did not take back in the box, in front of
    /// what the person typed since, and says why.
    fn get_back(&mut self, returned: &[Returned], window: &mut Window, cx: &mut Context<Self>) {
        let news = returned.get(self.given_back..).unwrap_or_default();
        let Some(last) = news.last() else {
            return;
        };
        self.given_back = returned.len();
        self.not_sent = Some(format::not_sent(&last.why));
        self.recall.forget();
        let typed = self.composer.read(cx).value().to_string();
        let text = news.iter().rev().fold(typed, |behind, returned| {
            typed::joined(&returned.text, &behind)
        });
        self.write(&text, window, cx);
        let pictures = news.iter().flat_map(|returned| returned.pictures.clone());
        self.put_beside(pictures.collect(), window, cx);
    }

    /// Puts the pictures of messages that came back before the others.
    fn put_beside(&mut self, pictures: Vec<Image>, window: &Window, cx: &mut Context<Self>) {
        let pictures = pictures.into_iter().map(Unsent::Ready).collect();
        self.put_pictures(pictures, true, window, cx);
    }

    /// Puts pictures beside the message box and has them looked at, which
    /// takes a while for a large one.
    fn put_pictures(
        &mut self,
        pictures: Vec<Unsent>,
        first: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        for (id, picture) in self.beside.put(pictures, first) {
            let looking = cx.background_spawn(async move { picture.look() });
            cx.spawn_in(window, async move |this, cx| {
                let looked = looking.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.has_looked(id, looked, window, cx);
                });
            })
            .detach();
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// The picture `id` beside the message box was looked at. A message
    /// that waited for it goes.
    fn has_looked(
        &mut self,
        id: usize,
        looked: Result<Looked, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let looked = match looked {
            Ok(looked) => Some(looked),
            Err(why) => {
                self.not_sent = Some(why);
                None
            }
        };
        if let Some(small) = looked.as_ref().and_then(|looked| looked.small.as_ref()) {
            small.claim_asset(cx);
        }
        let (goes, gone) = self.beside.looked(id, looked);
        if let Some(gone) = gone {
            gone.release_asset(cx);
        }
        if goes {
            self.submit(window, cx);
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// Takes in how the pictures in the answers stand.
    fn hang(&mut self, pictures: Pictures, cx: &mut Context<Self>) {
        let changed = self.hung.take(pictures, cx);
        if changed.is_empty() {
            return;
        }
        // A picture makes its turn taller.
        let has_changed = |turn: &Turn| changed.iter().any(|id| turn.has_answer(id));
        let turns = Rc::clone(&self.turns);
        self.scroller.update(cx, |scroller, cx| {
            for (index, _) in turns
                .iter()
                .enumerate()
                .filter(|(_, turn)| has_changed(turn))
            {
                let _ = scroller.remeasure_items(index..index + 1, cx);
            }
        });
        cx.notify();
    }

    /// Takes the pictures from beside the message box, to be sent.
    fn take_pictures(&mut self, cx: &mut App) -> Vec<Image> {
        let (pictures, drawn) = self.beside.take();
        for drawn in drawn {
            drawn.release_asset(cx);
        }
        pictures
    }

    /// The person takes a picture away again.
    pub(super) fn remove_picture(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(drawn) = self.beside.remove(id) {
            drawn.release_asset(cx);
        }
        // The button goes away with the press.
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        self.keep_soon(cx);
        cx.notify();
    }

    /// The pictures beside the message box, for the window after this one.
    pub(super) fn pictures_beside(&self) -> Vec<Unsent> {
        self.beside.unsent().collect()
    }

    /// Puts `text` in the message box, with the cursor behind it.
    fn write(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(text.to_owned());
        self.composer.update(cx, |composer, cx| {
            composer.set_value(text, window, cx);
            let end = composer.value().len();
            composer.set_selections(vec![(end..end, false)], cx);
        });
        let composer = self.composer.read(cx);
        if let Some(files) = &mut self.picks {
            files.put_there(&composer.value(), composer.cursor());
        }
        self.skills.put_there(&composer.value());
        self.keep_soon(cx);
        cx.notify();
    }

    /// The text or the cursor of the message box may have changed: a list
    /// of files or of skills opens, follows what is typed, or closes.
    fn follow_the_cursor(&mut self, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx);
        let (text, cursor) = (composer.value(), composer.cursor());
        let skills = self.skills.follow(&text);
        let files = self.picks.as_mut();
        if files.is_some_and(|files| files.follow(&text, cursor)) || skills {
            cx.notify();
        }
    }

    /// Shows the files that were found, and does what a key asked for that
    /// was faster than they were.
    fn show_files(&mut self, found: FilesFound, window: &mut Window, cx: &mut Context<Self>) {
        match self.picks.as_mut().and_then(|files| files.found(found)) {
            Some((Pick::Put(put), _)) => self.put_file(put, window, cx),
            Some((Pick::Nothing, true)) => self.submit(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Enter or Tab was pressed in the message box, before the box has seen
    /// it. While skills or files are listed it picks one. Behind one that
    /// is written out already, and where none fits, it does what it always
    /// does: Enter `sends` the message.
    fn pick_by_key(&mut self, sends: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick_skill(None, sends, window, cx) || self.pick_file(None, sends, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Puts the name of the skill at `place` of the list in the message, or
    /// of the chosen one. `sends` is whether the key for it sends the
    /// message where there is none. Whether one is picked.
    pub(super) fn pick_skill(
        &mut self,
        place: Option<usize>,
        sends: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(call) = self.skills.pick(place, sends) else {
            return false;
        };
        self.write(&call, window, cx);
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        true
    }

    /// The skills changed: a look found something else than before, or an
    /// answer of the person's was kept, or not. The message that waited for
    /// it goes.
    fn show_skills(&mut self, view: SkillsView, window: &mut Window, cx: &mut Context<Self>) {
        let asked_before = self.skills.asks_about().cloned();
        let then = self.skills.show(view);
        if self.skill_focus.is_focused(window) && self.skills.asks_about() != asked_before.as_ref()
        {
            self.focus_the_box(window, cx);
        }
        match then {
            Some(Then::Send(name)) => {
                let typed = self.composer.read(cx).value();
                let message = plan_first::message_in(&typed);
                if self.skills.starts(message, &name) {
                    self.submit(window, cx);
                }
            }
            Some(Then::Keep(name)) => self.not_sent = Some(format::skill_is_left_out(&name)),
            None => {}
        }
        self.open_the_card_in_time(cx);
    }

    /// Draws now, and once more when the card about a skill can be
    /// answered.
    fn open_the_card_in_time(&self, cx: &mut Context<Self>) {
        cx.notify();
        if self.skills.asks() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OPENS_AFTER).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// The person answered about the project's skill they are shown.
    pub(super) fn answer_about_skill(
        &mut self,
        answer: FileAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skills.answer(answer);
        // The button goes away with the press.
        self.focus_the_box(window, cx);
        cx.notify();
    }

    /// The person decides about the skill later. The message stays.
    pub(super) fn put_off_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skills.put_off();
        // The button goes away with the press.
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    /// The person wants to look at a project's skill that is not in use:
    /// the chat asks about it, so the window goes back there.
    pub(super) fn ask_again_about_skill(
        &mut self,
        shown: &FileShown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skills.ask_again(shown);
        self.back_to_the_chat(window, cx);
        self.open_the_card_in_time(cx);
    }

    /// The person wants a project's skill left out from now on.
    pub(super) fn leave_out_skill(&mut self, shown: FileShown, cx: &mut Context<Self>) {
        self.skills.leave_out(shown);
        cx.notify();
    }

    /// Puts the file at `place` of the list in the message, or the chosen
    /// one. `sends` is whether the key for it sends the message where there
    /// is none. Whether a file is picked, now or as soon as it is found.
    pub(super) fn pick_file(
        &mut self,
        place: Option<usize>,
        sends: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pick = self.picks.as_mut().map(|files| files.pick(place, sends));
        match pick {
            Some(Pick::Put(put)) => {
                self.put_file(put, window, cx);
                true
            }
            Some(Pick::Waits) => true,
            _ => false,
        }
    }

    fn put_file(&self, put: Put, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| {
            composer.set_selections(vec![(put.range, false)], cx);
            composer.replace(put.text, window, cx);
            composer.set_selections(vec![(put.cursor..put.cursor, false)], cx);
            composer.focus(window, cx);
        });
    }

    /// Something is about to be pasted into the message box, before the box
    /// has seen it. Text is put there by the box. Files that were copied are
    /// what they would be if they were dropped.
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        match Pasted::of(item) {
            Pasted::Text => {
                if let Some(files) = &mut self.picks {
                    files.pasting();
                }
                let [(selected, _)] = &self.composer.read(cx).selections()[..] else {
                    return;
                };
                let at = selected.start;
                cx.defer_in(window, move |this, window, cx| {
                    this.look_at_paste(at, window, cx);
                });
            }
            Pasted::Files(files) => {
                cx.stop_propagation();
                self.drop_files(&files, window, cx);
            }
            Pasted::Pictures(pictures) => {
                cx.stop_propagation();
                self.not_sent = None;
                let pictures = pictures.into_iter().map(|it| Unsent::Raw(Arc::new(it)));
                self.put_pictures(pictures.collect(), false, window, cx);
            }
            Pasted::Nothing => {}
        }
    }

    /// Files are dragged over the window. After a key was pressed gpui takes
    /// nothing to be under the pointer until it moves, and a drag from
    /// another window doesn't count as that. A message that was just typed
    /// could then be given no file, so the drag is made to count.
    fn files_are_over(
        &mut self,
        dragged: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.last_input_was_keyboard() {
            let moved = PlatformInput::MouseMove(dragged.event.clone());
            window.defer(cx, move |window, cx| {
                window.dispatch_event(moved, cx);
            });
        }
    }

    /// Puts the paths of `dropped` in the message box, where its cursor is.
    fn drop_files(&mut self, dropped: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if let Some(files) = &mut self.picks {
            files.pasting();
        }
        let at = self.composer.update(cx, |composer, cx| {
            let text = composer.value();
            let selected = composer.selections().into_iter().next();
            let selected = selected.map_or(0..0, |(selected, _)| selected);
            let before = text.get(..selected.start).unwrap_or_default();
            let in_command = shell::command_in(text.trim()).is_some();
            let written = drops::written(dropped, before, in_command);
            let at = selected.start + written.len() - written.trim_start().len();
            composer.set_selections(vec![(selected, false)], cx);
            composer.replace(written, window, cx);
            composer.focus(window, cx);
            at
        });
        self.look_at_paste(at, window, cx);
    }

    /// What was pasted or dropped stands in the message box from byte `at` to
    /// the cursor. Asks the engine about it if it may be pictures. In a
    /// command a path is a path.
    fn look_at_paste(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx);
        let text = composer.value();
        if shell::command_in(text.trim()).is_some() {
            return;
        }
        let pasted = text.get(at..composer.cursor()).unwrap_or_default();
        if let Some(paste) = ReadPaste::new(pasted) {
            self.ask_about(Some(at), paste, window, cx);
        }
    }

    /// Asks the engine whether `paste` is of pictures. They may be sent from
    /// then on, and where the paste stands in the box a mention takes its
    /// place.
    fn ask_about(
        &mut self,
        at: Option<usize>,
        paste: ReadPaste,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(files) = &mut self.picks else {
            return;
        };
        let reading = files.ask_about(at, paste.clone());
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let composer = this.composer.read(cx);
                let (text, cursor) = (composer.value(), composer.cursor());
                let Some(files) = &mut this.picks else {
                    return;
                };
                let put = match read {
                    Some(read) => files.drops.read(&read, &text, cursor),
                    None => {
                        files.drops.unanswered(&paste);
                        None
                    }
                };
                if let Some(put) = put {
                    files.pasting();
                    this.put_file(put, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What the person dropped or pasted of the pictures `text` names.
    pub(super) fn dropped_in(&self, text: &str) -> Vec<(Option<usize>, ReadPaste)> {
        let files = self.picks.as_ref();
        let named = files.map_or_else(Vec::new, |files| files.drops.named_in(text));
        named.into_iter().map(|paste| (None, paste)).collect()
    }

    /// The chat that is open, as what is written in it is kept. One that
    /// is not in the list and won't be can't be gone back to, so its words
    /// go on to the next new chat.
    pub(super) fn written_in(&self) -> WrittenIn {
        let open = self.open_chat.clone();
        open.filter(|_| self.listed().is_some() || self.cut_short.is_some())
    }

    /// Everything the person wrote in this chat that was not sent: the
    /// messages that wait, and what stands in the message box.
    pub(super) fn unsaid(&self, cx: &App) -> Unsaid {
        let in_the_box = self.in_the_box(cx);
        let waits = self.what_waits(String::new());
        let waiting = waits.pictures.into_iter().map(Unsent::Ready);
        Unsaid {
            text: typed::joined(&waits.text, &in_the_box.text),
            pictures: waiting.chain(in_the_box.pictures).collect(),
            ..in_the_box
        }
    }

    /// What stands in the message box alone. The pictures that the messages
    /// that wait name are with it: only the window knows which those are.
    pub(super) fn in_the_box(&self, cx: &App) -> Unsaid {
        let text = self.draft(cx);
        let files = self.picks.as_ref();
        Unsaid {
            dropped: self.dropped_in(&self.what_waits(text.clone()).text),
            text,
            mentions: files.map_or_else(Vec::new, |files| files.drops.mentions()),
            pictures: self.beside.unsent().collect(),
            names: self.names_from_before(),
            folder: self.tools_folder().map(Path::to_path_buf),
        }
    }

    /// The messages that wait, with `behind` after them.
    fn what_waits(&self, behind: String) -> input::Unsent {
        typed::with_waiting(self.queue.waiting(), input::Unsent::new(behind))
    }

    /// What is written here changed: the engine keeps it in a moment, so
    /// that it is there again after the app was closed.
    fn keep_soon(&mut self, cx: &Context<Self>) {
        let pictures = !self.beside.is_empty();
        let Some(wait) = self.keep.changed(pictures) else {
            return;
        };
        self.keep.waits(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.keep_now(cx));
        }));
    }

    /// Has the engine keep what changed since it did last, if anything.
    fn keep_now(&mut self, cx: &App) {
        if !self.keep.is_due() {
            return;
        }
        // The chat itself knows what waits, and keeps that before this.
        let unsent = Box::new(self.in_the_box(cx).into_kept());
        if self.keep.tells(unsent.is_empty()) {
            self.intents.send(Intent::Written { unsent });
        }
    }

    /// Takes in why what is written is not kept, or that it is.
    fn hear_of_the_kept(&mut self, trouble: Option<&Arc<str>>) {
        if self.not_kept.as_ref() == trouble {
            return;
        }
        self.not_kept = trouble.cloned();
        self.of_the_kept = trouble.map(|why| OfTheKept {
            says: check::sentence(why),
            amiss: true,
        });
    }

    /// What there is to say about words that were kept, with the way to put
    /// the line away.
    fn kept_words_note(&self, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let ok = Button::new("kept-words-ok")
            .accessibility_label("Put the note about what you had not sent away")
            .on_click(cx.listener(|this, _, _, cx| {
                this.of_the_kept = None;
                cx.notify();
            }));
        let OfTheKept { says, amiss } = self.of_the_kept.clone()?;
        let color = if amiss { palette.warn } else { palette.mute };
        Some(line_above(says, color, [ok.label("OK").ghost()]))
    }

    /// The other chats in which something waits that was not sent: what the
    /// window has put by, and what the engine kept. What it kept of the
    /// chats that were open since is known better by now: what waited in one
    /// may have been sent.
    fn waits_elsewhere(&self) -> HashSet<WrittenIn> {
        let chats = self.saved.chats.iter();
        let kept = chats.filter(|chat| {
            let waits = self.open_now.has_waiting(&chat.id);
            waits.unwrap_or_else(|| self.kept_of.contains(&chat.conversation))
        });
        let kept = kept.map(|chat| Some(chat.id.clone()));
        self.waits_in.iter().cloned().chain(kept).collect()
    }

    /// What the draft names of the folder the window was in before.
    pub(super) fn names_from_before(&self) -> Vec<String> {
        self.names.clone()
    }

    /// Where the window was before it went to this chat's folder, until the
    /// person has read that.
    pub(super) fn came_from(&self) -> Option<Folder> {
        self.from.clone()
    }

    /// What is typed and not sent.
    pub(super) fn draft(&self, cx: &App) -> String {
        self.composer.read(cx).value().to_string()
    }

    /// Up or Down was pressed in the message box, before the box has seen
    /// it. Up in an empty box takes the last message that waits back.
    /// While skills or files are listed it goes through them.
    /// Anything else is the box's, which moves its cursor. Where there is
    /// no line to move to, the key goes through the earlier messages.
    fn step(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        if self.awaited.is_some() {
            cx.stop_propagation();
            return;
        }
        if self.skills.step(way) || self.picks.as_mut().is_some_and(|files| files.step(way)) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let composer = self.composer.read(cx);
        if way == Way::Up
            && composer.value().is_empty()
            && let Some(last) = self.queue.waiting().last().map(|last| last.id.clone())
            && !self.queue.is_on_the_way(&last)
        {
            cx.stop_propagation();
            self.take_back(&last, window, cx);
            return;
        }
        let before = composer.selections();
        cx.defer_in(window, move |this, window, cx| {
            if this.composer.read(cx).selections() == before {
                this.bring_back(way, window, cx);
            }
        });
    }

    /// What the person sent in this chat, the oldest first, also what came
    /// after a message the chat went back to.
    pub(super) fn sent_here(&self) -> Vec<Arc<str>> {
        searching::with_aside(self.really_sent(), &self.aside)
    }

    /// The same without what was only written and then put aside.
    fn really_sent(&self) -> Vec<Arc<str>> {
        let (typed, known) = &self.typed;
        let since = self.turns.get(*known..).unwrap_or_default();
        sent_list(typed.iter().cloned().chain(turns::sent(since)))
    }

    /// Begins to look for an earlier message, or goes to the one before the
    /// one that is shown.
    fn find_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(searching) = &mut self.searching {
            searching.older();
            cx.notify();
            return;
        }
        self.back_to_the_chat(window, cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(searching::FIND));
        let events = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    if let Some(searching) = &mut this.searching {
                        searching.typed(&text);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.take_found(window, cx),
                _ => {}
            },
        );
        let folder = self.tools_folder().map(Path::to_string_lossy);
        let chats = &self.saved.chats;
        let open = chats
            .iter()
            .find(|chat| self.open_chat.as_ref() == Some(&chat.id))
            .map(|chat| &chat.conversation);
        let others = chats_searched(chats.iter(), open, folder.as_deref(), |chat| (*chat).into());
        let searching = Searching::new(input.clone(), &self.sent_here(), &others, events);
        self.intents.send(Intent::ReadTyped {
            of: searching.looks_in(),
        });
        self.searching = Some(searching);
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Ends the search. The message box is as it was before.
    fn leave_the_search(&mut self, cx: &mut Context<Self>) {
        if self.searching.take().is_some() {
            self.intents.send(Intent::ReadTyped { of: Vec::new() });
            cx.notify();
        }
    }

    /// Goes to the message before the one that is shown, or to the one
    /// after it.
    pub(super) fn step_search(&mut self, way: Way, cx: &mut Context<Self>) {
        if let Some(searching) = &mut self.searching {
            match way {
                Way::Up => searching.older(),
                Way::Down => searching.newer(),
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Puts the message that was found in the box. Sending it is up to the
    /// person, and what they were writing is one Up away.
    pub(super) fn take_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.searching.as_ref().and_then(Searching::found) else {
            return;
        };
        self.leave_the_search(cx);
        let written = self.composer.read(cx).value();
        if !written.trim().is_empty() {
            let sent = self.really_sent().len();
            self.aside.push((sent, Arc::from(written.as_ref())));
        }
        self.recall.forget();
        self.write(&text, window, cx);
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Puts an earlier message in the box, or what was being written
    /// before the first of them.
    fn bring_back(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let sent = self.sent_here();
        let text = match way {
            Way::Up => self
                .recall
                .older(&sent, &self.composer.read(cx).value())
                .map(str::to_owned),
            Way::Down => self.recall.newer(&sent),
        };
        if let Some(text) = text {
            self.write(&text, window, cx);
        }
    }

    /// Puts the last question to the model again. What is typed in the
    /// message box stays there.
    pub(super) fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() || self.leaving.is_some() {
            return;
        }
        self.has_read_about_models();
        self.intents.send(Intent::Retry);
        // The button goes away with the press.
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Takes over what the session says of going back.
    fn follow_back(
        &mut self,
        view: &ChatView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CardMoved {
        self.goes_back = goes_back(view);
        self.going_back = view.is_putting_back();
        self.not_reopened = match &view.again {
            opening::Again::Failed(why) => Some(Arc::clone(why)),
            _ => None,
        };
        let is_news = |came: &&Came| self.came.as_ref().is_none_or(|it| it.at != came.at);
        let news = view.came.as_ref().filter(is_news);
        if let Some(came) = news.filter(|came| matches!(came.went, Went::Back(_))) {
            // The message is the person's to change and send again.
            let typed = self.composer.read(cx).value();
            let text = typed::joined(&came.message, &typed);
            self.recall.forget();
            self.write(&text, window, cx);
            self.put_beside(came.pictures.clone(), window, cx);
        }
        self.came.clone_from(&view.came);
        if self.back.as_deref() == view.back.as_ref() {
            return CardMoved::default();
        }
        let next = view.back.clone().map(Rc::new);
        let before = std::mem::replace(&mut self.back, next);
        // A mark is about the list it was made on.
        self.marked.clear();
        let turn = |back: &Rc<Back>| {
            self.turns
                .iter()
                .position(|turn| turn.question.as_ref().is_some_and(|row| row.id == back.at))
        };
        let changed = [before.as_ref(), self.back.as_ref()];
        CardMoved {
            resized: changed.into_iter().flatten().filter_map(turn).collect(),
            shown: self
                .back
                .as_ref()
                .filter(|back| !matches!(back.stands, Checked::Looking | Checked::Going))
                .and_then(turn),
        }
    }

    /// Shows what going back to before a message would do.
    pub(super) fn go_back(&mut self, at: EntryId, _: &mut Window, _: &mut Context<Self>) {
        if !self.is_working() && self.leaving.is_none() {
            self.intents.send(Intent::GoBack { at });
        }
    }

    /// Marks a file that somebody else changed to go back too, or takes the
    /// mark away.
    pub(super) fn mark(&mut self, path: &Path, turn: usize, cx: &mut Context<Self>) {
        let before = self.marked.len();
        self.marked.retain(|marked| marked != path);
        if self.marked.len() == before {
            self.marked.push(path.to_owned());
        }
        self.resized(Some(turn), cx);
    }

    /// Has the chat go on from before the message, and leaves the files.
    /// Only the card's own button gets here.
    pub(super) fn take_the_chat_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() || self.leaving.is_some() {
            return;
        }
        self.intents.send(Intent::TakeTheChatBack);
        self.focus_the_box(window, cx);
    }

    /// Puts the files back, as the card says, and has the chat follow them
    /// if the person picked that. Only the card's own buttons get here.
    pub(super) fn put_back(
        &mut self,
        and_the_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_working() || self.leaving.is_some() {
            return;
        }
        let also = self.marked.clone();
        self.intents.send(Intent::PutBack { also, and_the_chat });
        self.focus_the_box(window, cx);
    }

    /// Undoes the last going back.
    pub(super) fn undo_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() || self.leaving.is_some() {
            return;
        }
        self.intents.send(Intent::Undo);
        self.focus_the_box(window, cx);
    }

    /// Closes the card about going back, and the line about the last one.
    pub(super) fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.intents.send(Intent::Stay);
        self.focus_the_box(window, cx);
    }

    /// The button that was pressed goes away with the press.
    fn focus_the_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Opens a tool call, or closes it again.
    pub(super) fn toggle(&mut self, call: CallKey, turn: Option<usize>, cx: &mut Context<Self>) {
        if !self.opened.remove(&call) {
            self.opened.insert(call);
        }
        self.resized(turn, cx);
    }

    /// Shows all of a tool call's long parts, or shortens them again.
    pub(super) fn unfold(&mut self, call: CallKey, turn: Option<usize>, cx: &mut Context<Self>) {
        if !self.whole.remove(&call) {
            self.whole.insert(call);
        }
        self.resized(turn, cx);
    }

    /// A turn is drawn taller or shorter than it was. `None` is for what
    /// stands outside the transcript, which nobody has to measure.
    fn resized(&mut self, turn: Option<usize>, cx: &mut Context<Self>) {
        if let Some(index) = turn.and_then(|turn| turn.checked_sub(1)) {
            self.scroller.update(cx, |scroller, cx| {
                let _ = scroller.remeasure_items(index..index + 1, cx);
            });
        }
        cx.notify();
    }

    /// Sends the person's answer to the question it was given for. Only
    /// pressing one of the question's own buttons gets here. Nothing typed
    /// in the message box answers a question: Enter there sends a message
    /// or does nothing. The buttons can be reached with Tab and pressed
    /// from the keyboard, which is as deliberate as a click, and no button
    /// has the focus when a question appears.
    pub(super) fn answer(
        &mut self,
        approval: ApprovalId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.intents.send(Intent::Answer { approval, answer });
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Opens the field for what goes with a no, on the card of the
    /// question it answers.
    pub(super) fn write_no(
        &mut self,
        asked: Asked,
        about: &About,
        turn: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder(about.placeholder())
                .submit_on_enter(true)
        });
        let answers = asked.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send_no(&answers, window, cx),
                // The field grows with what is typed.
                InputEvent::Change => this.resized(turn, cx),
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        let reason = Reason {
            turn,
            input,
            _events: events,
        };
        self.reasons.insert(asked, reason);
        self.resized(turn, cx);
    }

    /// Answers no with what was written. Nothing written is a plain no.
    pub(super) fn send_no(&mut self, asked: &Asked, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reason) = self.reasons.get(asked) else {
            return;
        };
        let words = reason.input.read(cx).value();
        if !reason::fits(&words) {
            return;
        }
        let turn = reason.turn;
        self.reasons.remove(asked);
        match asked.clone() {
            Asked::Call(approval) => {
                self.answer(approval, Answer::no_saying(&words), window, cx);
            }
            Asked::Setting(proposal) => {
                self.judge(proposal, Verdict::no_saying(&words), window, cx);
            }
        }
        self.resized(turn, cx);
    }

    /// Goes back to the answers. What was written is dropped, and the
    /// question stays.
    pub(super) fn leave_no(&mut self, asked: &Asked, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(reason) = self.reasons.remove(asked) {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
            self.resized(reason.turn, cx);
        }
    }

    /// The question whose field has the keyboard.
    fn writing_no(&self, window: &Window, cx: &App) -> Option<Asked> {
        self.reasons
            .iter()
            .find(|(_, reason)| reason.input.focus_handle(cx).is_focused(window))
            .map(|(asked, _)| asked.clone())
    }

    /// Puts away the fields of questions that are no longer up. Words
    /// nobody waits for go to the message box, if nothing is in it.
    fn drop_reasons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let turns = Rc::clone(&self.turns);
        let alone = Arc::clone(&self.alone);
        let last = turns.last();
        let up = |asked: &Asked| match asked {
            Asked::Call(approval) => {
                last.is_some_and(|turn| turn.puts(approval))
                    || alone.iter().any(|call| call.asking() == Some(approval))
            }
            Asked::Setting(proposal) => last.is_some_and(|turn| turn.proposes(proposal)),
        };
        let gone: Vec<Reason> = self
            .reasons
            .extract_if(|asked, _| !up(asked))
            .map(|(_, reason)| reason)
            .collect();
        for reason in gone {
            let had_keyboard = reason.input.focus_handle(cx).is_focused(window);
            let words = reason.input.read(cx).value();
            if let Some(words) = reason::kept(&words, &self.draft(cx)) {
                self.write(words, window, cx);
            }
            if had_keyboard {
                self.composer
                    .update(cx, |composer, cx| composer.focus(window, cx));
            }
        }
    }

    /// The open fields for what goes with a no, as the cards draw them.
    fn written(&self, cx: &App) -> reason::Reasons {
        self.reasons
            .iter()
            .map(|(asked, reason)| {
                let written = Written {
                    input: reason.input.clone(),
                    too_many: Answer::too_many(&reason.input.read(cx).value()),
                };
                (asked.clone(), written)
            })
            .collect()
    }

    /// Sends the person's answer to the change of a setting the model
    /// proposed. Like [`Self::answer`], only the card's own buttons get
    /// here.
    pub(super) fn judge(
        &mut self,
        proposal: ProposalId,
        verdict: Verdict,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.intents.send(Intent::Judge { proposal, verdict });
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// How much the chat asks the model to reason.
    pub(super) const fn effort(&self) -> Effort {
        self.answers.effort
    }

    /// The Stop button was pressed.
    fn stop_answer(&self) {
        self.intents.send(Intent::Stop);
    }

    /// Escape was pressed. It closes the topmost thing that is open, and
    /// stops the answer only when nothing lies over it.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closes_on_a_page() {
            self.settle_closing(false, window, cx);
            return;
        }
        let topmost = Layer::topmost(|layer| self.is_open(layer, window, cx));
        let Some(layer) = topmost else {
            cx.propagate();
            return;
        };
        match layer {
            Layer::Finding => self.leave_finding(window, cx),
            Layer::Search => {
                self.leave_the_search(cx);
                self.focus_the_box(window, cx);
            }
            Layer::Rename => {
                self.renaming = None;
                self.focus_front(window, cx);
            }
            Layer::Delete => self.keep(window, cx),
            Layer::SettingsFind => self.leave_settings_find(window, cx),
            Layer::SettingBegun => self.leave_what_was_begun(window, cx),
            Layer::AgentBegun => {
                self.agents
                    .update(cx, |agents, cx| agents.step_back(window, cx));
            }
            Layer::ProjectBegun => {
                if let Some(projects) = &self.projects {
                    projects.update(cx, |projects, cx| projects.step_back(window, cx));
                }
            }
            Layer::Page => self.back_to_the_chat(window, cx),
            Layer::Reason => {
                if let Some(asked) = self.writing_no(window, cx) {
                    self.leave_no(&asked, window, cx);
                }
            }
            Layer::Typed => {
                if !self.skills.close()
                    && let Some(files) = &mut self.picks
                {
                    files.close();
                }
            }
            Layer::Skill => self.put_off_skill(window, cx),
            Layer::Models => {
                self.close_the_lists(window, cx);
                self.focus_the_box(window, cx);
            }
            Layer::Leaving => self.stay_in_the_chat(window, cx),
            Layer::Back => self.stay(window, cx),
            Layer::Answer => self.stop_answer(),
        }
        cx.notify();
    }

    /// Whether there is something in this layer to close.
    fn is_open(&self, layer: Layer, window: &Window, cx: &App) -> bool {
        match layer {
            Layer::Finding => self.finding.is_focused(window, cx),
            Layer::Search => self.searching.is_some(),
            Layer::Rename => self.renaming.is_some(),
            Layer::Delete => self.confirming.is_some(),
            // The field has the keyboard, or something is typed in it and
            // nothing else on the page was begun.
            Layer::SettingsFind => {
                self.front == Front::Settings
                    && (self.settings_find.is_focused(window, cx)
                        || (self.settings_find.query(cx).is_some()
                            && self.begun_in_view(cx).is_none()))
            }
            Layer::SettingBegun => {
                self.front == Front::Settings && self.begun_in_view(cx).is_some()
            }
            Layer::AgentBegun => self.front == Front::Agents && self.agents.read(cx).has_begun(),
            Layer::ProjectBegun => {
                let projects = self.projects.as_ref();
                self.front == Front::Projects
                    && projects.is_some_and(|projects| projects.read(cx).has_begun())
            }
            Layer::Page => self.front != Front::Chat,
            Layer::Reason => self.writing_no(window, cx).is_some(),
            Layer::Typed => {
                self.skills.lists()
                    || self
                        .picks
                        .as_ref()
                        .is_some_and(|files| files.list().is_some())
            }
            Layer::Skill => self.skills.asks(),
            Layer::Models => self.listing || self.whom.open,
            Layer::Leaving => self.opening.is_some() || self.closing || self.asking.is_some(),
            Layer::Back => self.back.is_some(),
            Layer::Answer => self.is_working(),
        }
    }

    /// What `Esc` closes on the settings page before the page: only what is
    /// on the screen.
    fn begun_in_view(&self, cx: &App) -> Option<Begun> {
        let editing = self.editing.as_ref().map(|editing| &editing.key);
        let value = editing.or(self.choosing.as_ref());
        let facts = self.facts.as_ref();
        let open = sections::Open {
            word: self.held_setting(),
            value: value.and_then(|key| self.setting(key)),
            fact: facts.is_some_and(|facts| facts.read(cx).has_begun()),
        };
        open.topmost(&self.settings_in_view(cx))
    }

    /// Closes what was begun on the settings page and is on the screen. The
    /// page stays open.
    fn leave_what_was_begun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.begun_in_view(cx) {
            Some(Begun::Word) => self.leave_held(window, cx),
            Some(Begun::Value) => self.keep_setting(window, cx),
            Some(Begun::Fact) => {
                if let Some(facts) = &self.facts {
                    facts.update(cx, |facts, cx| facts.leave_what_was_begun(window, cx));
                }
            }
            None => {}
        }
    }

    /// Says no to the question that stands over the message box: the chat
    /// is not left and not sent anywhere.
    fn stay_in_the_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            self.settle_opening(false, window, cx);
        } else if self.closing {
            self.settle_closing(false, window, cx);
        } else {
            self.settle(false, window, cx);
        }
    }

    /// The person closes the window. Asks first when that would stop
    /// something, here or in another chat.
    fn ask_to_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.within.is_none() || !self.stakes(cx).asks() {
            self.close(cx);
            return;
        }
        // The question stands at the foot of whatever is in front.
        self.opening = None;
        self.asking = None;
        self.leave_focus = cx.focus_handle();
        self.leave_focus.focus(window, cx);
        self.closing = true;
        cx.notify();
    }

    /// Has everything behind the window stop, and says so until the app
    /// quits. Asking twice does nothing more.
    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        if self.take_engine(cx).is_some() {
            cx.emit(Closes);
        }
    }

    /// The open chat as the list has it, once its first turn is saved.
    fn listed(&self) -> Option<&Listed> {
        let open = self.open_chat.as_ref()?;
        self.saved.chats.iter().find(|chat| chat.id == *open)
    }

    /// The name of the open chat: the title it was given, or how it begins.
    fn title(&self) -> String {
        self.listed().map_or_else(
            || format::chat_title(turns::opening(&self.turns).as_deref()),
            format::chat_name,
        )
    }

    fn title_bar(&self, palette: Palette, cx: &Context<Self>) -> TitleBar {
        let this = cx.weak_entity();
        chrome::title_bar(self.folder.clone(), palette).on_close_window(move |_, window, cx| {
            let _ = this.update(cx, |this, cx| this.ask_to_close(window, cx));
        })
    }

    fn sidebar(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let listed = self.listed();
        let waits_in = self.waits_elsewhere();
        let others = self.open_now.others_stand(&self.id);
        let shown = sidebar::Shown {
            others: &others,
            open_now: &self.open_now,
            unlisted: self.not_listed_yet(),
            folder: self
                .tools_folder()
                .map(|folder| folder.to_string_lossy().into_owned()),
            saved: &self.saved,
            open: listed,
            title: self.title(),
            waits_in: &waits_in,
            folder_note: format::folder_note(
                listed.and_then(|chat| chat.folder.as_deref()),
                &self.tools,
                chrome::home().as_deref(),
            ),
            turns: self.turns.len(),
            shows: calling::Shows {
                standing: if self.has_failed() {
                    Stood::Failed
                } else {
                    self.calls.standing
                },
                for_room: self.turns.last().is_some_and(Turn::waits_for_room),
            },
            moving: self.is_moving(),
            confirming: self.confirming.as_ref(),
            renaming: self
                .renaming
                .as_ref()
                .map(|renaming| (&renaming.chat, &renaming.input)),
            note: self.chat_note.as_ref(),
            unfolded: &self.unfolded,
            can_find: self.can_find(cx),
            finding: &self.finding,
            keep: &self.keep_focus,
            versions: &self.versions,
            found: self.found(cx),
            now: format::now(),
        };
        let unused = self.has_unused_settings(cx);
        v_flex()
            .w(size::SIDEBAR)
            .h_full()
            .flex_none()
            .p(space::S4)
            .gap(space::S3)
            .bg(palette.side)
            .border_r_1()
            .border_color(palette.line)
            .child(
                div()
                    .px(space::S3)
                    .pt(space::S3)
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .truncate()
                    .child(self.folder.clone()),
            )
            .children(
                [
                    guidance::in_use(self.files.files.iter().map(|file| file.standing)),
                    remembered::in_use(&self.memory),
                ]
                .into_iter()
                .flatten()
                .map(|said| {
                    div()
                        .px(space::S3)
                        .typeset(Type::SMALL)
                        .text_color(palette.mute)
                        .truncate()
                        .child(said)
                }),
            )
            .children(self.way_to_the_kept(cx))
            .children(self.way_to_the_projects(cx))
            .child(self.way_to_the_agents(cx))
            .children(self.ways_to_the_others(cx))
            .child(sidebar::panel(&shown, palette, cx))
            .children(self.account.clone().map(|panel| {
                div()
                    .flex_none()
                    .pt(space::S3)
                    .border_t_1()
                    .border_color(palette.line)
                    .child(panel)
            }))
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::S2)
                    .child(
                        Button::new("settings")
                            .label(if unused { "Settings •" } else { "Settings" })
                            .accessibility_label("Settings")
                            .selected(self.front == Front::Settings)
                            .tooltip(if self.front == Front::Settings {
                                "Back to the chat"
                            } else if unused {
                                "What you typed there is not used yet"
                            } else {
                                "What the engine runs on, and what has changed since it started (Ctrl ,)"
                            })
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_settings(window, cx);
                            })),
                    )
                    .child(
                        Button::new("help")
                            .label("Help")
                            .selected(self.front == Front::Help)
                            .tooltip(if self.front == Front::Help {
                                "Back to the chat"
                            } else {
                                "The keys, and what you can do here (F1)"
                            })
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_help(window, cx);
                            })),
                    ),
            )
    }

    /// The chat behind a page, while a turn is in flight or a question
    /// waits that belongs to none.
    fn behind(&self) -> Option<page::Behind> {
        let last = self.turns.last();
        let doing = last.and_then(Turn::progress);
        let asks = !self.alone.is_empty();
        let doing = doing.or_else(|| asks.then(|| Step::Asking.label().to_owned()))?;
        Some(page::Behind {
            doing,
            asks: asks || last.is_some_and(Turn::asks),
        })
    }

    /// A page in the place of the chat, other than the settings, with what
    /// it shows under its name.
    fn page(
        &self,
        id: &'static str,
        name: &'static str,
        focus: &FocusHandle,
        body: impl IntoElement,
        palette: Palette,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        let behind = self.behind();
        let page = page::Page {
            id,
            name,
            scroll: &self.page_scroll,
            chat: behind.as_ref(),
            focus,
        };
        page::frame(&page, body, palette, cx)
    }

    /// What a person can do, in the place of the chat.
    fn help_pane(&self, palette: Palette, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let sections = help::sections(
            &self.tools,
            &self.memory,
            self.goes_back,
            self.kept.is_some(),
            crate::their_path::no_answer(),
        );
        let body = help::body(&sections, palette);
        self.page("help-pane", help::NAME, &self.help_focus, body, palette, cx)
    }

    /// What the model was sent, in the place of the chat.
    fn sent_pane(&self, palette: Palette, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let number = self
            .sent
            .as_ref()
            .and_then(|sent| turns::number_of(&self.turns, &sent.at.turn.to_string()));
        let home = chrome::home();
        let body = sent::body(self.sent.as_ref(), number, home.as_deref(), palette, cx);
        self.page("sent-pane", sent::NAME, &self.sent_focus, body, palette, cx)
    }

    /// The answer that is checked, in the place of the chat.
    fn check_pane(&self, palette: Palette, cx: &Context<Self>) -> gpui_kit::AnyElement {
        // Figures and sentences, at a width that reads well.
        let body = div().max_w(size::FIGURES).child(self.check.clone());
        let behind = self.behind();
        let page = page::Page {
            id: check::NAME,
            name: check::NAME,
            scroll: self.check.read(cx).reveal.scrolled(),
            chat: behind.as_ref(),
            focus: &self.check_focus,
        };
        page::frame(&page, body, palette, cx)
    }

    /// The project's kept questions, in the place of the chat.
    fn kept_pane(&self, palette: Palette, cx: &Context<Self>) -> Option<gpui_kit::AnyElement> {
        let kept = self.kept.as_ref()?;
        let body = div().max_w(size::FIGURES).child(kept.clone());
        let behind = self.behind();
        let page = page::Page {
            id: kept::NAME,
            name: kept::NAME,
            scroll: kept.read(cx).reveal().scrolled(),
            chat: behind.as_ref(),
            focus: &self.kept_focus,
        };
        let edges = page::Edges {
            foot: kept.read(cx).foot(palette),
            ..page::Edges::default()
        };
        Some(page::frame_with(&page, edges, body, palette, cx))
    }

    /// The ways to the kept questions of other folders that have something of
    /// them. Nothing else leads there once the last chat of a folder is
    /// closed.
    fn ways_to_the_others(&self, cx: &Context<Self>) -> Vec<gpui_kit::Div> {
        let others = self.kept_elsewhere().enumerate();
        others
            .map(|(nth, (folder, stand))| {
                let (says, all) = kept::way_there(&folder_name(folder), stand);
                let to = folder.clone();
                h_flex().min_w_0().child(
                    kept_button(("kept-elsewhere", nth), says, all)
                        .disabled(!self.can_open_another())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.opening = None;
                            this.closing = false;
                            cx.emit(KeptPicked(to.clone()));
                        })),
                )
            })
            .collect()
    }

    /// The way to that page, under the project's folder, where the chat has
    /// a project.
    fn way_to_the_kept(&self, cx: &Context<Self>) -> Option<gpui_kit::Div> {
        let way_in = self.kept.as_ref()?.read(cx).way_in();
        Some(
            h_flex().min_w_0().child(
                kept_button("kept-questions", way_in.into(), kept::WAY_IN_TIP)
                    .selected(self.front == Front::Kept)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_kept(window, cx))),
            ),
        )
    }

    /// The way to the page with the agents.
    fn way_to_the_agents(&self, cx: &Context<Self>) -> gpui_kit::Div {
        let unsaved = self.agents.read(cx).has_typed(cx);
        let (says, tip) = if unsaved {
            (format!("{} •", agents::NAME), agents::UNSAVED_TIP)
        } else {
            (agents::NAME.to_owned(), agents::WAY_IN_TIP)
        };
        h_flex().min_w_0().child(
            kept_button("agents", says.into(), tip)
                .selected(self.front == Front::Agents)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_agents(window, cx))),
        )
    }

    /// The agents, in the place of the chat.
    fn agents_pane(&self, palette: Palette, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let behind = self.behind();
        let agents = self.agents.read(cx);
        let fills = agents.fills();
        let body = div()
            .max_w(size::FIGURES)
            .when(fills, |body| body.flex_1().min_h_0())
            .child(self.agents.clone());
        let page = page::Page {
            id: "agents-page",
            name: agents::NAME,
            scroll: agents.reveal().scrolled(),
            chat: behind.as_ref(),
            focus: &self.agents_focus,
        };
        let edges = page::Edges {
            bar: Some(agents.bar(palette)),
            foot: agents.foot(palette, cx),
            fills,
        };
        page::frame_with(&page, edges, body, palette, cx)
    }

    /// The way to the page with the projects.
    fn way_to_the_projects(&self, cx: &Context<Self>) -> Option<gpui_kit::Div> {
        let page = self.projects.as_ref()?.read(cx);
        let name = match page.stands() {
            Some(stands) => format!("{} · {stands}", projects::NAME),
            None => projects::NAME.to_owned(),
        };
        let (says, tip) = if page.has_typed(cx) {
            (format!("{name} •"), projects::UNSAVED_TIP)
        } else {
            (name, projects::WAY_IN_TIP)
        };
        let way = kept_button("projects", says.into(), tip)
            .selected(self.front == Front::Projects)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_projects(window, cx)));
        Some(h_flex().min_w_0().child(way))
    }

    /// The projects, in the place of the chat.
    fn projects_pane(&self, palette: Palette, cx: &Context<Self>) -> Option<gpui_kit::AnyElement> {
        let behind = self.behind();
        let page = self.projects.as_ref()?;
        let projects = page.read(cx);
        let fills = projects.fills(cx);
        let body = div()
            .when(!projects.is_wide(cx), |body| body.max_w(size::FIGURES))
            .when(fills, |body| body.flex_1().min_h_0())
            .child(page.clone());
        let page = page::Page {
            id: "projects-page",
            name: projects::NAME,
            scroll: projects.reveal(cx).scrolled(),
            chat: behind.as_ref(),
            focus: &self.projects_focus,
        };
        let edges = page::Edges {
            bar: Some(projects.bar(palette, cx)),
            foot: projects.foot(palette, cx),
            fills,
        };
        Some(page::frame_with(&page, edges, body, palette, cx))
    }

    /// The settings, in the place of the chat.
    fn settings_pane(&self, palette: Palette, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let home = chrome::home();
        let shown = settings::Shown {
            view: &self.settings,
            focus: &self.settings_focus,
            chat: self.behind(),
            home: home.as_deref(),
            now: format::now(),
            answers: &self.answers,
            tools: &self.tools,
            skills: self.skills.view(),
            files: &self.files,
            files_off: self.files_off,
            memory: &self.memory,
            facts: self.facts.as_ref(),
            own_instructions: self.own_instructions.as_deref(),
            editing: self
                .editing
                .as_ref()
                .map(|editing| (&*editing.key, &editing.fields)),
            choosing: self.choosing.as_deref(),
            wording: self.wording.as_ref().map(|wording| &wording.input),
            reveal: &self.reveal,
            caps: &self.caps,
            spend: self.spend,
            unpriced: &self.unpriced,
            running: &self.running,
            find: &self.settings_find.input,
            section: self.settings_find.section.as_ref(),
            query: self.settings_find.query(cx),
            unused: self.unused_sections(cx),
        };
        settings::pane(&shown, palette, cx)
    }

    fn header(&self, palette: Palette, cx: &Context<Self>) -> Div {
        h_flex()
            .h(px(48.0))
            .flex_none()
            .px(space::S7)
            .gap(space::S5)
            .justify_between()
            .border_b_1()
            .border_color(palette.line)
            .child(
                // A long title gives way to the note about the tools.
                div()
                    .flex_1()
                    .min_w(px(72.0))
                    .truncate()
                    .typeset(Type::HEADING)
                    .child(
                        self.listed()
                            .map_or_else(|| self.title(), format::chat_heading),
                    ),
            )
            .child(self.tools_note(palette, cx))
    }

    /// What keeps a command from a ChatGPT sign-in saved inside the
    /// tools' folder, under the header for as long as the chat is open:
    /// it is why a command cannot do something here, or why each one is
    /// asked about. What the setup names and the chat goes without is said
    /// there too.
    fn chat_notes(&self, palette: Palette) -> Option<Div> {
        let mut lines = format::safeguard_lines(&self.tools);
        lines.extend(format::missing_line(&self.tools));
        if lines.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .flex_none()
                .px(space::S7)
                .py(space::S3)
                .gap(space::S2)
                .border_b_1()
                .border_color(palette.line)
                .typeset(Type::SMALL)
                .text_color(palette.warn)
                .children(lines.into_iter().map(|line| div().child(line))),
        )
    }

    /// Where the model's tools work, or why it has none and how to give it
    /// some.
    fn tools_note(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let note = h_flex().gap(space::S4).items_center().typeset(Type::META);
        match &self.tools {
            // How the tools are held back is never cut short. In which
            // folder they work stands in the title bar.
            Tools::On { .. } => note
                .flex_none()
                .text_color(palette.mute)
                .child(format!("tools: {}", self.tools.label())),
            Tools::Off(why) => note
                .flex_none()
                .child(div().text_color(palette.warn).child(why.label()))
                .child(
                    Button::new("choose-folder")
                        .label("Choose a folder")
                        .tooltip("Starts a new chat with tools in the folder you pick")
                        .outline()
                        .small()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                        ),
                ),
        }
    }

    /// What an empty chat shows: the name, where the app is and what answers.
    fn start(&self, palette: Palette) -> Div {
        v_flex()
            .px(space::S7)
            .py(space::S7)
            .gap(space::S5)
            .child(
                h_flex()
                    .items_start()
                    .gap(space::S4)
                    .child(wordmark(
                        size::WORDMARK_SQUARE_LARGE,
                        palette.brand,
                        palette.text,
                    ))
                    .child(
                        div()
                            .typeset(Type::META)
                            .text_color(palette.mute)
                            .child(env!("APP_VERSION")),
                    ),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::S3)
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child(self.folder.clone()),
                    )
                    .child("·")
                    .child(div().min_w_0().truncate().child(self.using())),
            )
            .child(
                div()
                    .max_w(px(560.0))
                    .typeset(Type::BODY)
                    .text_color(palette.mute)
                    .child(self.start_note()),
            )
    }

    /// Has the window do what the person presses in the chat.
    fn presses(cx: &Context<Self>) -> Presses {
        let this = cx.weak_entity();
        Presses::to(move |press, window, cx| {
            // Fails only when the window has closed.
            let _ = this.update(cx, |this, cx| this.pressed(press, window, cx));
        })
    }

    fn pressed(&mut self, press: &Press, window: &mut Window, cx: &mut Context<Self>) {
        match press.clone() {
            Press::Answer(approval, answer) => self.answer(approval, answer, window, cx),
            Press::Judge(proposal, verdict) => self.judge(proposal, verdict, window, cx),
            Press::WriteNo { asked, about, turn } => {
                self.write_no(asked, &about, turn, window, cx);
            }
            Press::SendNo(asked) => self.send_no(&asked, window, cx),
            Press::LeaveNo(asked) => self.leave_no(&asked, window, cx),
            Press::Toggle(line, turn) => self.toggle(line, turn, cx),
            Press::Unfold(what, turn) => self.unfold(what, turn, cx),
            Press::Retry => self.retry(window, cx),
            Press::Take(fix) => self.take(&fix, window, cx),
            Press::Sent => self.toggle_sent(window, cx),
            Press::Check => self.toggle_check(window, cx),
            Press::TakeBack(message) => self.take_back(&message, window, cx),
            Press::SendNext => self.send_next(window, cx),
            Press::AboutFile(shown, answer) => self.answer_about(shown, answer, window, cx),
            Press::AboutFileLater(shown) => self.put_off(shown, window, cx),
            Press::GoAhead { asking } => self.go_ahead(asking, window, cx),
        }
    }

    /// What the calls in the chat need from the window to be drawn.
    fn tooling(&self, cx: &Context<Self>) -> Tooling {
        Tooling {
            opened: Rc::new(self.opened.clone()),
            whole: Rc::new(self.whole.clone()),
            place: self.place.clone(),
            others: others::in_this_folder(&self.names_of(self.work_beside.now())).map(Into::into),
            servers: self.tools.servers().into(),
            guard: self.guard,
            each_command: self.tools.shell_each_time(),
            reasons: Rc::new(self.written(cx)),
            first_asked: self
                .first_asked()
                .map(|asked| (asked, self.answer_focus.clone())),
            sent: self.sent.is_some(),
            checks: self.checks,
            records: self
                .records
                .as_ref()
                .map(|news| format::records_news(news).into()),
            albums: self.hung.albums(),
            of_a_task: false,
            sent_nothing: self.sent_nothing,
            fixes: self.fixes().into(),
            returns: self.goes_back.any().then(|| Returns {
                chat: self.goes_back.chat,
                open: self.back.clone(),
                marked: self.marked.as_slice().into(),
                folder: match &self.tools {
                    Tools::On { folder, .. } => Some(folder.as_path().into()),
                    Tools::Off(_) => None,
                },
                home: chrome::home().map(Into::into),
                busy: self.is_working() || self.leaving.is_some(),
                earlier: self.before_it_went_back().map(Rc::new),
                opens: self.can_open_another(),
                window: cx.weak_entity(),
            }),
            presses: Self::presses(cx),
        }
    }

    /// The questions that belong to no turn, while there are any.
    fn questions_alone(&self, window: Pixels, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        (!self.alone.is_empty())
            .then(|| alone::card(&self.alone, window, &self.tooling(cx), palette))
            .flatten()
    }

    fn transcript(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let body = div().flex_1().min_h_0();
        if self.turns.is_empty() {
            return body.child(self.start(palette));
        }
        let turns = Rc::clone(&self.turns);
        let tooling = self.tooling(cx);
        let asks = self.turns.last().is_some_and(turns::Turn::asks);
        let warn = palette.warn;
        body.child(
            MessageScroller::new(
                "transcript",
                self.scroller.clone(),
                move |index, window, cx| {
                    let margin = transcript::has_margin(window.viewport_size().width);
                    turns.get(index).map_or_else(
                        || div().into_any_element(),
                        |turn| transcript::turn(turn, margin, &tooling, theme::palette(cx)),
                    )
                },
            )
            .with_list_style(StyleRefinement::default().px(space::S7).py(space::S6))
            .with_row_style(StyleRefinement::default().pb(space::S6))
            // The way down says so when a question waits there.
            .with_jump_button_renderer(move |button| {
                if asks {
                    button.label("The chat waits on you").border_color(warn)
                } else {
                    button
                }
            }),
        )
    }

    /// The model that answers once it can, if one was picked that cannot
    /// yet.
    fn takes_over_next(&self) -> Option<&str> {
        if let Some(waiting) = &self.queued {
            return Some(&waiting.name);
        }
        self.kept_for()
            .filter(|again| *again.stands() == Joins::Joining)
            .map(Again::name)
    }

    /// What the messages in the queue wait for.
    fn waits_for(&self) -> WaitsFor<'_> {
        if let Some(waiting) = &self.queued {
            return WaitsFor::Model(&waiting.name);
        }
        if let Some(again) = self.kept_for() {
            return match again.stands() {
                Joins::Joining => WaitsFor::Model(again.name()),
                Joins::Asks(_) | Joins::FellBack(_) => WaitsFor::Choice,
            };
        }
        // A command of the person's own does not let go what is held.
        let running = self
            .turns
            .last()
            .is_some_and(|turn| turn.command().is_some());
        let now = !self.is_working();
        // What is held on purpose stays held, whatever is answered meanwhile.
        if self.queue.is_kept() {
            let why = self.not_made.as_deref();
            let why = why.map_or(Waits::Otherwise, |why| Waits::NotMoved {
                why,
                instead: &self.answers.model,
            });
            return WaitsFor::Person { why, now };
        }
        if self.queue.is_held() && (running || now) {
            let why = match turns::last_failure(&self.turns) {
                Some(_) => Waits::Failed,
                None => Waits::Otherwise,
            };
            return WaitsFor::Person { why, now };
        }
        if self.picking {
            return WaitsFor::Pick;
        }
        queued::while_running(&self.queue, !running)
    }

    fn composer(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let working = self.is_working();
        let typed = self.composer.read(cx).value();
        let command = own_command::drafted(&typed, &self.folder, working);
        let pictures = self
            .picks
            .as_ref()
            .filter(|_| command.is_none())
            .and_then(|files| files.drops.says(&typed));
        let copies = self.beside.says(command.is_some()).map(str::to_owned);
        let names = (command.is_none() && named::names_any(&typed, &self.names))
            .then(|| moved::names(&self.tools, chrome::home().as_deref()));
        let send = match (working, command.is_some()) {
            (false, false) => "Send",
            (false, true) => "Run",
            (true, false) if self.waits_for() == WaitsFor::Step => "Send at the model's next step",
            (true, false) => "Send when this is done",
            (true, true) => "Run when this is done",
        };
        let stop = working.then(|| {
            Button::new("stop")
                .label("Stop")
                .outline()
                .small()
                .on_click(cx.listener(|this, _, _, _| this.stop_answer()))
        });
        // While something runs there is one more button only when there is
        // something to queue.
        let writes = !typed.trim().is_empty() || !self.beside.is_empty();
        let send = (!working || writes).then(|| {
            Button::new("send")
                .icon(IconName::ArrowUp)
                .accessibility_label(send)
                .tooltip(send)
                .outline()
                .small()
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
        });
        let files = self
            .picks
            .as_ref()
            .and_then(mentions::Files::list)
            .map(|picker| mentions::list(picker, palette, cx))
            .or_else(|| self.skills.list(palette, cx))
            .filter(|_| self.searching.is_none());
        let search = self
            .searching
            .as_ref()
            .map(|searching| searching::panel(searching, palette, cx));
        v_flex()
            .flex_none()
            .px(space::S7)
            .py(space::S4)
            .gap(space::S3)
            .border_t_1()
            .border_color(palette.line)
            .children(queued::list(
                &self.queue,
                self.waits_for(),
                &Self::presses(cx),
                palette,
            ))
            .children(copied::row(&self.beside, palette, cx))
            .child(
                // The keys of the search are not the ones of the message box.
                div()
                    .relative()
                    .child(
                        h_flex()
                            .relative()
                            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                                if !enter.shift && !enter.secondary {
                                    this.pick_by_key(true, window, cx);
                                }
                            }))
                            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                                this.pick_by_key(false, window, cx);
                            }))
                            .capture_action(
                                cx.listener(|this, _: &Paste, window, cx| this.paste(window, cx)),
                            )
                            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                                this.step(Way::Up, window, cx)
                            }))
                            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                                this.step(Way::Down, window, cx);
                            }))
                            // The file a question is about is read from the
                            // message box too.
                            .capture_action(
                                cx.listener(|this, _: &MovePageUp, _, cx| {
                                    this.read_on(Way::Up, cx)
                                }),
                            )
                            .capture_action(cx.listener(|this, _: &MovePageDown, _, cx| {
                                this.read_on(Way::Down, cx);
                            }))
                            .items_end()
                            .gap(space::S3)
                            .px(space::S4)
                            .py(space::S3)
                            .rounded(size::RADIUS)
                            .bg(palette.surf)
                            .border_1()
                            .border_color(palette.line)
                            .child(
                                div()
                                    .flex_none()
                                    .pb(space::S2)
                                    .typeset(Type::PROMPT)
                                    .text_color(palette.ink)
                                    .child("›"),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Textarea::new(&self.composer)
                                        .appearance(false)
                                        .bordered(false)
                                        .aria_label("Message the model"),
                                ),
                            )
                            .children(send)
                            .children(stop)
                            .children(files),
                    )
                    .children(search),
            )
            .children(command.map(|says| {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.warn)
                    .child(says)
            }))
            .children(names.map(|says| {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.warn)
                    .child(says)
            }))
            .children(pictures.into_iter().chain(copies).map(|says| {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.mute)
                    .child(says)
            }))
            .child(self.status(palette, cx))
    }

    /// The status row: what answers the next message and with what effort,
    /// which is also the way to change either, and what is happening now.
    fn status(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let menu = self.menu();
        let answering = menu.answering().map(|line| &line.offer);
        let model = menu
            .who_answers()
            .unwrap_or_else(|| self.answers.model.to_string());
        let mut effort = format::effort_next(self.answers.effort, answering);
        if let Some(temperature) = self.answers.temperature {
            let temperature = format::temperature_next(temperature, answering);
            effort = format!("{effort} · {temperature}");
        }
        let place = answering.map(|offer| format::whereabouts(&offer.place));
        let now = if self.within.is_none() {
            "Closing".to_owned()
        } else {
            self.turns
                .last()
                .and_then(turns::Turn::status)
                .unwrap_or_else(|| turns::idle_hint(self.picks.is_some()).to_owned())
        };
        // What is happening now takes a line of its own where both do not
        // fit on one. In a narrow window what answers goes on over more lines
        // too, so the address does not push the model's name away. A name
        // that is too long even for a line of its own is cut short, and what
        // stands after it is not.
        h_flex()
            .flex_wrap()
            .justify_between()
            .gap_x(space::S5)
            .gap_y(space::S2)
            .typeset(Type::META)
            .text_color(palette.mute)
            .child(
                h_flex()
                    .flex_wrap()
                    .min_w_0()
                    .max_w_full()
                    // The words of the first button stand under the box.
                    .ml(-space::S3)
                    .gap_x(space::S3)
                    .typeset(Type::SMALL)
                    .child(
                        Button::new("answers")
                            .accessibility_label(format!("{model} · {effort}"))
                            .tooltip("Change the model or the effort (Ctrl M)")
                            .ghost()
                            .small()
                            .min_w_0()
                            .max_w_full()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .child(div().min_w_0().truncate().child(model))
                                    .child(div().flex_none().child(format!(" · {effort}"))),
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_models(window, cx)),
                            ),
                    )
                    .children(
                        place
                            .clone()
                            .map(|place| div().min_w_0().max_w_full().truncate().child(place)),
                    )
                    .children(choosing::in_the_row(
                        &self.of_the_chat,
                        self.agents.read(cx).there_are().map(Arc::as_ref),
                        palette,
                        cx,
                    ))
                    .children(self.stand_in.as_deref().map(|by| {
                        div()
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .text_color(palette.warn)
                            .child(format::answers_for_now(by, place.as_deref()))
                    }))
                    .children(self.takes_over_next().map(|name| {
                        div()
                            .flex_none()
                            .text_color(palette.ok)
                            .child(format::waiting(name))
                    }))
                    .children(self.can_plan().then(|| {
                        div()
                            .flex_none()
                            .child(plan::switch(self.guard, palette, cx))
                    }))
                    .children(self.room.map(|room| {
                        let looks = self.sent.is_some();
                        div()
                            .flex_none()
                            .child(sent::gauge(room, looks, palette, cx))
                    })),
            )
            // In a narrow window that line itself goes over two.
            .child(div().min_w_0().max_w_full().child(now))
    }
}

/// A line above the message box, with the button that puts it away.
fn note(says: String, ok: Button, palette: Palette) -> Div {
    line_above(says, palette.warn, [ok.label("OK").ghost()])
}

/// The runs to say something about over the message box: the ones that are
/// being made, and after that the same ones until the person `looks` at what
/// they came to.
fn runs_to_say(
    checking: Option<&Checking>,
    said: Option<&Batch>,
    looks: bool,
) -> Option<Arc<Batch>> {
    let running = &checking?.running;
    let ended = || {
        let plan = &said.filter(|_| !looks)?.plan;
        let batch = running.of(&plan.turn)?;
        (batch.plan.batch == plan.batch).then_some(batch)
    };
    running.out().or_else(ended).cloned()
}

/// A line above the message box, with what can be done about it. In a narrow
/// window the buttons go under the words.
fn line_above(says: String, color: gpui_kit::Hsla, does: impl IntoIterator<Item = Button>) -> Div {
    h_flex()
        .flex_none()
        .flex_wrap()
        .mx(space::S7)
        .mb(space::S3)
        .gap_x(space::S4)
        .gap_y(space::S2)
        .justify_between()
        .typeset(Type::SMALL)
        .text_color(color)
        .child(div().flex_1().min_w(size::NOTE).child(says))
        .child(
            h_flex()
                .flex_none()
                .gap(space::S3)
                .children(does.into_iter().map(Button::small)),
        )
}

impl Render for ChatWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let height = window.viewport_size().height;
        // Tab alone brings only the button into view, and not whose it is.
        if self.finding.stop.got_the_keys(window) {
            self.finding.reveal.show(found::AT_THE_KEYS);
        }
        v_flex()
            .size_full()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &StopTurn, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleHelp, window, cx| this.toggle_help(window, cx)))
            .on_action(cx.listener(|this, _: &FindChat, window, cx| this.find_chat(window, cx)))
            .on_action(cx.listener(|this, _: &GoToQuestion, window, cx| {
                this.go_to_question(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindMessage, window, cx| {
                this.find_message(window, cx);
            }))
            .on_action(cx.listener(|this, _: &StartChat, window, cx| {
                this.back_to_the_chat(window, cx);
                this.new_chat(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSettings, window, cx| {
                this.toggle_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleModels, window, cx| {
                this.models_by_key(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.read_on(Way::Up, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.read_on(Way::Down, cx)))
            .bg(palette.bg)
            .text_color(palette.text)
            .typeset(Type::UI)
            .child(self.title_bar(palette, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.sidebar(palette, cx))
                    .child(
                        match self.front {
                            Front::Settings => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.settings_pane(palette, cx)),
                            Front::Help => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.help_pane(palette, cx)),
                            Front::Sent => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.sent_pane(palette, cx)),
                            Front::Check => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.check_pane(palette, cx)),
                            Front::Kept => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .children(self.kept_pane(palette, cx)),
                            Front::Agents => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(self.agents_pane(palette, cx)),
                            Front::Projects => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .children(self.projects_pane(palette, cx)),
                            Front::Chat => v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .on_drag_move(cx.listener(Self::files_are_over))
                                .drag_over::<ExternalPaths>(move |pane, _, _, _| {
                                    pane.bg(palette.wash(palette.ink))
                                })
                                .on_drop(cx.listener(
                                    |this, dropped: &ExternalPaths, window, cx| {
                                        this.drop_files(dropped.paths(), window, cx);
                                    },
                                ))
                                .child(self.header(palette, cx))
                                .children(self.chat_notes(palette))
                                .child(self.transcript(palette, cx))
                                .children(self.models(height, palette, cx))
                                .children(self.whom(height, palette, cx))
                                .children(self.questions_alone(height, palette, cx))
                                // One question about a file at a time, and the
                                // one the person's message waits for first.
                                .children(if self.skills.asks() {
                                    self.skills.card(
                                        &self.skill_focus,
                                        chrome::home().as_deref(),
                                        palette,
                                        cx,
                                    )
                                } else {
                                    self.file_question(palette, cx)
                                })
                                .children(guidance::news(
                                    &self.files,
                                    chrome::home().as_deref(),
                                    palette,
                                    cx,
                                ))
                                .children(self.failed_note(palette, cx))
                                .children(self.leaving_note(palette, cx))
                                .children(self.others_note(palette, cx))
                                .children(self.beside_note(palette, cx))
                                .children(self.leave_question(palette, cx))
                                .children(self.runs_note(palette, cx))
                                .children(self.again_note(palette, cx))
                                .children(self.missed_note(palette, cx))
                                .children(self.moved_note(palette, cx))
                                .children(self.came_note(palette, cx))
                                .children(self.not_reopened_note(palette, cx))
                                .children(self.not_sent_note(palette, cx))
                                .children(self.kept_words_note(palette, cx))
                                .child(self.composer(palette, cx)),
                        }
                        .children(self.closing_under_a_page(palette, cx)),
                    ),
            )
    }
}
