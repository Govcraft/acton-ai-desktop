# Architecture

Acton AI for the desktop is the `acton-ai` engine behind a GPUI window. The engine is the same one the `acton-ai` command uses. Nothing of it is reimplemented here and no command is run as a subprocess.

This note covers the rules the code follows, the actor tree, one streamed turn from the key press to the receipt, how a tool call waits for the person's answer, how the ChatGPT sign-in and the saved chats live beside the engine, and where each feature of acton-reactive 12 is used or why it is not.

An open chat runs in the engine's own chat session (`acton_ai::session`), which was made for every front end. The app hands it what the person does and draws what it publishes.

## The rules

1. **Every piece of changing state has one owner.** A conversation is owned by the engine's session of it. What only the app knows of the chat is owned by one actor beside it, the front. The window owns only what is the window's: where the transcript is scrolled to, which tool calls are opened and what is typed in the input box.
2. **Work and results are messages.** What the person does, a new view of the session, a tick of the clock, a line a command printed and a count of the engine's all reach the front as messages.
3. **Nothing waits inside a handler.** A handler of the front decides and returns. The only thing one of them awaits is the delivery of what it has decided, to the session or to a caller that is waiting for it. Waiting on the model happens in the session, waiting on a disk or on another actor's answer happens in a task the front tracks, and waiting on the person happens nowhere: the question is state, and the answer is a later message.
4. **No shared locks.** There is no `Mutex` or `RwLock` in the crate's own code.
5. **GPUI owns the main thread.** The actors run on their own workers. One bridge joins the two, and neither side ever blocks the other. A look at the person's folders can take long too, on a disk that is slow or behind a network. The window has it done beside its own thread and goes on when the answer is there.
6. **No answer means no.** A tool call that can change something runs only on an answer the person gave to that very question. Every way of not getting one refuses the call.

## Patterns in the window

| Pattern | Where |
| --- | --- |
| One-way data flow (model, view, intent) | The front publishes a `ChatView`. The window draws exactly that. What the person does goes back as an `Intent`. The window never edits the conversation. |
| Functional core, imperative shell | What happens in a chat is decided by the engine's rules (`acton_ai::session::rules`), which are pure. What the window shows of it is `chat::drawing::Drawing`: a plain value that makes a `ChatView` of the session's `View` and of what only the app knows. It knows no window, actor or clock, and is tested by giving it views. The front is the shell that feeds it. |
| Derived view state | `ui::turns` groups the published rows into numbered turns, and `ui::format` writes every number and time. Both are pure functions with tests. |
| GPUI entities | `Shell` is the window's root view and holds what is shown: the start, the chat, or the explanation of a missing setup. `ChatWindow` is the chat's view entity. The component library's `MessageScrollerState` and `TextareaState` are entities it holds. |
| GPUI actions, key contexts and focus | Shortcuts are actions bound in the `Chat` key context (`Esc` is `StopTurn`, `F1` is `ToggleHelp`, `Ctrl+N` is `StartChat`, `Ctrl+M` is `ToggleModels`, `Ctrl+,` is `ToggleSettings`). The input box has the focus when the window opens. While the settings or the help are open in its place, that page has the focus. |
| `Esc` closes the topmost thing | `ui::escape::Layer` names everything `Esc` can close, in one order from the top. Each press closes one, and a turn is stopped only when nothing lies over it. What opens anew gets a place in that order. A no by `Esc` is the same no as the button's. |
| One frame for every page | A page in the place of the chat (settings, help, what the model was sent, checking an answer, kept questions) is drawn in `ui::page::frame`: the chat's question above it when the chat waits, then the page's name with **Done** at the right across the whole pane, and under them the page's own content, which alone scrolls and has a scrollbar. So the way back is never scrolled away and stands in one place on every page. What else must stay in sight goes to `ui::page::Edges`: a bar under the head, such as the sections of the settings, and a foot at the bottom, such as the buttons that have the kept questions asked. The list of models keeps its name and **Done** above what scrolls in the same way. |
| Nothing scrolls without a scrollbar | Whatever scrolls is made by `ui::scrolls`, which gives it the kit's scrollbar. The bar is more than a sign that there is more: the kit brings what `Tab` reaches into view only inside something that has one. `Page Up` and `Page Down` go through what is in front (`ChatWindow::in_front_to_read`), from the message box too. |
| A filled button means "press this" | The one step a page is there for is filled. What is picked in a row of choices has the look of `ui::choice::one_of`, a violet border and letters over a faint ground, so it is never taken for a button that starts something. |
| One button that copies | `ui::copy::CopyButton` is every button that puts something on the clipboard. It takes the text when it is pressed, not when it is drawn, and shows a check for two seconds after, so a press is never without a sign. |
| One size a pointer can hit | No button is smaller than the component library's `small`, which is 24 pixels high. |
| One theme module | `theme` holds every color, type size and distance, from the shared brand tokens. Nothing else names a color. |
| Progressive disclosure | Each tool call is one line: its name, what it was given, who allowed it and how it went. The line opens to the full arguments and result and closes again. Which lines are open is the window's own state, like the scroll position. |
| A confirmation that cannot be answered by accident | A waiting question is a card in the transcript with its own buttons. No button has the focus when it appears, `Enter` still belongs to the message box and never answers, and the buttons stay off for the first half second so a click aimed at something else cannot land on them. `F6` takes the keyboard to the first of them from anywhere (`ui::calls::Tooling::first_asked`), and `Enter` presses it, which takes two deliberate keys and keeps the question usable without a pointer. When a question goes away and another takes its place, the keyboard goes back to the message box, so that a key meant for one never answers the next. An `Enter` that is held, or pressed twice, does nothing in the place the first press took the keyboard to, so it does not send what is half written there (`ui::enter`, for the whole window). The questions of the app's own, whether a chat may be left and whether a project's skill or `AGENTS.md` may be used, are reached by the same key once the model waits on nothing (`ui::to_answer`). Each has a focus handle of its own, which is why none passes the keyboard on to the next. The question stands under what will run, so a long call is named once more there. `Esc` stops the turn, which is a no. |
| Untrusted text stays in its box | Everything the model or a tool wrote is drawn as one-line monospace text or inside a bordered block, with the window's own label above it. The engine's `approval::make_safe` replaces control codes, direction marks and characters that take no room with a visible mark, and `trust::shown` fences the text so it cannot close its block. Two texts of an edit are compared as they were written and made safe only for showing, so a difference in a hidden character is still a difference. The words "allowed by you" are only ever the window's. |
| Desktop chat conventions | The input is pinned to the bottom and the transcript scrolls above it and follows its end. `Enter` sends, `Shift Enter` makes a new line, `Esc` stops when nothing else is open. The step, its running time and how to stop are always on screen while a turn runs. |

Still to come, on the same patterns: a command palette, and a drawer beside the chat for what belongs to one turn. The window is a row of columns, so the drawer is one more column.

## The actor tree

```mermaid
flowchart TD
    subgraph main["Main thread (GPUI)"]
        W["ChatWindow<br/>view entity"]
    end
    subgraph workers["Workers (acton-reactive)"]
        WS["workspace<br/>supervisor, one for one"]
        CH["chat<br/>supervisor, one for one, one for each open chat"]
        OC["open-chats<br/>owns which chats are open"]
        S["front<br/>owns what the app adds to the chat"]
        ST["settings<br/>owns SettingsState"]
        IN["instructions, the engine's InstructionFiles<br/>owns which files are in force"]
        FA["facts<br/>owns FactsState"]
        CA["caller<br/>owns what was last seen"]
        EV["evals<br/>owns EvalsState"]
        PF["project-files, the engine's ProjectFiles<br/>owns what is known of the folder"]
        FF["files-found<br/>holds nothing"]
        CT["catalog<br/>owns CatalogState"]
        AF["agents<br/>owns AgentsView"]
        PJ["projects, one for all engines<br/>owns ProjectsView"]
        TK["tasks, one for all engines<br/>owns TasksView"]
        subgraph engine["acton-ai engine"]
            K["kernel"]
            SE["sessions, and the chat's session<br/>owns the conversation's view"]
            DK["approval desk"]
            P["provider"]
            PR["provider registry"]
            CK["configuration keeper"]
            SP["settings tool"]
            AG["agreements"]
            AK["agent keeper<br/>owns the agents' files"]
            PK["project keeper<br/>owns the projects' files"]
            PW["project work, one for each open project<br/>owns its tasks"]
            SH["shell"]
            TR["turn records, kept files"]
            FS["fact store and its watch"]
            AT["attention"]
            EA["evaluation"]
            B(("broker"))
        end
    end
    W -- "Intent (queue)" --> S
    S -- "ChatView (latest value)" --> W
    ST -- "SettingsView (latest value)" --> W
    W -- "settings Intent (queue)" --> ST
    WS -- supervises --> OC
    WS -- supervises --> CH
    W -. "asks to open, show and leave a chat" .-> OC
    OC -- "OpenNow (latest value)" --> W
    OC -- "watches the end of" --> CH
    CH -- supervises --> S
    CH -- supervises --> IN
    CH -- supervises --> CA
    WS -- supervises --> ST
    WS -- supervises --> FA
    WS -- supervises --> EV
    WS -- supervises --> PF
    WS -- supervises --> FF
    WS -- supervises --> CT
    W -- "Looking (queue)" --> PF
    PF -- "FilesFound" --> FF
    FF -- "FilesFound (latest value)" --> W
    S -. "a tracked task asks PrepareMessage, with a deadline" .-> PF
    S -- "ChatView (latest value)" --> CA
    IN -- "InstructionsView (latest value)" --> CA
    W -- "whether the person is there (latest value)" --> CA
    CA -- "Happening" --> AT
    B -- "StandingChanged, Notice" --> CA
    CA -- "Calls (latest value)" --> W
    FA -- "FactsView (latest value)" --> W
    W -- "catalog Intent (queue)" --> CT
    CT -- "Catalog (latest value)" --> W
    W -- "agents Intent (queue)" --> AF
    AF -- "AgentsView (latest value)" --> W
    AF -. "tracked tasks ask LookAtAgents, SaveAgent, RemoveAgent and AnswerAboutAgent, with a deadline" .-> AK
    B -- "AgentsChanged" --> AF
    W -- "projects Intent (queue)" --> PJ
    PJ -- "ProjectsView (latest value)" --> W
    PJ -. "tracked tasks ask LookAtProjects, SaveProject and RemoveProject, with a deadline" .-> PK
    PK -- "ProjectsChanged" --> PJ
    W -- "tasks Intent (queue)" --> TK
    TK -- "TasksView (latest value)" --> W
    TK -. "tracked tasks ask HandOut, StartTask, OpenTask, StopTask and SettleTask, with a deadline" .-> PW
    PW -- "ProjectView (latest value)" --> TK
    W -- "evals Intent (queue)" --> EV
    EV -- "EvalsView (latest value)" --> W
    EV -- "StartEvaluation, StopEvaluation" --> EA
    EA -- "TrialStarted, TrialUnanswered, TrialFinished, TrialPutBack, EvaluationWaits, EvaluationOver" --> EV
    EV -- "PaidBeside" --> B
    CT -. "tracked tasks ask ListProviderModels and AddModel, with a deadline" .-> PR
    CT -. "a tracked task asks ChangeSettings, with a deadline" .-> CK
    B -- "ProvidersChanged, LimitsChanged" --> CT
    W -- "facts Intent (queue)" --> FA
    FA -. "tracked tasks ask ListFacts, SaveFact, UpdateFact and ForgetFact, with a deadline" .-> FS
    FS -- "ProjectMemoryChanged, while somebody looks" --> FA
    IN -- "InstructionsView (latest value)" --> W
    W -- "instructions Intent (queue)" --> IN
    IN -. "tracked tasks ask CheckAgreement and RecordAnswer, with a deadline" .-> AG
    SE -. "asks InForceNow for a question, with a deadline" .-> IN
    S -- "Submit, Stop, TakeBack, AnswerCall,<br/>AnswerSetting and the rest" --> SE
    SE -- "View (latest value)" --> S
    SE -- "Submitted (reply, as a message)" --> S
    S -. "a tracked task asks ChooseForConversation, with a deadline" .-> SE
    SE --- SP
    SE --- DK
    SE --- SH
    SE --- TR
    SE --- P
    SP -- "a change the person agreed to" --> CK
    ST -- "ListSettings" --> CK
    CK -. "SettingsList (reply, as a message)" .-> ST
    ST -. "a tracked task asks ChangeSettings or ConfirmChange, with a deadline" .-> CK
    ST -- "WithdrawChange (a held change nobody will answer)" --> CK
    DK -. "the rule it goes by (latest value)" .-> S
    DK -. "the rule it goes by (latest value)" .-> ST
    B -- "ConfigChanged" --> ST
    B -- "ConfigChanged" --> S
    B -- "CallAnswered, LimitsChanged" --> S
    SH -- "CommandStarted, CommandPrinted, CommandEnded" --> S
    S -- "OutputShown (reply)" --> SH
    K --- P
```

- **workspace** is the root of the app's own actors. It supervises each of them and starts it again if it ends by accident. It holds no state.
- **chat** is the root of what belongs to one open chat: `front`, `opening`, `instructions`, `caller` and `pictures`. `open_chats::Ground` holds what every chat of the engine stands on (the models, the folder, the project's facts, the actors that write records and copies) and opens a chat on it. Each chat has a supervisor of its own, so an actor that fails, or fails too often, touches that chat only. The workspace never starts a `chat` again (`RestartPolicy::Temporary`): its actors are started from outside, and a new one would have none. It ends when the chat closes, and it is named after that opening of the chat (`OpenId`), so two of them never want the same name.
- **open-chats** owns which chats are open and which of them is in front. Engines that run side by side have one between them, which is in their `Home` and not in the workspace of any of them. See "Several chats at once" below.
- The **session** is the engine's (`acton_ai::session`), under the engine's own supervisor for sessions. It owns the conversation: the queue, the turn that runs, a command of the person's own, the questions that wait for them, the choice of model and effort, and what is saved. It publishes all of that as one `View`. The app opens it with `OpenSession`, in `opening`, and names there what goes with the chat: where it is saved, the records, the kept files, the guidance files, the memory and the settings tool.
- **front** stands between that session and the window. It hands on what the person does, and each time the session has a new view it publishes the `ChatView` that `chat::drawing` makes of it. In between it keeps what the session does not say: what a command prints, where the caps stand, what was spent, which record the person looks at. It is built from a blueprint (`chat::front::configure`). All it knows is in what it published last or can be asked for again, so one that is started again goes on from there, and the chat never noticed. `tests/session_restart.rs` ends a front after a turn and in the middle of one and reads what the next one shows.
- **settings** owns what the window shows of the engine's settings. See "The settings" below.
- **instructions** owns which `AGENTS.md` files are in force. It is the engine's actor (`acton_ai::instructions::InstructionFiles`), which `chat` supervises here. See "A project's AGENTS.md" below.
- **facts** owns what a person sees when they go through what is remembered. It runs where the chat has a project. See "What is remembered about a project" below.
- **evals** has the project's kept questions asked again. See "Asking the kept questions is the engine's as well" under "Saved chats".
- **caller** tells the engine's attention actor what happens in the chat, and the window what the person is to be told. See "Calling the person back" below.
- **project-files** finds the files an `@` may mean and reads the pictures a message names. It is the engine's actor (`acton_ai::mention::ProjectFiles`), and **files-found** passes what it finds on to the window. See "Files and pictures in a message" below.
- **pictures** has the pictures that the answers name: which there are, what came of reading them, and which are kept. It is the engine's actor (`acton_ai::pictures::ChatPictures`). See "Pictures in an answer" below.
- **catalog** owns what a window shows of the models a provider has besides the ones the engine runs. See "Every model a provider has" below.
- **agents** owns what a window shows of the agents, which are files of the person's or of a project. See "The agents" below.
- **projects** owns what a window shows of the projects, which are files of the person's. They are the same in every folder, so the engines have one between them in their `Home`, as with **open-chats**. See "The projects" below.
- **tasks** owns what a window shows of the tasks that agents have in the projects. There is one for all engines too. See "The tasks of a project" below.
- The **engine's** other actors (kernel, provider and the rest) are `acton-ai`'s own. The front shares their runtime and their broker.

Two actors of the engine's library live only while nothing is set up, on a runtime of their own: its `FirstModel`, and the `Chooser` that keeps the choosing. See "Choosing a first model" below.

Three more actors live as long as the app, each on a runtime of its own beside whichever engine runs: the account actor (the ChatGPT sign-in), the library (the saved chats) and the tally (`spent`, what the engines of this run have used).

## Several chats at once

A chat can go on while another one is in front, in the same folder or in another one. `open_chats::actor::OpenChats` owns the list, and a front end reaches it through `Chats`, which `Engine::chats` gives. It knows no window.

- **There is one list, however many engines run.** The person is at one chat, so one owner says which. Each chat names the engine it is open in (`Chat::engine`, an `EngineId`), and what an engine's chats stand on (`Ground`) comes along with the wish to open one. An engine is started with its first chat (`OpenList::begin`). What is read through `Chats` tells of the chats of all engines, and what is opened through it is opened in its own. An engine that stops closes its own chats, and the others go on.

- **It is asked, and it publishes.** `Chats::open`, `open_saved`, `show`, `let_go` and `leave` each ask the actor. A chat whose own model the engine did not have says so itself (`Chat::stood_in_for`), so whoever shows one that was opened anew, after it failed, holds what is sent until the person has said what answers (`Next::misses`). What is open is an `OpenNow`: every chat with how it stands (`Stands`: open, behind, leaving, failed) and the one in front. A `Chat` is what a front end needs of one: its bridge, its files, its pictures, its calls. `Engine::carried`, `calls`, `session` and the others speak of the one that is in front, or was last in this engine (`Chats::front`).
- **Opening and closing are done beside the actor**, in tasks it tracks, which tell it what came of them. So one chat can be opened while another is still being saved. A saved chat that is open already is given as it is, and one that is just being opened or closed is waited for. So it is never open twice.
- **An opening that fails leaves nothing.** `Ground::open` notes what there is of the chat so far (`Begun`), and lets go of all of it: the session, the actors, the memory and the claim in the store. The other chats go on.
- **A chat that cannot go on is shown as failed.** A supervisor gives up on an actor that fails too often. When that is the front, or the supervisor itself ends, `open-chats` hears of it, marks the chat and closes its session, which saves what it can. It stays in the list until somebody leaves it or opens it again from the store. What it was asked and the store does not have waits again then, before what waited already (`library::left_waiting`). A chat without its caller or its pictures can still be used, so it stays open.
- **All of them close side by side** as the engine stops, so three take no longer than one. Where `open-chats` itself does not run any more, `Chats::leave_all` closes what was in the list without it.
- **A chat the person turns away from goes on.** `Chats::let_go` stops nothing. The chat stands `Behind`, and its session is told to close once its work is done (`Session::close_when_done`), which it never does over a question that waits for the person or over something that could not be saved. What the person did last in the chat reaches the session first: `Chat::all_there` waits until the bridge has carried it and the front says that nothing is on its way (`ChatView::has_more_to_do`). One task looks after each such chat. It also takes the word back when the person returns, so the session is never told the two in the wrong order. `open` and `show` answer once it has.
- **What nobody saw stays.** When such a chat closes, what came of it is a `Done` in the list: how its work ended, the messages it gave back and the choice it did not take. `Seen` says how much of that the front end had shown when it let go. A `Done` goes when the chat is opened again, and the new opening has what was given back. Nothing is kept of work that the person stopped.
- **The person is at one chat.** A front end says once whether they are there (`Chats::person`), and `open-chats` tells each chat what that means for it: a person who is at the window is `Elsewhere` for every chat but the one in front. So a chat behind another calls them back like one behind another window does. How the work of each chat stands is in the list as well (`OpenOne::standing`).
- **Nobody opens a chat for nothing.** The task that opened one waits until `open-chats` has it in the list, and closes it when that actor was cut off before. So no chat runs that nobody knows of.
- **An `open-chats` that is started again goes on.** The list is the value it publishes, which outlives it. It watches over the chats that are open, looks after those that were let go of and finishes closing those it was closing.

How the window makes use of it:

- **Another chat is gone to, whatever its folder.** `ui::shell::beside` has the chat opened, or shown when it is open already, while the window still shows the one the person is in (`engines::Way::go_to`). So a chat that cannot be opened, or a folder whose engine does not start, costs them nothing. An engine that has to start takes a while: the window says what it waits for, and the person can stay, which lets go of the chat when it comes. Then the window takes the new chat's bridge, with the folder, the settings, the models and the files of the engine it is in (`Came`), `ChatWindow::turn_away` gives up the old one, and the shell lets go of that chat. From then on nothing the person does reaches it. It is let go of only after the other is shown, and the next switch waits for that, so `open-chats` never hears the two in the wrong order.
- **What only the chat has keeps it open.** The runs of a turn (`checks::runs`) report to the chat that asked for them. `OpenOne::runs` says how they stand while the person is away: they count as work, and once they are over the chat stays open, marked as finished, until the person has been there to look.
- **An engine is started again only for what needs one:** a model that the one of the folder cannot take, and a setting or a server that is read as an engine starts (`ChatWindow::starts_over`). Only the engine of that folder stops for a model, and the others go on. The other kind needs what all of them share to be set up anew, so it waits until no other engine runs and nothing in this one would be lost: it never stops a chat by itself.
- **What is in the way is said, and stays.** A chat that is picked can need another engine than the one of its folder (`NotHere::NeedsAnotherEngine`). That one is replaced (`Way::open_anew`) when `Loses` is nothing. Else a line names each chat that works or waits for an answer there, and the kept questions, and the chat is not opened (`ui::in_the_way`).
- **Kept questions of another folder have a way to them.** An engine whose last chat is closed goes on for them, so the sidebar leads to each folder that has something of them (`EnginesNow::questions_beside`), and "Clear the result" on their page lets go of it. The engine stops then, unless a chat is open in it.
- **Leaving a chat asks nothing. Stopping the engine does, once.** `ui::leaving::Stakes` has what the chat in front would lose, the names of the others that would lose something, turns that are run again, and a comparison that runs. The runs of a turn are saved nowhere, so they count until the person has looked at what they came to (`AtStake`), also once they are over: a changed setting does not start another engine over them by itself. The card reads it as it stands, as it does for one chat.
- **The list says how each chat stands**, from `OpenOne::shows` and the `Done`s: working, needs an answer, finished, failed. The last two stay until the chat is opened. A chat at work that is in no saved list yet has a row of its own, or nobody could go back to it.
- **A chat behind another is never answered from outside.** A line over the message box names the chats that wait for an answer and leads to the first of them. `ui::others` has the words, and compares how the chats stood with how they stand now, so a desktop notification comes once, and only while the window is not in use.
- **Two chats at work in one folder say so.** The session knows which others of its engine are at work, and the chat passes that on (`ChatView::others_at_work`). `OpenNow::holding` finds the chat for its name. `ui::others::WorkBeside` remembers of which ones the person was told, and `Seen::beside` keeps that while they are elsewhere, so it is said once of each. A question that waits says it itself. It is only said: nothing is locked or refused.

`tests/several_chats.rs` has two chats at work and fails one of them in the middle of a turn, and closes three at once. It also has each chat know that the other is at work. The tests beside `open_chats::actor` end that actor itself.

## The bridge

`bridge` is the only connection between the window and the actors. It is handed to the window once, when the engine has started (see "Opening the window").

| Direction | What | Carried by | Why this one |
| --- | --- | --- | --- |
| Window to actors | `Intent` | An unbounded queue | Every intent matters and their order matters. Sending never blocks the main thread. A person cannot type fast enough to make the queue long. |
| Actors to window | `ChatView` | A watch channel: the latest value only | When pieces of an answer arrive faster than the window draws, the window skips to the newest view. No backlog can build up, so streaming stays smooth however fast the model is. |

The settings have a channel of the same kind beside it: the settings actor publishes a `SettingsView` on a watch channel and `Engine::settings` hands out a reader. What the person does on the page goes the other way through a queue of the same kind as the chat's: `settings::Intents`, which a tracked task (`settings::actor::carry`) carries to the settings actor, following it across a restart.

A task tracked by the chat's supervisor takes intents off the queue and sends them to the front. It asks the supervisor for the front's current handle each time, because a handle names one incarnation of an actor and goes stale across a restart. What opens the chat tells the session that somebody can be asked (`Session::attend`), for as long as the chat is open. A tool call that needs a yes is refused by the engine while nobody can be asked, so this is held with the open chat (`opening::Open`), which lasts, and not by a front, which may start again, or by a window.

## One streamed turn

```mermaid
sequenceDiagram
    actor Person
    participant W as ChatWindow
    participant F as front
    participant S as the engine's session
    participant E as the engine's other actors

    Person->>W: Enter
    W->>F: Intent::Submit
    Note over F: into the outbox, and out again
    F->>S: Submit (question)
    S-->>F: View (question, a turn that runs)
    F-->>W: ChatView (question, step Sending)
    S->>E: the turn, with its record and its files
    loop every 100 ms
        F->>F: Tick (send_every)
        F-->>W: ChatView (elapsed time)
    end
    loop as the answer grows
        E->>S: pieces of the answer
        S-->>F: View (longer answer)
        F-->>W: ChatView (longer answer)
    end
    E->>S: the turn has ended
    Note over S: saves the turn with its note
    S-->>F: View (the answer's row, last_turn)
    F->>E: a tracked task asks what was used
    E-->>F: Recounted (caps and spend)
    F-->>W: ChatView (answer with its receipt)
```

**A view is the whole chat.** The session publishes a `View` on a watch channel, at most every 40 ms while a model writes. A task the front tracks waits on it and sends the front `Moved`. The front then takes the newest view, whichever that is, so a slow front skips views and never falls behind.

**What is drawn.** `Drawing::draw` takes the `View`, what the app knows besides (`Known`) and the time. `Known` holds what a command prints while it runs, the pictures left out of a message, the pictures a model was not shown, how a turn was asked, spending and caps. A `Drawing` keeps three things between two views: since when each question has been open, what was seen of a turn while it ran and is gone from the view afterwards, and the rows it made last, so that a piece of an answer does not make every finished row anew.

**A turn's end is shown with its count.** Where the engine keeps a count, the front asks for it when a turn has ended and holds back the view until the answer is there, or until the engine did not say. So an answer never stands beside the figures from before it.

**In the order the person did it.** What the person does goes through the front's outbox (`chat::outbox`), a plain value. Most of it leaves at once. Two things take a moment first: a message that names pictures, which are read, and a choice of model or effort, which the session takes only after it has looked up what the setup allows. What comes behind one of these waits for it. When the session does not take another model, it holds what waited there, and says why (`view.settings.not_made`). A message that reaches it later goes to the model that is still there. So a message the person sent before the answer was known leaves the outbox with `Hold` behind it, and waits in the session until the person sends it. Another try, and the word to send the next message, are dropped then, since they would send something to the model the person wanted to leave. An effort that was not taken changes nothing about where a message goes, so it holds nothing. The window says why a choice was not taken (`ChatView::not_taken`), or has that beside the messages the session holds. A stop and an answer to a question are about what is on screen, so they go past the outbox.

**A message the chat does not take goes back to the person.** The box is empty as soon as a message is sent, so the front keeps the text until the session has said that it has it (`Submitted`), or shows it. The session can refuse one, for a picture no model takes or while the chat goes back. A closed session takes nothing, and `Session::running` says so. And an answer is lost when the session's supervisor starts it again in between, so the front looks once more after a while, by a timer of its own (`send_after`). In each of these cases the message is in `ChatView::returned` with the reason, and the window puts it back in the box. That also ends every wait: a chat that moves to another engine waits until the session has all the person sent, and none of it stays open for ever.

**Stopping.** `Esc` sends `Intent::Stop`. The front names the row that runs (`Stop { row }`), so a stop that comes late never ends the turn after it. What had arrived stays on screen.

**Trying again.** `Intent::Retry` puts the last question to the model again. `ChatView::retry` says what that would be, so a front end only has to offer it: `TryAgain` for a question with no answer, `AskAgain` for one that was answered. An answered question is submitted once more. One with no answer keeps its row and the row of the try before, so a question can have several answers in a row. The window draws them in one turn. How the model is asked again is the engine's.

**Messages that wait.** One thing runs at a time, and what the person sends meanwhile waits in the session, by the engine's rules (`acton_ai::input::MessageQueue`). `chat::Queue` is that value with the names of the rows in it:

- *A question goes into the running turn*, at the next pause of it. The view says where it went in (`Added`), and it is drawn there (`Said`). A command waits for the end of the turn (`Goes::AfterTheTurn`), and so does what stands behind it.
- *What lets the next one go.* When a turn ends with messages still waiting, an answer that arrived or was stopped does. One that failed holds them all, and `Intent::SendNext` sends the first. A command of the person's own changes neither.
- *Nothing read back is ever run.* Only what the person entered is sent as `Submit`, which is where a `!` in front makes a command of it. Nothing read from a saved chat gets into the queue, and nothing in it is saved.
- *Taking one back is asked for, not done by the window.* `Intent::TakeBack` names the message, and the next view says what was taken (`Queue::taken`). If the message went first, or is on its way into the turn, nothing comes back, so a message is never both sent and in the box.
- *Another model.* A pick made while messages wait pauses them (`Intent::Pause`) until that model has taken over, and `Intent::GoOn` lets them go. When it did not take over, `Intent::Hold` leaves them with the person. When it needs a new engine, the window sends `Intent::HandOver` and stops the engine only when a view says `is_handed_over`: the front says so once the session has answered for every message the person sent before. The queue goes along in `Carried`. The next engine keeps them until its window says `GoOn`.

`ui::queued` draws the list. `acton_ai::input::Recall` is the way back through earlier messages with `Up` and `Down`, a plain value the window keeps, since what stands in the box is the window's alone. `acton_ai::input::Search`, which finds one by its letters, is another (`ui::searching`). What was typed in other chats comes from the engine ("What the person typed" below).

**A command of the person's own.** A submitted text that starts with `!` is a command. The session has the engine's `shell` actor run it, in the folder the tools work in, puts it on record for the model and saves it. What it prints comes to the front, which is named in the `Submit`:

- `CommandPrinted` brings the next lines. The front shows them and answers `OutputShown` through the reply envelope, which is what lets the shell send more. A command that prints faster than the window draws is so held back and never fills a mailbox.
- `ChatView::running` is the command that runs, and a settled one is a row of `Role::Command` with its output (`own_command::Ran`). Colors are kept as what the command asked for (`shell::Paint`), and only `Palette::terminal` turns them into colors of this window. The output with its colors is the front's. In a chat that is opened again it is what the model was told of it.

**Closing.** The window does not close at once. It starts the engine's shutdown on the workers and quits when that has finished, or after five seconds if it has not. The shutdown closes the session first, while the engine still answers: it hangs up the turn, saves what is not saved, has the last record written and lets go of the chat. Then the queues from the window are closed, which ends the tasks that carry them, and the app's own actors stop. The engine is last.

**An end nobody asked for in the window.** A shutdown, a logout and a closed terminal end the app with a signal, and the desktop can go away under the window. `program_end::ProgramEnd` sees to it that the words a person has already seen are saved then. It knows no window.

- `ProgramEnd::listen` starts a task on the workers that waits for `SIGTERM`, `SIGHUP` and `SIGINT`. The listening is the engine's (`acton_ai::ending::EndSignals`): one the app was started to ignore stays ignored, as `nohup` and a shell's `&` do it. On Linux the system says which these are. On macOS a shell is started for a moment to find out.
- When the end comes, a `watch` says so to two sides. The window closes the way its close button closes it. And the guard of each engine (`Shutdown::guarded_by`) has the session of every open chat cut off its turn (`Session::cut_off`), side by side, which saves each answer as far as it got. The guard runs on the workers, so it needs no window that still answers. `Shutdown::begin` waits for it, so the turn says that the app ended and not that the person left.
- When the desktop goes away first there may be no signal. GPUI then quits, and `ProgramEnd::save_all`, called as it quits, has the guards do the same and waits for them.
- The app ends at the latest 4.5 seconds after the signal, whatever has not stopped by then, because some systems kill a program after five. A second signal ends it at once.
- The guard is a task and no actor: it owns nothing and only waits for the end, and it is over when the engine has stopped. `tests/cut_off.rs` sends each signal to a program in the middle of an answer and opens the chat again.

## Tools and approvals

`trust` is the one module that knows the safety rules, and the rules are the engine's own, the ones the `acton-ai` command follows too: which tools can change something (`acton_ai::approval::needs_approval`), and the folder, the sandbox and the built-in tools as one call (`ActonAIBuilder::safe_start`, in `engine::configured`). With it goes the engine's own approval desk (`acton_ai::approval::desk`, given with `SafeStart::ask_through`), which rules on every call and refuses a change until someone can be asked. The app has no rules of its own beside the desk's. It asks for one thing: `never_unasked`, so that "auto" is "ask". What there is to show of a call is the engine's too (`approval::call_parts`): its arguments by name, the lines of a change, and where what is long is cut. The app has the drawing (`ui::calls`) and the words (`ui::came`).

**Where tools work.** The tools are confined to one folder, the one the app was started in or the one named with `--workspace`. Started in the home folder or in `/`, the model gets no tools at all, and the header says why and offers "Choose a folder". The title bar names the folder. The header says what the sandbox keeps in and what happens before a change.

**What the sandbox really does.** The engine's sandbox runs a call in a process of its own with a cleaned environment, and asks the kernel to keep that process's writes inside the folder. By default it goes on without the kernel's part where there is none. So "a sandbox is configured" is an intention and not a fact. The engine asks the kernel itself and says what is in force (`ActonAI::safeguards`), and the app has the words for it (`trust::held` and `trust::holds`). The header says "sandbox on" only when the kernel confines, "sandbox partial" when the call only runs apart, and "sandbox off" when there is none. Every question repeats it as a sentence.

**MCP servers are the engine's.** The engine starts each server of the setup as a supervised actor, restarts one that dies, gives the model their tools and stops them in order when it shuts down. The app keeps no actor and no process of its own for them. It does five things around that:

- *It starts none where the model has no tools.* There is no approval desk then, so a call would run without a question. `engine::configured` takes the servers out of the setup in that case.
- *It says where a program starts.* `servers::started_in` fills in the tools' folder for a server with no `cwd`, which is the folder the command starts it in. A window is often started somewhere else.
- *It says whose tool a call is.* `servers::connected` lists the servers the engine is connected to, with the tools each offers, and `Tools::On` carries the list to the front end. The question about a call is worded from it (`ui::format::given_to`), because the folder and the sandbox named for a built-in tool hold no server.
- *It starts without one that fails.* The engine leaves out what does not work (`ActonAIBuilder::start_without_what_failed`) and says so as it starts. `missing::Missing` keeps that as data, for the servers and for the paths of skills. The reason is the engine's, which names an address by its host alone, with every key the engine knows taken out. `Tools::On` carries it, and the header and the settings page say what is missing.
- *It shows no key.* A server's arguments, its environment and all of its address but the host stay out of the list, since a setup may have a key in any of them.

Which web pages a turn drew on is worked out once, from its calls, when the turn ends (`chat::tools::sources`). The reading of the calls and the list are the engine's (`acton_ai::session::note::TurnSources`). The list is part of the answer's row and of the note saved with the turn, because a saved chat keeps only the start of a long page and the rest is what says how far it was read. A turn saved before there was a list gets one from its calls, if all of them were kept whole, and none otherwise.

**Skills are the engine's too.** The engine reads the files as it starts, those a setup names and those in the person's and the project's `.agents/skills` (`skills::Places`), and gives the model a tool that lists them and one that returns the text of a skill. It also fills in what the person wrote behind a name. The app does this around it:

- *It says where to look.* `skills::looked_for_in` puts the tools' folder in front of a path written without one, because the command looks in the folder it was started in. `engine::configured` takes the section out where the model has no tools. The model is told in a sentence when to look (`skills::told`), only where the chat has some it may use as it is opened. When the first one appears later, the model gets the two tools and hears of the skill with the next question, without that sentence: the prompt stays as it is, and so does what the provider has cached of it.
- *It starts one for the person.* Which skills there are, which fit a name that is being typed and what a line does with one are the engine's answers (`SkillRegistry::all`, `offered` and `starts`), the same as in the command. The chat's front actor asks about each line the person typed, and about nothing else. The skill goes with the question (`Question::with_skill`), through the queue and into the saved chat, and comes back on the row it belongs to.
- *It asks about a project's.* The engine keeps such a skill from the model until the person says yes. The front actor hands back a message that would start one (`NotSent::AsksFirst`), so a front end that forgets to ask gives nothing away. The window asks before it sends.
- *It says what changed.* The engine's session looks at the folders before each question and puts what came, changed or went in a note to the model. That note is a row of the saved chat (`What::SkillsChanged`), and `chat::drawing` puts it with the answer that comes after it, as it does with news of the project's memory. The window writes the line from the names the row has, never from the model's text.
- *It has the engine look again.* The window asks for a look when the person begins to type a `/` and when they open the settings (`Answers::look`), and a list that is open takes in what is found. A message that calls something by its name waits in the front actor's outbox for a look of its own (`Errand::Look`), so it starts a skill nobody has seen yet (the session's own look comes too late for that), and what is sent after it stays after it.
- *It carries the answers.* `skills::Bridge` has a queue for the answers and a `watch` with what the engine has read. `skills::Carrier` hands the answers on one after the other, as work that `workspace` tracks. The engine's own actor keeps them, in the file the command uses, and decides what is in use. The window learns from the same view whether an answer counts (`SkillsView::became`), and sends the message only then.

A yes to a project's skill that has changed since the person was shown it does not count. The window says so and asks about the text that is there now.

Whether a call is asked about is the engine's own rule (`needs_approval`), which asks for every tool of a server. `tests/mcp_servers.rs` checks it with a small server that notes each call it gets in a file.

**Whose setup counts.** Only a file in the person's own configuration folder is read: the app's, then the `acton-ai` command's. The command also reads `acton-ai.toml` in the folder it is started in, and the app does not. Such a file comes with the folder, and a setup can name the server the conversation is sent to, switch the sandbox off and list tools that run unasked. A cloned repository could otherwise have a command run on the first message with no click. `setup::candidates` marks that file `Origin::Folder`, `setup::first_existing` passes it over, and the window names it as left unread: in the row under the input box, or on the "no model is set up" screen with how to adopt it.

**What the person's setup decides.** `[cli] approval = "deny"` refuses every call that can change something, and the header says "refuses changes". A `[tool_policy]` with an `allow` list is the person's standing yes in writing: the engine's own rules refuse the rest, its desk lets the listed ones run and nobody is asked. The header then says "runs the tools your setup lists without asking". A "deny" that the person sets while the chat is open comes before the list, as it does in the command. A chat that began with "deny" goes over to the list once the person sets "ask", again as in the command, and the header says so (`Start::by_list`). The engine's checks for a saved sign-in allow for that from the start: where the setup lists tools, a folder around a sign-in has none, also while changes are refused. Everything else asks, including "auto": the app may be stricter than the file, never looser. The file's sandbox and tool rules are passed to the engine as they are.

**Who owns the rule.** The engine's approval desk does, and the settings page can change it while the engine runs. The engine is told the rule as its one setting `cli.approval` (`setup::with_approval`): the window's own rule (`trust::Changes::mode`), never the file's word, so a file that says "auto" is handed on as "ask". The rest of `[cli]` stays out. The engine's keeper lists the setting, takes a change to it, tells the desk and announces the change as `ConfigChanged`. The desk publishes the rule it goes by on a `watch` channel (`Approvals::watch_mode`), and `trust::rule::Rule` is the app's way to it. The front and the settings actor each follow it with a tracked task that sends every change on as a message (`Ruled`). They keep a copy only to say in the window what holds (`ChatView.changes` and the setting's line). "deny" refuses and every other mode asks, which is what the desk does under `never_unasked` with an "auto" that reaches the engine by another road. A front that is started again goes on with the rule its last incarnation published and is told the present one as it starts. What the desk says is shown and not what the keeper lists, because engines of several folders share one list, and one that was launched with a stricter rule keeps it until a person sets another (`settings::here::as_ruled`). A question that is on screen when "deny" arrives stays for the person, who can see it. A changed rule ends every "always" given before.

**What the person is shown.** The engine's `approval::call_parts` turns a call's arguments into what the card draws. Every argument is there by name. An edit is the lines that go and come. A write is every line it writes, marked as replacing the whole file, because the lines alone would read as an addition. What is long keeps its start and its end with a count between, and "Show all" draws it whole (`Extent::Whole`). Past 200,000 bytes a call cannot be drawn whole, and the engine's desk refuses it without asking (`approval::too_long_to_ask`): what cannot be read in full cannot be allowed. Should such a question reach the card all the same, the two allowing buttons are off.

**How a question travels.**

```mermaid
sequenceDiagram
    actor Person
    participant W as ChatWindow
    participant F as front
    participant S as the engine's session
    participant D as approval desk

    Note over D: a call needs a yes
    D->>S: Question (with a ticket)
    S-->>F: View (asked_calls)
    Note over F: Drawing gives it an approval id<br/>and notes the time
    F-->>W: ChatView (the call, waiting on you)
    Person->>W: Allow once
    W->>F: Intent::Answer (approval id, yes)
    Note over F: Drawing finds the ticket
    F->>S: AnswerCall (ticket, yes)
    S->>D: Answered
    Note over D: the call runs
    S-->>F: View (the call with its result)
    F-->>W: ChatView
```

The desk is the engine's actor, and the engine's session stands at it for the chat. The session shows what is asked in its view (`View::asked_calls`), each question with the ticket the desk gave it, and takes it out when the engine gives the call up, as it does with a turn that is stopped. `Drawing` shows each under an approval id of its own (made with `mti`) and remembers since when it has been open. An answer in the first half second does not count.

The desk also announces how it settled each call, as `CallAnswered` on the broker. The front reads from it which tools the person said "always" to.

**A question of an agent's.** A model can hand work to an agent, and the agent's own calls are asked about too. The session says for each which turn began the work (`AskedCall::begun_by`), and `Drawing` gives it one of two places:

- *In the answer it works for*, while that answer is on its way (`LiveView::for_agents`). It comes after what stood there when it was asked, and carries the agent's name on its line and in the question. The engine notes only what the person answered, not how the call went, so the line claims no more than that. The note is kept with the answer.
- *On its own* (`ChatView::alone`), when the turn that began it is over or nobody knows it. No answer waits for such a question, so `ui::alone` shows it between the transcript and the message box, wherever the transcript is scrolled to. It is announced like any other, and Settings and the other pages say that the chat waits.

Every open question of the session has one of these places, so none can wait unseen. `tests/drawn_from_session.rs` has a real agent ask through a real session. The app itself starts no agents yet, so neither shows until it does.

**No answer means no.** Each of these refuses the call, and `tests/tool_approval.rs` checks them against the real engine:

- `Esc` or Stop while a question waits. The engine gives the call up with its turn, and the window shows it as not answered. Nothing is said to the desk in the person's name.
- The window closes. Shutdown closes the session, which hangs up the turn.
- Nobody can be asked: the engine refuses a change while no window attends the session (see "The bridge").

A front that is started again changes none of this. The question stays with the session, and the next front shows it anew, with its half second.

**An answer names its question.** The window sends back the approval id it was shown. An id nobody knows (a click that arrived after the question was gone) changes nothing, so a late yes can never approve the next call. Several calls can wait at once. The desk asks about one at a time, so the others show as running until it is their turn.

**"Always allow this tool"** is kept by the desk, which does not ask about that tool again in this chat. It lasts as long as the engine does, and a changed rule ends it. The front keeps the list too (`Known::always`), for a chat that goes on in another engine: there the first question about such a tool is answered with "always" at once, unseen. It is not written anywhere. A tool the person is asked about every time has none: see "What the model can read".

**A plan first** is the engine's too. Its desk holds the chat to a `Guard`, by the conversation's id: under `PlanFirst` no tool writes a file and every command is a question, and under `EachChange` every change is one. The model shows its plan with the engine's tool `PresentPlan`, which `opening` gives to every conversation that has tools, whether a plan is wanted or not, because a list of tools that changes costs the provider's cache of the chat. What `/plan` and `/go` mean is the engine's as well (`input::PlanWords`), and so is the reading of a plan in a call (`tools::present_plan`). `plan_first` has only the switch and the list of what can be typed now. It knows nothing of the window.

- *The front asks, and the session's view answers.* `Intent::Guard` becomes the engine's `GuardChat`. What is drawn is `View::guard`, never what was pressed. When the desk could not be told, `ChatGuarded` says so, and the window does too.
- *A yes with a question before each change is two messages in one parcel.* The guard goes first (`Parcel::AnswerAndAsk`), so no call of the plan runs in between.
- *Going ahead from under an answer goes by the newest view.* `View::plan_in_answer` says that a plan was wanted and the model asked with none. The front looks at the session's view and not at the drawn one, so a second press does nothing. The guard and then the message go through the outbox, in this order.
- *An "always" from before answers none of these questions.* The desk marks each question that is put every time (`AskedCall::each_time`), and the front goes by the mark: it offers no "always" there and takes one for a yes to this call alone. The mark stays when the guard goes away while the question is open, and the note under it then says that it came up before.
- *Another engine is held to the same.* `Carried` has the guard, and `opening` tells the new desk before the session opens. If that fails, the chat does not open there: a move never makes the app looser.

**A person's no** is a decision of its own, `ApprovalDecision::Declined`, with their words or without. The engine words what the model reads (`acton_ai::approval::refusal`) and keeps the memory of it. After a plain no its turn refuses the very same call again without the hook being called, so the person is not asked twice. After a no with words the same call may come up again, because the model may have done as it was told. The memory ends with the person's next message. A finished call says why it was refused as data (`acton_ai::policy::Refused`), and what is drawn goes by that: `Consent::Declined` with the words, or `Consent::DeclinedAlready` for a call the engine refused unasked. Nothing is inferred from the text the model was given, with one exception: a call that came before the person agreed to a plan has only the reason `Refused::Other`, so `chat::noted` asks the engine whether the text is its own refusal for that (`refusal::is_plan_first`) and draws `Consent::WaitsForPlan`. The note keeps the reason with the call, so a chat that is opened again says it in the same words. `tests/declined_again.rs` checks both through the real engine.

The words are typed in a field on the question's own card (`ui::reason`), one field per approval id, which the window owns. A field whose question goes away is put away with it, and its words go to the message box if that is empty. The window never shortens the words: over the engine's limit the button is off and the card says by how much.

**What a question went without.** The session says when a message reached the model without something it should have had (`View::went_without`). The turn says it, over its calls: that the project's rules could not be read, or that no copies are kept of the files it changes. A record that was not kept and news of the memory have lines of their own. This is about the running app, so a reopened chat does not say it again.

**What a stopped turn waits for.** After a stop the engine gives a tool some seconds to end, and the next message waits for it. The turn then names the tool.

**The refusals nobody gave** are worded by the engine (`acton_ai::approval::refusal`): the tool did not run, and why. They never claim the person said something they did not.

One limit of the tests: the engine's process sandbox starts the app's own binary again as the sandboxed child, which a test binary cannot stand in for. The approval tests therefore run with the sandbox off, and the sandbox is tried by hand with the real app.

### A model's proposal to change a setting

A model with tools has the engine's settings tool (`acton_ai::config::tool`). Reading is all it can do by itself. A proposal goes to the person, and the parts are divided like this:

- **The engine holds the rules.** Its proposals actor decides whether a setting may be proposed, whether the value fits, whether it is in force already and whether the person said no to it before. The app lets it take proposals for the effort and the temperature (`engine::settings_tool`). The provider is left out: which one answers decides where the chat is sent, and the window asks about that itself.
- **The engine's session holds the question** (`View::asked_settings`), beside the questions about tool calls. `Drawing` shows it by the same rules: an answer names its proposal, and none is taken before the question has been up for a moment. Stopping the turn takes it back. `chat::proposal` has the question and the answers and says nothing of how they look, so another front end can put them its own way.
- **The engine makes the change.** The front sends the answer (`AnswerSetting`: no, for this chat, or as the default). What the person writes with a no goes along with it (`Verdict::NoSaying`), and the session puts it into the running turn as their next message. The app sends no second message and draws the words where the session says they went in. The session gives the chat another effort or has the provider take another temperature, has the file written if asked, and tells the model what came of it.
- **A yes for this chat stays with the chat.** The session keeps the effort or the temperature among the chat's own settings and saves it with the chat, so the button says "Use in this chat". See "What a chat keeps for itself". A temperature the chat holds comes before the one of the settings, so nothing is offered to be saved over it.
- **The engine knows what the chat holds**, because its session holds the effort. A message the person sends is what lets a declined value be proposed again, and the session sees to that too.

**No answer changes nothing.** `tests/settings_proposals.rs` checks a yes, a no, a stop, closing the app and a front that was started again against the real engine, by what the next request carries and what the setup file says.

**The model's words stay apart.** The question on the card is the window's own and is made from the setting and the two values (`ui::proposal::question`). The reason the model gave stands under a label that says whose words they are. The engine's `config::tool::proposal_parts` shortens a long one, and "Show all" draws it whole.

A setup that lists the tools that may run is left as it is. The engine does not offer the settings tool to a model whose setup lists others and not this one.

### The person's own instructions

`default_system_prompt` of the setup file takes the place of the app's opening words, and what is true of the window whatever anybody writes stays after it (`engine::system_prompt`): how answers are shown, the tools' folder, the skills. It comes from a file of the person's own, since a setup file that came with the folder is not read, so nobody is asked. A project's `AGENTS.md` and the facts stand after it.

### A project's AGENTS.md

Such a file comes with the folder, and its text goes in front of every question, so the person is asked before it counts. The engine's library does the work: one actor for each chat finds and reads the files and says what is in force (`acton_ai::instructions::InstructionFiles`), and another keeps what the person answered (`acton_ai::agreements`, an actor, on the file that is there for every front end of the engine, `agreements::shared_file`). Which file a run uses is one pure function, `library::place::answers`: a trial, a stand-in and a scripted run never touch the person's. The app decides whether a chat uses such files at all (`instructions::Wanted`), starts the actor under `workspace`, and gives a window two ends outside the actors: a feed of the engine's `InstructionsView`, and a queue whose carrier sends the engine's messages. The words and the card are in `ui::guidance`.

- *A question waits for a look that is at least as new as itself.* The engine's session asks `InForceNow` before it sends. The actor numbers its looks at the files, starts one for the question and replies when that look or a later one is back, so a file that changed a second ago is not used as it was. A look never starts while an answer is being kept: it follows the answer. When the actor does not reply in time, the question goes without any file.
- *What was shown is what is agreed to.* A file is read once per look, and that text is shown, hashed for the answer and given to the model. An answer about a file that is no longer the one on disk is not taken.
- *What is put off or read is the engine's to remember.* `DecideLater` and `LeftOutTold` go to its actor, which passes over the file in `InstructionsView::next` and takes what was read out of `InstructionsView::news`. The app keeps no list of either. Both last for the chat, or until the file changes.
- *An answer that could not be kept is not asked about in a loop.* The card stays, says why, and waits for the person.
- *Nothing waits in a handler.* The engine looks and keeps beside its mailbox. The carrier sends the person's answer and does not wait for a reply: what came of it is in the view.
- *It is not part of the chat.* The text is put into the conversation's system prompt before a turn and never saved with it. The names and fingerprints of the files go with the turn for the engine's audit trail.
- *The answers are out of the file tools' reach.* Their folder is closed to them as one of the app's own (`library::place::folders_here`), in every chat, also in one that uses no such file: an answer counts in the chats that come later. A shell command that the person allows can still reach them from a folder around them, or with the sandbox off.
- *Another front end needs only the feed and the intents.* `Engine::instructions` and `Engine::instruction_intents` are all the window has. `tests/agents_file.rs` has no more than that either.

### What is remembered about a project

Two actors of the engine's do the work (`acton_ai::memory`). `FactStore` owns the facts, on the file the `acton-ai` command uses. `ProjectMemory` knows what this one chat has been told of them, and the model's memory tools send their calls to it. `memory::chat` starts both for a chat and asks them, `memory` says which facts a run uses and why a chat has none, and `ui::remembered` has the words. The app adds one actor, `memory::desk`, for a person who goes through the facts.

- *Which facts a run uses is one pure function*, `library::place::facts`, with the same rule as for the chats: only the person's own run on a real model opens theirs.
- *A chat opens without it when it cannot be had.* `Engine::memory` gives the reason as a value, and any front end words it.
- *What changed elsewhere is asked for by the engine's session*, just before the question goes out. It is put into the conversation as a note of its own, and the memory gives the same news again until it hears that this was done. So the question waits for it a few seconds and no longer, and news that comes too late comes with the next one. Another try at a question asks for none: the note would stand behind the question it was meant for. A stop does not wait for the answer.
- *A question about a fact has the fact in it.* The engine's desk looks the fact up before it asks about a correction, and shows it among the call's arguments (`Approvals::show_facts_of`). `memory::lifted_fact` takes it out of them again, because the card has a place of its own for it. So the card holds the text as it is now. When the fact is gone, or was changed since the model read it, nobody is asked and the model is told why.
- *The file is out of the file tools' reach*, in every chat, also in one that uses no facts: a fact counts in the chats that come later, and only the memory tools show the person what it will say. The one exception is a chat whose tools work inside the folder of the facts, since closing it would leave them nothing.
- *A person goes through the facts by way of an actor of their own.* `memory::desk` owns a `FactsState`, which is pure (`memory::facts`), publishes a `FactsView` and takes `Intent`s, so another front end needs only `Engine::facts`. Its handlers start tracked tasks and never wait. The engine's `FactWatch` tells it what changed elsewhere, and runs only while somebody looks.
- *The desk uses the chat's store, or opens one of its own at the first look.* A chat with memory turned off can still show the facts, and a chat nobody looks in opens nothing. A store it opened stops with it.
- *A person's correction names the revision they saw.* The store refuses it when the fact has moved on, and the desk shows the fact as it is now. A change that was sent is seen through when the engine stops, since the person asked for it.
- *What a tag may be, and which facts have it, is for the engine to say* (`fact_tags`, `search_facts`). The app adds how a line of tags is read (`memory::facts::tags_in`). Which tags the person wants to see is the front end's own and never reaches the actor.
- *The history is read only while somebody wants to see it*, and again after each change (`Intent::ShowPast`, `memory::facts::Past`). Every look has a number, and only the answer to the latest one counts, since two can be under way. What a fact that is gone said can be erased there. `memory::facts::can_be_erased` says for which line, and the engine refuses it for a fact that is still saved.
- *What a file with all of it holds is the engine's* (`ExportFacts`, `FactExport::to_json`). `Intent::Save` names a file the person chose, a tracked task of the desk writes it, and `FactsView::to_file` says what came of it. The system's own window asks for the file, and before one that is there is written over.
- *The other projects are read once, when the facts are opened* (`FactsView::elsewhere`). They stand beside the facts, so a list that cannot be read goes to the log and leaves the page as it is.
- `tests/project_memory.rs` has all of it with the real engine, on facts of its own.

### Files and pictures in a message

The engine's `ProjectFiles` does the work (`acton_ai::mention`). It looks through the folder beside its mailbox, says what fits the letters behind an `@`, and reads the pictures a text names. It reaches what the model's file tools reach, and the pictures the person dropped or pasted. A chat whose model has no tools has no such actor. `mention` starts it under `workspace` and gives a window two ends outside the actors: a queue of what its list is `Looking` for and a feed of the engine's `FilesFound`.

- *When a list is open and what a pick does is the engine's*, `acton_ai::mention::Picker`, a plain value the window keeps. The message box only says that something in it changed, so `ui::mentions::Files` tells what was typed from what was put there or pasted, which opens no list. A pick that is faster than the files waits for them: then the file goes in, or, where none fits, Enter sends the message.
- *What was dropped or pasted is the person's word for that file.* The path goes in the box as text first, and the engine is asked beside it (`ReadPaste`) whether it is of a picture. From then on `ProjectFiles` sends that picture wherever it is, and no other. `ui::drops::Drops`, a plain value, keeps where each paste stands until its answer comes and which pictures the text names. Another engine knows nothing of it, so a draft that moves to one takes its pastes along (`Brought::dropped`) and they are asked about again. In a command nothing is asked, and a dropped name is quoted, since a file's name is anybody's to choose.
- *A copied picture that is no file stands beside the text, not in it.* `ui::copied::Beside`, a plain value, keeps the pictures in the order they go. Each is looked at on one of gpui's background threads, since that takes a while for a large one: the engine checks it as it checks a file, after a BMP or TIFF picture is written anew as PNG, and makes the small version the window draws (`copied` and `small` of `acton_ai::mention`). A message that is sent before that waits for it, unless the person changes it meanwhile. The pictures go in an intent of their own (`Intent::SubmitWith`), which is never a command. The engine puts them before the ones the text names, and tells them apart (`Question::attached`). So a message that is taken back, that did not go or that the chat went back to gives the copied ones back beside the box, and the named ones by their names. They move to another engine with the draft (`Brought::pictures`). What gpui keeps of a small version is let go with it.
- *A drag from another window has to count as the pointer.* After a key was pressed gpui takes nothing to be under the pointer until it moves, and a file that is dragged in doesn't count. `ChatWindow::files_are_over` sees to it.
- *Pictures are read when the message is sent*, by a task the front tracks (`PrepareMessage`), and not when a file is picked. So a message that waits in line has the picture as it was when the person sent it, and what they send after it does not overtake it (`chat::outbox`). When the reading fails or takes too long, the message goes without the pictures its text names and the person is told.
- *What went along is data.* `Attached` has how many pictures went and which stayed behind and why, the front keeps it for the question's row (`Known`), and `ui::mentions` has the words.
- *A refused picture does not end the chat.* The engine's session leaves out what the model's service refuses and asks again. What it left out is data too: `Unseen` has the names and the counts, `Drawing` puts it on the answer's row, and `ui::mentions` has the words. It is told once. It is not saved, so a chat that is opened again does not repeat it.
- *Another try sends the same message.* The question that stands in the history is taken as it is, with its pictures, and no file is read again. The engine compares whole messages to see that it is the same question.
- *A saved chat holds the pictures*, since they are part of the message. Which ones were left out is not saved, so a chat that is opened again says only how many went.
- `tests/files_and_pictures.rs` follows a picture through the real engine: found, sent, sent again after a failure, saved and opened again.

### Pictures in an answer

The engine finds the pictures an answer names, reads them and says how each one stands (`acton_ai::pictures`). The window only draws them.

- *`ChatPictures` is an actor that looks at the chat as it is published.* It follows one feed of the engine's `View`. A session's own feed ends when the chat goes back and is opened again with another session, so the front publishes each view it takes in on a channel that goes on (`front::Start::sees`). A front end asks for nothing and only reads its `Feed`, which has the pictures by the row of their answer: awaited, shown, or not shown and why.
- *Nothing is loaded because an answer names it.* An address is refused before anything looks at it. A path has to stay in the chat's folder, and the file is then read by the engine's `ProjectFiles`, by the same check a picture in a message goes through. So the window shows what the model's own tools may read, and no more. The window's texts get their pictures from one function (`ui::pictures::source`), which has the ones the engine read and refuses the rest.
- *A picture is read twice at most*, once when the answer first names it, since the person should see it at once, and once when the answer is over, since a tool may have made it anew. Then it stays as it was. A chat that is opened again has only the file as it is by then, so `Hung::changed` says when that is newer than the answer.
- *What is kept has a limit* in number, bytes and points, and the oldest go first. A picture that is too large to draw is refused by its header, before it is decoded. The window claims the decoded ones and lets go of them with the answer.
- *The model is told how to show one* (`pictures::TOLD`) where the chat has tools. It is not told when a picture was refused. The person is.
- An image written as HTML is not drawn.

### Code in an answer

The engine tells the parts of a line of code apart (`acton_ai::code`), and `theme::Palette::code` says how each looks. `ui::code` puts the two together for the component library, which asks once for each code block and keeps what it was told. The library sets anew how a text looks when the theme changes, so `ui::code` hears of that and says it again. Only the code in the model's texts is colored. What a tool was given or printed stays plain.

`acton_ai::plain_math` writes the simple cases of LaTeX as plain characters when an answer is drawn. It is the engine's pure function over the Markdown: it leaves code and prices alone, and what it does not know stays as it is written. What is saved and what the model is sent keep the model's own text.

## Calling the person back

Someone who starts something long looks at another window meanwhile. When they are told something is decided in the engine's library, by the same rules as in the `acton-ai` command: `acton_ai::attention::Attention` is an actor that hears what happened (`Happening`: work began or ended, a question was asked or answered, where the person is) and broadcasts how the chat stands (`StandingChanged`) and that there is something to tell (`Notice`). It has the timers. What it hears and what it says name the conversation, and each chat has a caller of its own that listens for its own only.

- **`calling::Caller` stands between the chat and that actor.** The front and the actor that keeps the project's files publish what they show anyway. A task the caller tracks waits on those channels, and on one that says whether the person is at the window. It sends the caller a look at how things stand (`Scene`: the work that goes on, the questions that wait, the person), and only when that has changed, so pieces of an answer cost no message. The caller compares it with the last one (`Seen::turn_to`, a pure function) and says what happened in between. So neither the front nor the files know that anybody is called.
- **A question is one of three kinds**: whether a call may run, whether a setting may change as the model proposes, and whether a project's file may be used. The library knows each by a number the caller gives it.
- **A caller that is started again has seen nothing.** It has the library forget the chat (`Forget`) and says how things stand as from the start. The same goes for a chat that went back, which is another conversation from then on. A question that waits can then be told a second time, which is better than not at all.
- **A front end has a `calling::Bridge`**: `Here`, to say where the person is, and a `Feed` of `Calls`, the latest value of how the chat stands and what was last to be told. Each call has a number, so one that is read twice is told once. Neither has a word in it for the person, nor anything a person, a model or a tool wrote.
- **How it looks is the window's.** `ui::calling` has the words of a notification, the marks of the title and the line in the card. The person is there while the window is active (`observe_window_activation`). `cx.show_system_notification` posts the notification and one handler for the whole app brings the window forward when it is clicked. On Linux GPUI cannot take a notification back.
- **`[cli] notify = false`** keeps `Notice`s from being published. The engine is given that key and lists it among its settings, and `setup::calls_back` reads it.

`tests/calling_back.rs` asks the scripted model for a change while nobody is there and reads both from the bridge.

## Choosing a folder

The folder is fixed when an engine starts. Picking one in the window therefore opens a new chat in the engine of that folder, which is started when none runs there ("What starts and stops the engine of a folder" below). The chat that was open goes on until its work is done, and the count against a cap is the same one.

**Words that were not sent belong to their chat.** `Shell` keeps them in `ui::put_by::PutBy`, a plain value with an entry for each chat and one for the new chat that is in no list yet. As a window turns to another chat, the shell puts by what stands in the message box and the pictures beside it. The messages that wait stay in the chat, which sends them itself. When the engine stops, `Shell::leave_for` puts by the messages that waited as well. Both take out what was written in the chat they go to. Choosing a folder in a chat where nothing was said stays with that chat, so its words go along. `PutBy` lasts as long as the app and has exactly what was written. What is there after that comes from the engine ("What the person typed" below), and `Shell::bring_back` takes it only when the window itself knows nothing of the chat's words. A value typed on the Settings page and not used is the app's and no chat's, so it goes to the next window whatever that shows (`Brought::setting`).

A name behind an `@` is looked for in the tools' folder, so in another folder it means another file. `ui::named` takes a draft out of its folder: a picture the person dropped is written out as its full path, and the window asks the next engine's `ProjectFiles` about it as if it was dropped there. The other names stay, and a line under the message box says which folder they mean now.

## Changing the model and the effort

One engine holds every model it can: each provider of the setup, and one provider for each model of the person's plan, named `chatgpt plan: <slug>` (`models::plan_provider`). The plan's models are registered when somebody is signed in on a plan, their models had been listed by the time the engine started, and no spend cap keeps them out (`setup::cap_keeps_plan_out`).

```mermaid
flowchart LR
    W["ChatWindow<br/>list of models"] -- "Intent::AnswerWith / Reason" --> S["front"]
    S -- "set_provider / set_sampling<br/>(awaited in the handler)" --> C["Conversation<br/>(acton-ai)"]
    S -- "ChatView.answers" --> W
    W -- "Answering / Reasoning" --> SH["Shell"]
    W -- "EngineNeeded" --> SH
    SH -- "AccountIntent::Choose / Reason" --> A["account<br/>writes answering.json"]
    SH -- "engines::Way::begin(Wish)" --> E["next engine of the folder"]
```

- **The engine's session owns what answers.** `View::settings` holds the provider and the effort that the next message gets. The front draws it as `ChatView.answers`, and the window keeps no copy of its own to edit.
- **A pick is in the engine before the next question.** The front asks the session to take it (`ChooseForConversation`) from a task it tracks, and nothing the person did after the pick leaves the outbox before the answer is there. So a question sent right behind a pick is answered by what was picked. When the session did not take the model, the question is held with the person and goes to no other one by itself. A provider the engine does not have is sent to the session too, which refuses it. A turn that runs finishes where it started. The pick is not kept with the chat: the app keeps the person's pick for all of them, in its own file.
- **The list is a pure function.** `models::menu(running, account, answering, busy)` turns what the engine was started with (`models::Running`), the published sign-in and the provider that answers into lines: answers now, ready, needs a new engine, or blocked for a reason the window can say (sign in first, the cap and its file, a turn is running). `models::is_new_place` says whether handing a chat over sends it to a place it has not been sent to.
- **A model the engine lacks takes a new engine, and the chat goes with it.** The window emits `EngineNeeded`. `Shell` takes the chat from the engine between turns (`Chat::carried`: the engine's history, the session's rows and the rows as they were drawn) and has the engine of its folder replaced (`engines::Way::begin`). Where no other folder has one, everything starts anew (`engines::begin`), with what is in the setup by then. A pick waits while another chat of the folder is at work. The new conversation is built with `restore`, and the new session starts from the carried rows, receipts and all. The first session is closed before the second one opens the chat, because the store lets one session write to it. `Shell` keeps the carried chat until an engine has started, so a start that fails does not lose it: the window that explains the problem says the chat is kept, and the model picked there goes on with it.
- **A pick made while an answer arrives is kept by the window.** An engine cannot be replaced under a running turn, so the window holds the provider's name (`queued`), the line says "takes over after this answer", and the first published view without a running turn hands the chat over. `Menu::after_waiting` decides that, as a pure function: the line to take over through, or why not (`Missed`), which the window says in a line instead of dropping the pick. The person can take the pick back while it waits. It is the one piece of the pick that lives in the window, because it is about what the person sees and asked for, and the front does not start engines.
- **Each receipt names its model.** The session notes the model with each turn, so a pick made during the turn does not change what its receipt says.
- **Tokens against a cap are the engine's count.** A setup can cap a provider in tokens, and everything that uses the ChatGPT sign-in together. The engine's accountant counts and refuses. The app keeps no count: `caps::Books` asks the engine where each capped provider stands (`ActonAI::usage`), once when the engine starts and once after each turn, whichever way the turn ended. A task the front tracks asks, behind a `FlushBroadcasts` to the broker, because a provider reports what a request used through the broker before the request's answer is handed back. The front publishes the answer in `ChatView.caps`, together with the end of the turn, which the window lays over the list of models (`Menu::held_to`). Every engine that keeps a count has `Books`, with or without a cap, because the same answer says what was spent. A turn that was stopped may still be settling in the engine when the task asks, so its tokens can show one turn late. A provider that reported no usage is counted by the engine's estimate, and the app says so: `caps::counted` marks the standing (`TokenCap.estimated`) when the engine counted one of the provider's requests that way, or was handed an estimate for it by an earlier engine, and `format::token_cap` then says "about".
- **Near a cap a chat waits.** `Opener::open` builds every conversation with `wait_for_room()`, so the engine holds a request back that could cross a cap together with others on their way, and refuses only once the cap is reached. The app keeps no rule for it: the session's view says `Step::WaitingForRoom`, and `RunningTurn::agents_waiting_for_room` counts the agents that wait. `chat::drawing` puts both in the `LiveView`. The list of open chats follows each chat's published view beside its standing, and `OpenOne::waits_for_room` is for any front end that marks a chat in a list. A question comes before it, because the wait ends by itself.
- **The count goes on from one engine to the next.** See "The count from one engine to the next" below.
- **Which cap holds a model is the engine's to say.** A model picked from the plan's list is a provider of its own (`chatgpt plan: <slug>`). A cap on one provider holds that provider, and `[budget] chatgpt_tokens` holds every provider that uses the sign-in, the listed models among them. `caps::Books` names the providers on the sign-in (`ActonAI::uses_chatgpt_plan`) and `caps::counted` asks the engine's account which cap each reaches first (`UsageSnapshot::plan_use`), so `caps::Caps` has each cap by itself for the settings page and the one that counts for each line of the list. A count that is of the whole sign-in is marked (`TokenCap::whole_sign_in`), and the list and the receipts say so. The app keeps no rule of its own on tokens. A cap on a provider counts its further models too, and one of them can have a cap of its own: `caps::nearest` picks the one with the least left, in tokens and in dollars, by the engine's account of which provider each belongs to (`BudgetStatus::services`). Where a cap is on one ChatGPT provider alone, `Menu::capped_alone` has the list say that the other models of the plan are free of it.
- **A cap in dollars can keep the plan out.** The plan has no prices, and the engine starts such a provider under a cap in dollars only where the setup allows requests without a price or caps the sign-in in tokens. `setup::plan_kept_out` is that condition, read before a start. The lines stay in the list, blocked, with the file, the reason and the ways out. A cap can also be set while the engine runs: `Menu::held_to` blocks by the caps the engine counts against now, and `Running::with_the_sign_in` takes a block of the start away once the setup itself has the cap on the sign-in, which the next engine will read. One that was set for this run only takes nothing away, because the next engine would not have it.
- **A cap on the sign-in waits where nothing uses it.** The plan's models come with the sign-in and not with the file, so a chat can start with nothing that uses it. The engine starts all the same and keeps the cap, and `caps::Caps::waits` has the settings page say beside it that there is nothing to count yet.
- **Remembering the last pick is the account actor's.** It is what a new chat starts with. `Shell` forwards a pick as `AccountIntent::Choose` or `AccountIntent::Reason`, and the account actor writes `answering.json`. It also keeps `Start.source` in step, so an engine started later in this run, for a new folder for example, answers with the same model and effort.

**The facts about a model are the engine's.** Where a provider's requests go and which efforts they can carry come from the engine's own list of its providers, `ActonAI::providers()`: when an engine has started, `models::as_running` gives every model it has the engine's word. A model can be listed before any engine has it, such as one of the plan's right after a sign-in, and then `models::of_setup` and `of_plan` ask the functions the engine fills that list with (`ProviderLocation::of`, `reasoning_efforts()` of the provider's setup). The further models of a provider (`[providers.NAME.models.MODEL]`) come from the engine alone: `as_running` puts each after its main model, by `ProviderInfo::service`, and the app never cuts a name at its slash. Before a start, `setup::further_models` only names them, so that one can be remembered as the pick. The app reads no address itself. It keeps two things of its own: a machine on the same network is named by its address and never called this machine, and the built-in model, whose client the engine cannot speak for, sends nothing anywhere. Which effort levels a model takes is the engine's to say too: the levels of its own where they are known, every level where only the server can tell, and none for a model without the setting. `models::levels` offers those, and the level that is picked, which stays picked when the next model lacks it. Then `Offer::lacks` is true, which asks the engine's own check (`acton_ai::providers::check_effort`), and the picker and the row under the message box say so before anything is sent. The engine refuses such a request itself.

### What a chat keeps for itself

A chat has a model, an effort and a temperature of its own. The engine's session holds them (`ConversationSettings`), saves them with the chat and hands them back when the chat is opened. The app keeps no copy: `front` sends each pick as `ChooseForConversation::new`, and draws what the session says back (`Answers`).

- **`own_model` says what an engine is started with,** as pure functions that know no window. `starts` takes what the chat keeps, the last pick and the setup: the chat's own model comes first, and only a chat without one has the last pick. `opened_with` gives a new chat what it starts with, so a pick in another chat does not move it later. The engine's `ConversationSettings` says which provider of the setup a chat's own model is (`opens_on`) and what a chat keeps (`starting_on`); the app adds the models of the ChatGPT plan, which are in no setup.
- **The same rule is asked twice.** `engine::Next` reads the setup before the engine for a saved chat is started, away from the window's thread, so that the window can ask before the chat goes somewhere new. The start of the engine then goes by the same function.
- **A model that is gone is never replaced in silence.** `Opened::gone` names it. The last pick answers in that engine, and the session is told that this holds only while the chat is open (`asked_for`), so the chat keeps what it had until the person picks. `catalog::again::Again` holds what they send, and asks unless what answers is on this machine.
- **What a move means is worked out before it is made.** `moving::moving` is a pure function of the chat, the model picked and what the engine runs. The engine's own `ProviderInfo::moving_to` answers. A model it has not started yet is described to it as the list has it. The result says whether the chat goes to a new place, whether the next model reads less at once than the chat holds, and which of the chat's own effort and temperature it refuses. `ui::format::move_question` puts that into words. A yes first takes back what is refused and then makes the pick, because the session does not take a model that refuses what the chat was given. If the session then does not take the model, the window gives the chat back what it gave up.
- **A pick that takes a new engine goes along without the old model.** `Carried::for_another_model` drops that and keeps the effort and the temperature. What the person agreed to give up is left out only of what the next engine is given (`between::Between`), because its start can fail. The chat that is kept still has it, and takes it to whatever model is picked next. The yes counts again for the model it was said of.
- **A failed start can be tried again as it was.** `Between` also keeps what the last engine was given (`Between::goes_again`), so **Try again** in the window that explains a failed start picks nothing anew: the model, the chat and its effort are those of that start. What is wrong is a value of its own where the app can tell (`setup::Problem`). A cap in dollars over models without a price is `Problem::NoPrice`, with the tables the file lacks, because the engine's own text speaks to a programmer who calls the library.
- **A model that joins again for a chat that had it is no pick.** The window hands the chat to it and does not tell `Shell`, so new chats go on starting with what the person picked last.
- `tests/own_model.rs` checks this with a real file of chats and two servers, by which of them a request reached and what it carried.

### Every model a provider has

A provider's service has more models than a setup names. The engine asks the service for its list (`ListProviderModels`), and takes one more model in while it runs (`AddModel`). The `catalog` actor stands between those and a window.

- **The catalog knows no window.** `catalog::state::CatalogState` is a pure function of what happened: `apply(Event) -> Vec<Effect>`, with tests that need no actor. It publishes one value, `Catalog`: each service with its models, its age and its reason for having none, the model that is joining, what came of the last pick, and which models that joined are written down. Which list is open, and what is typed to find a model, is the window's (`ui::more`).
- **Services are asked when the list is opened,** never at the start. A chat that never changes its model sends no such request. The engine keeps a list for a while itself, so opening it often does not ask the service each time.
- **A name can be typed that is on no list.** Some services give no list, and some serve more than they list. `Catalog::typed` says what a name stands for: a model the engine has, which is picked like any other, one on the list, or another, which goes to `AddModel` as it was typed. Whether there is such a model is the engine's and the service's to say. `ModelAdded` tells whether the service lists it (`Joined::listed`), and the window warns when it does not. The provider's own model comes back under the provider's name, and is never written as a further one. Typing or pasting picks nothing: that takes a press or Enter, and Enter does nothing on what may be the beginning of a listed name.
- **One model joins at a time,** and a pick is answered under the number the window asked with. The window then picks the model as it picks any other, so the question about a chat that leaves this machine still comes first. A pick of another model meanwhile leaves the chat where the person put it, and the model still joins.
- **The list of what runs is read, not kept.** `roster::Roster` asks the engine for its providers and lays them out as the start did. The catalog reads it when the engine says `ProvidersChanged`, when `LimitsChanged` names a provider whose context window moved, and once before it publishes that a model joined, so a window that is told finds the model there. The front reads it when it is told to answer with a name it does not know.
- **A model is written down when the chat goes to it,** not when it joins, and only to the app's own file. `ChangeSettings` with an empty table for the model goes to the engine's configuration keeper, as the settings page's changes do. A change the keeper holds for a confirmation is given back, because nobody was shown one: the model stays for as long as the engine runs, and the list says why. On the command's own file nothing is written either. There the app's own record of the last pick (`account::choice`) names the provider and the model, and the model joins again behind each engine.
- **A model joins again after the start, not in it.** `setup::joins_again` is the rule: only for the command's file, and only while that file has the provider and not the model. `Opened::joins_again` hands it to the window, which asks the catalog for it as for a pick by hand. So a start neither waits for the model nor fails because of it. Meanwhile the chat is paused, and nothing goes to the setup's own model that was meant for the other. `catalog::again::Again` is how that stands, a value with tests of its own: joining, not there and the setup's model answers, or not there and the person is asked, because the setup's model runs somewhere the chat has not been let through for. Where that is goes from window to window with the chat (`Brought::at`). A model that does not join stays on record until the person picks another.
- **Tasks and the end.** A task that waits for a service is dropped when the actor stops. The one that has a model written down is not: the person has used the model, and the keeper answers in a moment.
- `tests/provider_models.rs` goes the whole way with a server of its own: the list, a model that joins, the answer from it, the file, and the next start. It also checks that the command's own file is never written.

## The count from one engine to the next

A cap is on a provider. The chats of all folders count together, because their engines share the books of their home ("What engines of several folders share" below). The app starts with other books when everything is set up anew: for a model the only engine lacks and for what is read as an engine starts. Books count from what they are started with. So the count is handed on, with the engine's own means: `UsageSnapshot::to_carry` gives tokens by provider, and `ActonAIBuilder::spend_carried` starts the next engine's caps from them, priced at that engine's rates.

- **One actor owns the count for the run.** `spent::Tally` holds a `SpendCarried` and has two messages. `Used` adds what an engine used itself (`spent::own`, the engine's hand-over without what the engine was started with), and `SoFar` is answered with what is held. Both handlers are ordered, so an engine that asks hears of everything an engine that stopped before it has told. The actor lives on a runtime of its own from the start of the app to its end, as the account actor and the library do, and `spent::Keeper` is the engines' way to it.
- **Why an actor and not a value passed along.** The count has to outlive both engines and every start that fails in between. A start can be refused before any engine exists, or fail while it starts, and the next one is started from the window that explains the problem. Passed along by value, the count would have to come back out of each of those. Kept by an actor, a failed start changes nothing: the next engine asks and is told the same.
- **The engine asks when it starts and tells when it stops.** `Engine::launch` asks the keeper before it builds the engine (`engine::starts_with`), from the task that starts it and never from a handler. `Engine::shutdown` tells the keeper after the app's own actors have stopped and before the engine is. `Engines::afresh` starts the next one only when the stop has ended, so the question comes after the answer it needs. Each engine is told about once, and what it tells is its own use only, so nothing is added twice.
- **The count is read when no request is open.** A request the person stopped is closed by its provider a moment after the turn is, and the provider reports what it used as it closes it. The engine knows which of its turns and requests are open, so the app leaves the wait to it: `Engine::shutdown` stops the app's own actors and then calls `ActonAI::shutdown_with_usage`, which waits until every turn and request has ended, streamed or not, reads the count and stops the engine. The wait has a deadline of a second: past it the count is read as it stands and a warning is logged. The window lets nobody start another engine while a turn runs, so this covers only the turn that was just stopped.
- **A stop that fails still hands a count on.** The engine reads its count before it stops and hands it back with how the stop went (`FinalUsage`: the usage, whether every request had ended, and the stop's own result). So the count is handed on whether or not the stop was clean, and the error of a stop that failed is still returned.
- **A ledger file wins.** A setup that names a ledger keeps its count in that file, across chats and restarts. An engine of such a setup is not given the run's count: it would leave it out, and say so in the log at every start. It still tells the keeper what it used, so a setup that stops naming the file goes on from the whole count.
- **The count ends with the app.** It is held in memory. `SpendCarried` could be written to a file, and is not: that is what a ledger is for.

`tests/carried_count.rs` starts real engines one after another the way the window does, on a model server of the test's own: a cap that is reached in the fourth chat and refuses there with nothing sent, a start that fails in between, an estimate that stays one, an answer that was stopped and is counted once, an engine that stops while a request is announced as open and waits for it as long as the deadline, and a setup with a ledger.

`tests/cost_shown.rs` does the same for dollars, with prices in the setup file: each receipt has its answer's own cost, the run's figure goes on into the next chat, a spend cap's standing is on each receipt until the cap refuses, a model on this machine shows no dollars and leaves the run's figure standing, and a run that only such a model answered never shows a zero.

### What engines of several folders share

An engine has one folder for its tools, so chats that work in several folders at once need an engine for each. What a person set up for all of their work has to be there once all the same. `home::Home` is an engine that holds it: the settings and their keeper, the caps and what was spent, what the providers allow, and the ChatGPT sign-in. It has no tools, no folder and no chat. An engine whose `Launch::home` names one is launched beside it (`ActonAIBuilder::beside`), and has only its folder, tools, sandbox and chats to itself.

- **It starts from the same launch.** `Home::launch` takes the `Launch` of the engines that will run beside it and leaves the folder and the chat out. It starts by the engine's safe start for sharing (`SafeStart::to_share`), so the settings that every folder's page lists still say what the setup says of the sandbox.
- **It has the count.** `Home` starts from what the run used and tells the keeper when it stops. An engine beside it does neither, so nothing is counted twice. It has to stop last, and `engine::stop` waits for open requests as for any engine.
- **It has the list of the open chats.** `open-chats` runs there, under a supervisor of the home's own (`common`), so the list goes on when one folder's engine stops. See "Several chats at once".
- **A change counts in every folder.** The keeper is the same one, and each engine is told of a change by its own broker. A stricter rule about changes that one folder was opened with is the exception, until a person sets the rule.

`tests/home.rs` runs several engines side by side.

### What starts and stops the engine of a folder

`engines::Engines` owns the `Home` and an engine for each folder that has a chat open. A front end asks it for a chat (`Way::open` with a `Wish`: what to start from, the folder and the chat) and gets the chat with the engine it is in (`Came`), or why it is not open (`NotHere`). `Way::watch` says which engines run.

- **One actor decides, and tasks do the work.** `engines::actor::Owner` is a supervised child of the home. What it does next is a pure function of what has happened (`engines::state::Folders`, tested without an engine): start one, open a chat in one that runs, stop one, or refuse. Starting, opening and stopping are tracked tasks that tell the actor what came of them, so a folder whose engine takes long to start holds up no other. The engines are in the channel the actor publishes, so one that its supervisor starts again goes on with them.
- **A folder has one engine at a time.** Whoever wants a chat in a folder whose engine is starting waits for that engine, and whoever wants one where it is stopping waits until it has stopped and gets the next. When a start fails, the one it was for is told, and it is tried again for the next who waits.
- **An engine stops by itself when no chat is open in it.** Chats count however they stand: one the person let go of until its work is done, and one that failed until the person has left it. An engine also goes on while its kept questions are asked and as long as it has their results, because nobody else shows them.
- **A chat that is open stays where it is.** A saved chat is open once over all folders. Whoever asks for it by another folder gets it with the engine that has it, and no engine is started for that.
- **An engine that runs keeps the models it started with.** A chat that would be answered by another one is refused with `NotHere::NeedsAnotherEngine`, and what to do about that is up to the front end. An engine that starts reads the setup as it is then. A rule about changes that the person set for this run comes before the setup's.
- **What cannot begin leaves nothing.** An engine whose first chat does not open is stopped by `Engine::launch` itself, with every process it had started.
- **All stop at the end.** `Engines::shutdown` waits for the chats to be saved if the program ends (`program_end`), stops all engines side by side, and then the home, which hands the count on.

`tests/engines.rs` does this with real engines, from a setup file and on a model server of the test's own. `engine::begin` and `engine::reopen` start one engine without a home. The window does not use them. Tests that are about one engine do.

`ui::Shell` owns the `Engines` for the run, and `main` begins them (`engines::begin`). A `ChatWindow` holds the engine its chat is in and never stops one: it asks the shell. When a folder's engine does not start again after a change of the model, the window that explains the problem keeps the chat, and names the chats that are open in other folders so that the person can go to them.

## The settings

The engine has a configuration keeper: the actor that holds what the setup said, with every credential taken out, makes each change to it and announces the change. The app keeps no list of settings of its own. It asks the keeper and draws the answer.

- **One actor owns what is shown.** `settings::actor::Settings` is a supervised child of the workspace, started with every engine, beside the front. Its state, `settings::state::SettingsState`, is a pure function of what the keeper says: `apply(Event) -> Vec<Effect>`, with tests that need no actor.
- **It asks by message and never waits.** `ListSettings` goes to the keeper in an envelope that names the settings actor as the place the answer comes back to (`create_envelope(Some(keeper.reply_address()))`), and the keeper's `SettingsList` is handled as a message like any other. No handler asks.
- **The list is the engine's, word for word.** Each `SettingEntry` gives the setting's name, its heading, a sentence about it, the value as a list shows it, where the value came from and what the next start will have. `settings::actor::entry` copies those into `settings::state::Entry` and adds nothing. The value is also kept as a setup file writes it, because that is how the keeper announces a change, and the record says what a change replaced. `settings::state::grouped` puts the settings under their headings in the order the engine first names each. The app names no setting and no heading itself, so a setting the engine adds shows up without a change here.
- **Where the window does not go by a setting, the page says so.** `settings::here` is a pure function of a setting, what answers the chat and the tools the model has. It gives a sentence for the few lines the window has its own rule for: the provider and the effort picked under the message box, what happens to a change (`trust::Changes`, as the front knows it: it refuses for "deny" and asks for anything else, "auto" included), and the sandbox the tools really have (`trust::Confinement`). The settings of the `acton-ai` command are not given to the engine, but for the three that are about chats of any kind (`setup::chat_only`), so the engine lists its defaults for them, and each such line says the window does not use it. `tests/settings.rs` checks that with a file that sets them.
- **One thing the engine says is left out.** The keeper compares what it holds with its file and says what the next start will have. For a key the app never hands the engine that is false at every start. `setup::handed_on` says for which keys the engine is given what the file says, a test ties it to what `chat_only` keeps, and `settings::actor::entry` drops the next-start value of every other key. The rule about changes is given to the engine as the window's own rule and not as the file's word, so its next start is read the window's way (`settings::actor::entries`): a file that says `approval = "auto"` would otherwise read "at the next start: changes without asking".
- **It hears of every change through the broker.** The keeper broadcasts `ConfigChanged` whoever asked for the change: the person, the model through a tool, or a program. The actor subscribes in `after_start`, before it asks for the list, so no change falls between the two. Each change is recorded with what the key held before, how long the change is kept and who asked, and then the keeper is asked for its list again: a change can take a whole table out, and only the keeper knows what is left.
- **An edit to the setup file is news from the keeper.** The keeper looks at the file it was given and takes what loosens nothing and what a running engine can follow. That comes as `ConfigChanged` by `Caller::File` and is recorded like any change. After it comes `ConfigReloaded` with what waits for the next start and what was held back, or `ConfigFileInvalid` with why the file is of no use. The actor turns either into `Event::FileRead`, leaves out the keys that make no difference to the app (`setup::counts_here`), and asks for the list again, since what the next start will have may be another value now. `SettingsView.file_news` keeps the last such edit until one counts whole. An edit that takes the last one back is not announced by the keeper, so the page speaks of the edit in the past tense. The effort a setup gives a model is shown from the keeper's list (`SettingsView::effort_of`) and not from what the file said at the start, since the engine follows it.
- **The revision orders the two.** A change and a list can arrive either way round. A change that follows the list in hand is recorded with what the setting held, and the value is kept for the change that may come right behind it. One that does not follow it, or names a key the keeper does not list, is recorded without a guess. Either way the keeper is asked for its list again: only the keeper knows how the setting reads now and where its value comes from. A list older than what is held is let go.
- **The record is the run's.** An actor that is started again asks for the list afresh and goes on with the record its last incarnation published, the way the front goes on with what it published. The record keeps the newest 200 changes.
- **The window reads the latest value.** The actor publishes a `SettingsView` on a watch channel, and `Engine::settings` hands out a reader. `ui::settings` draws it in the place of the chat and keeps no state. The pane has a focus handle of its own, so `Esc` goes on working while the message box is away. A question that waits for the person is answered in the transcript, which the pane covers: while the running turn's step is `Asking` (`ui::turns::Turn::asks`), the pane has a box above its scrolling part that says so, and all of the box leads back to the chat.
- **A change is asked of the keeper by a task of the actor's own.** The page sends `settings::Intent::Change` with the key, what the person typed and how long to keep it. The state judges what it can without the keeper: that the page has a control for the setting, that what was typed is a number, that it is inside the range the engine's list gives, that there is a file to save to, and that something that runs takes a change that is not saved. The page holds a number to that range itself, whatever the keeper would take. Then the state numbers the change, and the actor starts a tracked task (`actor.handle().tracker().spawn`) that asks the keeper as `Caller::Person` with a deadline of five seconds (`ask_with_timeout`) and sends what came of it back to the actor as a message with that number. No handler waits. An answer is taken only for the change whose number it carries, so a late one is never taken for the next change's. The actor changes nothing in the list by itself: the keeper announces the change and lists the setting anew. One change waits at a time, so the line under a setting is about one change.
- **The way back from a change is the keeper's to work out.** `Entry::back` says which there is. A change for this run is ended: the state asks for `Effect::End`, the actor sends the keeper `EndForThisRun`, and the keeper puts the setting back to what it was before the first such change, or to what the file says now where it was edited meanwhile. So the app remembers no earlier value, and a price ends whole. A value of the app's own file goes back to the default by an unset that is saved. The keeper asks for its word where the way back loosens something, as it does for any change.
- **A keeper that says nothing does not leave the page waiting.** When the deadline passes, or the keeper has stopped, the task reports that no answer came, and the page says that it is not known whether the change was made and to look at the value above. It then takes another change. An actor that is started again reads a change its last incarnation was still waiting on the same way: the answer went to an actor that is gone.
- **A change the keeper holds waits for what the person types.** The keeper holds a change that loosens something, such as a cap that is raised, and answers `SettingsOutcome::Held` with a ticket, a word and a sentence for each thing the change loosens. The state keeps them as `Standing::Held` and the page shows them with a field (`ui::settings::word_box`). `Intent::Confirm` carries what the person typed, and a second tracked task asks the keeper `ConfirmChange` with exactly that (`settings::actor::confirm`). The keeper compares it. The app never fills the field, trims what was typed or compares it, so there is one door and the keeper is at it. A word the keeper refuses spends the change, and the page says that it has to be asked for again.
- **The word is for the person's eyes.** The word and the sentences travel in `settings::ForEyes`, whose `Debug` prints nothing of what it holds, and so does what the person typed. They are in the settings view while the change waits and in nothing else: no conversation, no saved turn, no record of changes, no log line. A model that could read the word could ask for it to be sent.
- **A held change that nobody will answer is given back.** The actor sends the keeper `WithdrawChange` when the person leaves the change, asks for another one, or closes the page (`Intent::Leave`). An actor that is started again gives back the change its last incarnation published as held, before it asks for the list, and the page says so: the word on the page belonged to an actor that is gone. A window that closes stops the engine and its keeper with it.
- **A held answer that comes too late is given back as well.** The task tells the actor at five seconds that no answer came, and goes on listening for thirty (`settings::actor::heard`). All it does with a late answer is to give back a change the keeper turns out to hold, since the page has moved on and shows no word for it. It stops listening when the actor stops (`before_stop` cancels a token the task holds), so a stop never waits on a silent keeper for longer than the page does. A held change that is answered to an actor already stopping is told and given back both, and giving back twice changes nothing. The task uses the runtime's own clock (`runtime::time::timeout`), because it runs on the actor runtime's threads.
- **A change is offered only where it is carried out.** The engine marks a setting `AtOnce` when a running program can take a change to it. For most settings it leaves the carrying out to whoever owns the value. `settings::here::offer` is a pure function of a setting and what answers the chat. `settings::here::offer` also takes the tools the model has. It offers a change for four things. One is a temperature of any provider the setup has, which the provider follows by itself. Another is what a provider's tokens cost, which the engine's accountant follows. The next is a cap, in tokens on a provider or in dollars on the whole run, a first one as well as a change to the one there is. The accountant follows it itself (`ActonAI::caps_follow_configuration`, and the list then marks the cap `AtOnce`), counts what was used before it, and refuses one in dollars that it has no prices for. The last is the rule about calls that can change something, which the session carries out, offered wherever the model has tools. Where the setup lists the tools that run, the rule goes between that list and refusing. Which model answers and how much it reasons are the pick under the message box, which the app remembers and starts every engine with, so the page changes neither and leads to the pick instead. A cap or a price is not taken away. A price is one value with two amounts (`settings::state::Price`), so both are changed together and go to the engine in its own form (`SettingKind::price`), which leaves the prices for cached input as they are. An amount in dollars is read by `settings::state::dollar_amount`, which takes a comma only where it sets thousands apart: `5,00` is five to one person and five hundred to another.
- **What opens on the page is brought into view.** `ui::reveal` scrolls the settings page when a field, the choices, the box for a word or the engine's answer appears under a setting, and the pages for checking an answer and for the kept questions when what they would do was asked for and is there, only as far as it takes to show all of it, and only once. `reveal::shower` does the same for a button that leads to a part of the page, such as the one at the foot of the kept questions that goes to the question still to be answered. From then on the page stays where the person scrolls it. How far is a pure function of where the page and the part are.
- **The page shows one section at a time.** `ui::sections` is pure: the sections are the engine's headings in its order, then the app's own (tools, instructions, memory, the setup file); a `Query` finds a setting by every word in its name, provider, heading, sentence, key or value; and `families` puts a provider's settings with one name and sentence together, so the page says the sentence once and gives each provider a row. A setting is one line: its name, where the value came from with the way back from it, the value, and its button in a column of its own (`ui::settings::line`). What is picked in the list of models has **Choose** there, which goes to that list and does not pick on the page: a pick can ask whether the chat may be sent somewhere else, and that question belongs to the chat. The window holds only which section was picked and the field's text (`SettingsFind`). A setting opened from elsewhere, such as a fix that leads to a cap, opens its section and lets go of a search that hides it. The tabs and the field stay under the page's name (`ui::page::frame_with`). What is begun in a section stays while another is in front, and its tab has a mark. `Esc` and the keyboard go only to what is on the screen (`sections::InView`, `sections::Open::topmost`), so a key press never throws away what was typed where nobody sees it. Enter in a field saves where the app has a file of its own (`sections::keeps_on_enter`); "Use for now" is the second button.
- **The rule about changes is a choice between two words.** The engine lists `cli.approval` as one of `ask`, `auto` and `deny`. `settings::here::taken_here` keeps the two the window has a rule for, so the page has no button for `auto` and the state refuses the word without asking the keeper. `deny` is stricter and is made at once. `ask` after `deny` loosens, so the keeper holds it for the person's typed word like a raised cap. What the next start has is read the window's way (`settings::here::next_rule`), and only where the keeper has the app's own file: a file that says "auto" asks at the next start as it does now, so no next start is named for it. `tests/settings_approval.rs` checks all of it against the real engine, with a model that asks to write a file in every turn: whether the file is there is the witness.
- **Nothing typed is nothing sent.** `Enter` in the field for a value can bring the word's field up under the same key press. The state sends the keeper nothing for an empty word, since the keeper would take it for a wrong one and drop the change. Whether anything was typed is all that is looked at.
- **Dollars are the engine's too.** The app holds no rate and multiplies nothing. What one answer cost is on the receipt the engine's session makes: the engine keeps its rates at hand and follows a change to them itself, so the session asks no actor for it. When a rate changes, the engine counts the run again and broadcasts `LimitsChanged`. The front, which is subscribed to it, then reads which providers have no price (`caps::Prices`) and asks for the count again. What the run has spent is `UsageSnapshot::spend()`, read from the same answer as the caps (`caps::Counted::of`, `caps::spent`), so it costs no further question. The engine counts what earlier engines of the run handed on, with a cap and without one, and prices it at its own rates.
  - **No price is never zero.** The session decides from the engine's price and from where the turn was sent (`note::Sent`): a price is taken at its word, a service by name without one is `NoPrice`, and a model on this machine, in the app or on a plan says nothing. A usage of all zeros means that the provider reported none, so a priced answer with one is `NotReported`. `caps::spent` gives no figure when tokens were counted and none of them has a price. `format::dollars` writes an amount below a hundredth of a cent as "under $0.0001".
  - **A figure that stays.** When the engine that runs has answered with a model without a price, `spend()` has nothing to give without a cap. The run's dollars are still in `counted_microusd`, so `caps::spent` shows them and marks the figure (`Dollars.partial`), and `format::spend_line` says that such a model adds nothing. That is expected for a local model or a plan and is not worded as something missing.
  - **Where each figure goes.** The receipt has the answer's own cost (`Receipt.bill`, saved with the turn in `note::Receipt.bill`, which a turn saved earlier reads as nothing and a bill that says nothing does not write). A run total goes on a receipt only against the setup's spend cap, where the words say that it is the cap's count (`Bill::of`, `format::spend_cap`). Without a cap the total is the window's: `ChatView.spend`, shown once under the models and on the spend cap's line of the settings page (`ui::settings::spent_lines`).
  - **Only the right prices.** Where a turn has a record, the engine's session adds its receipt up from the requests in it. Each has the cost the engine gave it, at the rates of the provider it went to, also after another provider took over. When a part is not known there is no figure, since the rest is not the whole. The receipt is saved with the chat.
  - **Tokens nobody counted are never none.** The engine says of a receipt whether its turn used more than the counts say (`Receipt.incomplete`, saved with the chat). `format::used` then names them as a least, and all zeros as "tokens not known".
  - **A turn that broke off has a receipt when its record knows something.** The engine's session fills one from the requests that had reported before the end, or says that none did. The row keeps its ending, and the view says "at least" to every figure of it, because the request that broke off reports nothing (`Bill::at_least` for the dollars, which the engine works out and saves with the chat). A turn without a receipt still has the model that was asked, the tool calls and the time (`Row.elapsed`).
  - **An answer that the token limit ended is an answer.** `Row.truncated` marks it, from the engine's own word for it (`Answer::cut_at_limit`), which is saved with the chat.
  - **What agents used.** The same receipt says what agents had to do with its figures (`note::Agents`): their share is in them, or it is left out because nobody can add it up. `format::receipt` names either.
  - **The cap that refused.** The engine's error names the setting behind it, as one of the steps that may put a failure right (`Remedy::RaiseCap`). The window offers the change only where the settings page has it, and only opens the field: the person decides what the cap becomes.
  - **The other failures.** `turn::outcome_of` hands all the steps on (`ActonAIError::remedies`), and `ChatView.remedies` holds them, as the engine's data, until something else is started. `ui::remedy::fixes` picks the ones this window can take and names their buttons. A step taken elsewhere, such as adding credit with a provider, has no button, and none of the buttons sends the message again. `ChatView.sent_nothing` says for as long that the turn failed before anything was sent, which the engine tells too (`ActonAIError::sent_nothing`).
  - **Said once.** That a service has no price stands on the settings page for as long as it is so (`ChatView.unpriced`: the providers of `models::paid` that the engine's `is_priced` says no to), and in a chat on the first receipt it holds for. `Drawing` drops it from later receipts, also in a chat opened again.
- **What the model was sent is read from the turn's own record.** The session has each turn recorded ("The records of the turns" below) and says in `View::last_turn` what the record holds. The front makes the engine's `ContextAt` of it and publishes that in the same view as the turn's end, so the button under a turn never opens the figures of the turn before. `ChatView.context` holds the last turn only, and `Carried` takes them along to the next engine. Where the record is (`WasSent.file`) is asked of the engine, never put together from names: `WhenKept` says it once the last turn's record is on the disk, and `ListRecords` for any other turn. `ui::sent` turns the figures into words with functions that know nothing of a window.
- **How full the chat is comes from the engine's own measure.** The session keeps the newest one of its own turns as `View::room`, and the front hands it on as `ChatView.room`. The session also knows when a figure says nothing any more: another model is to answer, or the chat went back. A chat opened again has none until the model was asked: what the engine reads from the last turn's record (`ContextAt`) does not name the model the room was measured for. Whether the chat fits a smaller model is the engine's word as well (`HistoryRoom::in_a_window_of`), and `moving` asks for it before a move.
- **The count follows a changed cap.** The front hears `ConfigChanged`, and when a key under `budget` changed it starts a tracked task that asks the engine where the count stands (`caps::Books::count`, which asks the broker first so that the accountant has heard of the change) and sends the answer back as a message. So the count under the message box is against the cap the next request meets, and the settings page says on a cap's line when it is reached (`ui::settings::reached_line`): a cap lowered below what the run has used refuses the next message.
- **A changed temperature is the provider's to carry out.** Each provider in the engine follows a change to its own temperature. The session has only the picked effort for the chat and never a temperature: a request's sampling wins over the provider's own, so one sent along would hide the next change.
- **A front that starts again hears the rule from the desk.** In `after_start` it follows the desk's channel, whose first value is the present one. So a front its supervisor starts again goes on by a rule for tool calls that was changed while the engine ran, and the page never shows a rule the chat does not follow. `tests/settings_change.rs` checks all of this by what the requests to a model carried.
- **The engine writes to the app's own file only.** The keeper is told which file the configuration came from (`ActonAIBuilder::config_file`), so that it can say which values are the file's, what the next start will have, and follow edits. Any file but the app's own is given to it with `config_file_is_only_read`: it reads that one and refuses a change to keep, whoever asks. `engine::started_from` decides that, and `tests/settings.rs` checks both.
- **What is listed is what the engine was given.** The app starts the engine with `setup::chat_only` of the file, and the models of a ChatGPT plan are added to the builder afterwards. Those models are not in the keeper's list, and the page says so. Of `[defaults]` the app hands on what a turn goes by (`setup::KEPT_DEFAULTS`): its limits, and whether the model is told the date. The rest of that section stays out, and so does all of `[cli]` but the keys about chats of any kind (`setup::KEPT_OF_THE_COMMAND`: `notify`, `record_chat` and `record_chat_max_mb`).

## The agents

An agent is a role: instructions, and where it says so a model, an effort and the tools it is held to. Each is a Markdown file in the person's `~/.agents/agents` or in a project's `.agents/agents`, and the command reads the same ones.

- **The engine's actor owns the files.** `AgentKeeper` reads, saves, renames and deletes them. The `agents` actor hands on what the page asks for and publishes one value, `AgentsView`: the list, and what came of the last changes. Each change has an ID (`ChangeId`), so the page finds the answer to its own. `agents::state` is a pure function of what happened, `apply(Event) -> Vec<Effect>`, with tests that need no actor.
- **Nothing somebody else wrote is overwritten or deleted unseen.** A change names the file as the person was shown it (`FileShown`), and the keeper refuses it when the file is another by then. The page then shows what differs (`Change::between`, one comparison for both answers) and offers to take the file's, or to save over it, which again names what the person has been told of. Where nothing was typed the page follows the file by itself.
- **The form and the text are two ways to the same file.** `agents::draft` goes from one to the other, and the engine's `AgentFile` writes the form into the text that was there, so comments and settings it doesn't know stay. A file that can't be read as an agent opens as text.
- **A project's agent is asked about where it stands.** The card (`ui::agents::asking`) takes the place of the agent's line. It says in the window's words what the agent answers on and may use, has the file's text in a box of its own, and opens its buttons a moment after it appears. An answer names the file as it was shown, so one that changed meanwhile is asked about anew, and the keyboard leaves the old answer first.
- **What was typed is kept until it is saved or dropped.** Leaving the page keeps it, and the side column marks it. `Esc` asks before it drops anything, and so does closing the app (`Stakes::agents`). A window that another one takes the place of hands it on (`Unsaved`), and what was typed for a project's agent is shown only in that project.

- **A chat runs as an agent by one choice.** `Intent::RunAs` carries the whole agent and where its file is (`ChosenAgent`), and the outbox posts it to the session as `ConversationChoice::Agent`, in its place among the messages. So a message typed after the pick is answered by the agent, and one meant for an agent the session refuses is held for the person. The session keeps the agent whole with the chat, and `ChatView::settings` says which it is. The turn's record has its name, its version and its file, and the line under the answer has the name (`Row::agent`).
- **The window compares, and never swaps by itself.** `ui::agents::choosing::now` holds the chat's agent against the files as they are now (`AgentList::changed_since`). A changed file gets one button to take it, or to look at it where a project's agent asks again.
- **Going somewhere else asks.** `ChatSettings::sent_elsewhere_as` says whether an agent, or none, would send what was said to a service that has not had it. The window then puts the same card in front as for a model picked by hand (`Picked`), with the place in it. The session holds to the same rule and refuses a pick that names no agreed place (`NotChosen::SentElsewhere`). `ui::going::after_a_refusal` turns that into the same question, which takes no answer for its first moment, because nobody pressed anything to bring it up. A yes names the place (`agreed`).
- **The tools to pick from are the chat's own.** `ChatSettings::tools` has every tool of the chat, those of the project's memory, the settings and the plan among them. An agent that is held to some has no other.

## The projects

A project is what the person works on: a goal, the folder it is about, the agents that work on it, the providers that may see it, and what everybody is told. Each is a Markdown file in the person's `~/.agents/projects`.

- **It is laid out like the agents.** `ProjectKeeper` in the engine's library owns the files, the `projects` actor publishes one `ProjectsView`, and `projects::draft` goes between the form and the text. What is said there of files that somebody else changed, and of what was typed and not saved, holds here too (`ui::kept_file` has what both pages show of it, and `Stakes::project` what closing the app asks).
- **A form tells none apart from all.** A project without a list of agents or providers takes every one of them, and an empty list takes nobody. The buttons and the words for the two are different (`ui::projects::words`).
- **There is one actor for all engines.** `Home` starts it, and each engine hands its windows the same ends (`Engine::projects`). An engine without a `Home`, as in most tests, has none, and its window has no way to the page.

### The tasks of a project

A task is a chat that one agent runs by itself. The engine's library has all that decides about it (`acton_ai::projects::work`): `ProjectWork` owns the tasks of one project, gives each a runtime, a saved chat and, where it changes files, a git worktree, and publishes how they stand. The app has the actor `tasks` in front of that, and the pages (`ui::projects::work`).

- **The actor outlives every engine.** Choosing another model or folder must not stop an agent, so `Home` starts it with a runtime of its own beside the engines. It is told to leave its projects before the app ends, which breaks the tasks off in good order.
- **What the person asks for is an order with a name** (`tasks::Order`, `OrderId`). What came of it is in the view under that name, so a page that was opened again, or a second window, never takes the outcome of another order for its own. The mailbox is free meanwhile: opening a task can take as long as copying a repository.
- **A task's chat is drawn as any other.** `tasks::chat` puts the same `Front` over the task's session, so the page has the transcript, the questions, the queue and the card about an `AGENTS.md` of any chat. The parts say what a press is for (`ui::press`), and the page does it, without a `ChatWindow`.
- **A chat is open while somebody looks.** Each order that opens one is a look, and the window says when it ends. Once nobody looks, a task whose agent has nothing to do is closed. One that is working, asking or holding a message stays.
- **A folder is checked by the app's own rule** (`trust::folder`) before an agent works in it, as for a chat.
- **Nothing a model does reaches these orders.** Only a press sends one.
- **A decision about a change names the change** (`Change::id`). The page keeps the change it shows and sends its name with a merge or a branch. When the agent went on meanwhile, the library does nothing, and the page looks again. Throwing away carries no name: it deletes whatever is in the worktree by then. Whether it fits is the library's to say (`Change::fits`), and the page only words it (`ui::projects::work::change_words`).
- **The lines of a file are read when they are wanted**, one file at a time and by the same name, so a change of many files opens at once. `diff` turns git's text into rows and knows nothing of a window.
- **What the person said is never closed over.** A chat that nobody looks at any more rests for `RESTS_FOR` before it is closed, because words sent in the moment of leaving are not in the view yet.
- `tests/project_tasks.rs` has the real engines, projects and git, with a scripted model.

## The ChatGPT sign-in

A sign-in outlives every engine. Choosing another model can stop one engine and start the next, engines of several folders run side by side, and the person must stay signed in across all of that. So the sign-in is not part of an engine: it has a runtime of its own for the life of the app, started in `main` beside the first engine and stopped after the window has closed.

```mermaid
flowchart TD
    subgraph main["Main thread (GPUI)"]
        P["AccountPanel<br/>view entity"]
        SH["Shell<br/>starts engines"]
    end
    subgraph standing["Workers: the sign-in's runtime, for the life of the app"]
        ST["standing<br/>supervisor, one for one"]
        A["account<br/>owns AccountState"]
        subgraph service["acton-ai's sign-in service"]
            SE["session<br/>holds the tokens"]
            AT["attempt<br/>one per sign-in"]
            B2(("broker"))
        end
    end
    subgraph engine["Workers: an engine's runtime, one at a time"]
        E["provider on the plan"]
    end
    P -- "AccountIntent (queue)" --> A
    A -- "AccountView (latest value)" --> P
    ST -- supervises --> A
    A -. "tracked task per question:<br/>begin, wait, list models, sign out" .-> SE
    A -. "Report (the task's result)" .-> A
    B2 -- "SessionEnded" --> A
    SH -- "ServiceWanted (ask)" --> A
    A -. "Granted (reply, when the saved sign-in is read)" .-> SH
    E -- "token for each request" --> SE
    SE --- AT
```

The parts:

- `account::state::AccountState` is the functional core: `apply(Event) -> Vec<Effect>`, with no actor, clock, file or network in it. Signed out, opening the page, waiting in the browser, signed in with or without the plan's models, signing out, and every way an attempt ends are states and events there, tested by replaying events.
- `account::actor` is the shell. The `account` actor owns that state, the handle to the engine's sign-in service, and the reply addresses of engines that asked too early. It is a supervised child of `standing`, built by a blueprint, so an incarnation that fails is replaced and reads the saved sign-in again.
- `account::service` is the only module that names the engine's sign-in types. It turns them into the app's own plain values, chooses the app's name and folder, and holds the one rule about a stand-in: it must be a port of this machine, and a stand-in that is refused is never replaced by OpenAI.
- `account::choice` reads and writes which model and which effort the person picked. The actor is its only writer.
- `ui::account::AccountPanel` draws the published `AccountView` and sends back `AccountIntent`s. It is the same one-way flow as the chat, over a second bridge of the same shape. In the chat window it only signs in and out: the plan's models are in the window's one list of models (`ui::picker`).

**Nothing waits in a handler.** Every question to the sign-in service (read who is signed in, begin an attempt, wait for the browser, list the models, sign out) runs in a task the actor tracks and comes back as a `Report` message carrying the next event. Waiting for the person in the browser can take minutes, and the actor answers everything else meanwhile.

**Cancel is a message and a handle.** When an attempt begins, the actor keeps the sending half of a one-shot channel for it. Cancel fires it. The task that waits for the browser then uses the engine's `SignInCanceller`, which closes the local address the browser returns to, and still waits for the attempt's own end: a person who approves in the same moment is signed in, and the state machine takes a late success for what it is. The state goes back to signed out at once, without waiting for any of that.

**An engine asks for the service.** `engine::open_signed` sends `ServiceWanted` with `ask` from its own task, outside every mailbox. The actor answers with a clone of the service handle, whether somebody is on a plan, and the plan's models if they have been listed. If the saved sign-in has not been read yet it keeps the reply envelope and answers when it has, which is the same pattern as a tool call's question. The engine is then built with `chatgpt_service`, so its plan providers send each request with the token the one `session` actor holds, and stopping the engine leaves the sign-in alone.

**The end of a session is a broadcast.** The engine's service broadcasts `SessionEnded` on the broker of the runtime it was started on, which is the sign-in's own. The account actor subscribes in `after_start`.

**What the model can read.** Two kinds of folders are closed to the tools (`trust::Closed`), and they are closed differently because one way has a price. A sign-in's is closed to shell commands too (`SafeStart::sign_in`). Once such a folder exists, the sandbox can no longer let any tool create a file directly in a folder around it. The app's own folder, the answers and the facts are named as the app's own (`SafeStart::own_files`): the file tools refuse them by where a path leads, whether or not they exist yet, and nothing else is limited. A command the person allows can reach those from a folder around them or with the sandbox off, and the [guide](docs/guide.md#sign-in-with-chatgpt) says so. In a sign-in's folder or the app's own, or inside one, there are no tools. In the folder of the facts there are, because the memory tools change the same facts anyway: the engine leaves that one open and says so. A third kind is only held still: the file tools may read the person's setup files and not change them, the one this run was started from included (`SafeStart::settings_file`).

A tool reads files in its folder without a question, and the tokens of a sign-in are files. Three things keep a tool from them, and the app uses the engine's for the first two.

- *The engine keeps its tools out of the folder.* The engine's safe start closes every folder a sign-in is kept in, whatever model answers: the places it lists itself (`acton_ai::safe_defaults::sign_in_folders`: the app's, the app's for a stand-in, the `acton-ai` command's and the one `ACTON_AI_CHATGPT_DIR` puts in its place), and the folder this run's sign-in really uses, which `engine::open_signed` adds. The file tools then refuse the folder by where a path really leads, and the sandbox gives a command everything around it and not the folder itself.
- *Where the sandbox does not hold, the person reads every command.* The safe start counts on the window's question wherever the setup lists no tools. When a sign-in is inside the tools' folder and the engine cannot prove that its sandbox keeps a command out, it relies on the question and says so (`Safeguards::shell_each_time`). The front is then started with the shell among the tools the person is asked about every time, and `Drawing` takes no "always" for one of those: the question says so, the window draws no "Always allow this tool" under it, and an "always" that arrives anyway is a yes to that one call. What the engine said about it when it started (`Safeguards::notices`) stays under the header in its own words.
- *Where neither would, there are no tools.* `trust::apart_from` takes them away from a folder that is a sign-in's or lies inside one, and from a folder around a sign-in when the setup lists tools that run without a question, since nobody would read a command before it runs. That holds also while the setup refuses changes, because the settings page can take the refusal back and the list then counts at once. The engine would refuse to start there. The app says why in the header and starts without tools.

The engine decides once, when it starts, from the sign-ins that exist then. A person can sign in later, while the same engine runs. So it also has every command asked about when a sign-in would be inside the folder and the system does not itself keep commands in. Where it does, a command started after the sign-in was made is kept out of it, because the sandbox works that out for each command.

Links are followed on both sides throughout. Without tools the app names an empty folder of its own as the workspace, because an engine that is told none goes by the folder the app was started in.

**A stand-in is kept apart.** A run with the stand-in variable set keeps its sign-in in `chatgpt-stand-in` and its choice of model in `answering-stand-in.json`. A made-up account can then never replace the person's real one as the active account, and a stand-in's model can never become the model their next real start answers with.

**The window shows what the service will act on.** The engine can still save a sign-in whose attempt reports itself cancelled, when the person approves in the browser in the moment they cancel in the window. So an attempt that ends cancelled makes the actor read the service's status once more, and the state machine takes that one reading, and only if nothing newer has happened since, as the truth.

**Closing loses nothing.** `Closing::close` puts a closing mark behind everything the window has sent. The carrier hands each intent to the account actor in order and reports when it reaches the mark, and only then are the actors told to stop. An actor handles what is in its mailbox before it stops and waits for its tracked tasks, so a model picked just before the app closes is still written down.

**Tokens stay in the engine.** The app never holds a token: it has the service handle, and the address of the sign-in page for as long as the attempt lasts. That address goes to the browser and to the clipboard when asked, and is never logged. A turn that is saved is cleaned of them first, with what the engine knows at that moment (`ActonAI::secrets`), used and dropped ("Saved chats" below).

## Saved chats

A chat outlives the engine that answered it, as the sign-in does. So the saved chats have a runtime of their own for the life of the app (`library::begin`, called in `main`), and every engine is handed a way to them.

```mermaid
flowchart TD
    subgraph main["Main thread (GPUI)"]
        SH["Shell<br/>starts engines"]
    end
    subgraph lib["Workers: the saved chats' runtime, for the life of the app"]
        ST["standing<br/>supervisor, one for one"]
        L["library<br/>owns LibraryState"]
        MS["memory_store<br/>acton-ai's store actor,<br/>on the app's own file"]
        RR["records remover<br/>acton-ai's actor"]
    end
    subgraph engine["Workers: an engine's runtime, one at a time"]
        F["front"]
        S["the engine's session"]
        TR["turn records, kept files,<br/>typed messages, cases, runs<br/>acton-ai's actors"]
    end
    SH -- "LibraryIntent (queue)" --> L
    L -- "LibraryView (latest value)" --> SH
    ST -- supervises --> L
    S -- "SaveSessionTurn, ReleaseSession" --> MS
    F -- "something was saved, or was not and why" --> L
    L -- "SetSessionTitle, DeleteSession,<br/>ListChats" --> MS
    MS -. "the answers, as messages<br/>to the library's own mailbox" .-> L
    S -- "the turns" --> TR
    MS -. "a session was deleted<br/>(broadcast)" .-> RR
    RR -. "RecordsRemoved<br/>(broadcast)" .-> L
```

The parts, all in `library`:

- `id::ChatId` names a chat. It is an identifier with the prefix `chat`, and it is the name of the chat's session in the store. A session whose name does not parse as one is not the app's: it is never listed and never deleted.
- `place` decides, in one pure function, where a run keeps its chats. Only the person's own run on a real model uses their data folder. The scripted model and a build with the `driver` feature keep chats in memory, so a test or a driven trial can never open the person's file. The file and a folder made for it are their owner's alone.
- `state::LibraryState` is the functional core: `apply(Event) -> Vec<Effect>`. Its one rule is that the store is asked for **one change at a time**. So an answer from the store always belongs to the one change that is out. A change that fails is a notice for the window, and the next change still goes.
- `store` is the one file that names the engine's store types. Everything the library asks of the store is built there, and everything it reads from an answer is read there: the list as the engine's session summaries (how each chat begins, its title, its folder), a chat's session, a title, a claim and a deletion. It also holds the one thing the app does to the file itself, the copy before an upgrade, below.
- `actor` is the shell. The `library` actor owns the state and is the only one that asks the store for a title or a deletion. It sends each request in an envelope whose return address is its own (`create_envelope(Some(store.reply_address()))`), so the store's answer arrives as a message in its mailbox. No handler waits for an answer: what a handler awaits is handing its requests to the store's mailbox.
- `Shelf` is what an engine gets: it makes a new chat and opens a saved one, and gives either out as an `OpenChat`, the chat's identity. The store does the work, asked from the engine's start, outside every mailbox.

**What is said is saved by the engine's session.** Each turn goes to the store as it ends, with what the engine's history gained in it: the question, the tool work and the answer, or as much of it as a stop left. While it runs, the session saves its question, and a note of its calls as each begins and returns. That note says `CutOff` until the turn is over, so it is what a chat shows of a turn whose program was killed. The session saves one after the other, starts the next turn on a settled history, and keeps what the store did not take to try again with the next turn. When another engine takes the chat over before that, what such a turn said is saved with the next one, and its note is lost: opened again, it has no receipt. It takes every key and token it knows out of what it saves. The front sees from the view which rows are not saved and why (`View::unsaved`), and tells the library, which reads the list again or says what went wrong. The app writes nothing of a conversation itself.

**What the window showed of a turn is saved with it, as a note.** Who allowed each call, what it returned, how the turn ended, its receipt and where it was answered are not in the history. The session writes them into the note the store keeps with each turn (`TurnNote`).
**The note's format is the engine's.** `acton_ai::session::note` is the only place that knows it, so that every front end on the engine reads a saved turn the same way. The app wrote notes of its own, first under the name `acton-ai-desktop` and then in the engine's format, before the session wrote them. The engine reads all of them. A chat is opened as the session's rows (`OpenedChat::rows`), and `drawing::finished` draws those as it draws a running chat, so a chat that is opened again looks as it did. `tests/chats_saved_before.rs` opens a chat with the notes that earlier builds of the app left.

**A chat keeps its folder.** The folder the tools work in is fixed when an engine starts. A chat started then is given that folder (`engine::chat_folder`: the path as `trust::folder` resolved it, so the same folder is always the same text), and it goes into the session's `project` when the chat is made. A chat that another engine takes over keeps the folder it was started in.

**A chat goes on in its own folder.** As a saved chat is read, `trust::started` looks at the folder it was started in, on a worker, and says one of three things: the chat was started here, it was started elsewhere, or that folder can't be used, and why. A path that now leads through a link to another place counts as one that can't be used, because the person never chose that place. Elsewhere, the chat opens in the engine of that folder, so its trust, its `AGENTS.md` questions and its memory are those of any engine started there. The window shows a line until the first message, with the way back (`ui::moved`). With a folder that can't be used, the window asks before the chat goes on in the folder it has, and looks at the folder again when the answer comes. Nothing the person had waiting goes into the other chat's queue or its message box: it stays with the chat it was written in.

**A chat stays the chat it is.** An engine holds its chat as an `OpenChat`. When another engine takes the chat over, for a model the first one did not have, `Engine::carried` hands the `OpenChat` on with the history, so the new engine's session opens the same saved chat.

**The records of the turns are the engine's.** `acton_ai::record::TurnRecords`, an actor in the runtime of the engine that answers, writes what each turn sent and did to a file of its own, `turns/<conversation>/<turn>.json` beside the chats, and removes the oldest records once all of them take more room than the setup gives them. `records` is the app's side of it and draws nothing.

- *A chat has its conversation's name before its first turn.* The records are filed under the conversation the store saves the chat as. `Shelf::new_chat` picks the `ConversationId`, and the chat is made in the store with it when an engine takes it (`OpenChat::take`).
- *The session does the asking.* It has each turn recorded and says in its view what the record holds (`View::last_turn`), before that is on the disk. A task the front tracks waits for the writing (`Recording::news_of`), and the person is told only when there is something to know. `ChatView.records` holds that until the next turn begins.
- *An earlier turn is read from its record when the person asks for it.* `Intent::Look` names a turn, or the last one. The front starts a tracked task that asks the engine for it with `ReadContext` (`Recording::read`), and the answer comes back as a message. The engine says what the turn sent (`ContextSent`: its last request, that it asked no model, that its record is gone, or why it cannot be read) and which turns are beside it, and never offers the running one. `chat::look` keeps which turn is shown: an answer about a turn the person has left meanwhile is dropped, and a turn that ends leaves the page where it is. When the engine does not answer, the page stays and says why (`WasSent::not_there`). As a front starts it reads the last record the same way, so a chat that is opened again has its figures before the next turn.
- *Who answered instead is the engine's to say.* With a failover chain another provider can serve a turn. The session says in `EndedTurn::news_of_stand_ins` what of that the person has not heard, so the front puts it on the answer's `Row` as it comes and keeps no list of its own. It is not saved. Who gave an answer is (`Answer::stand_in`), so a receipt names it in a chat opened again too, beside the model that was asked (`Row.asked_of`). `View::stand_in` is who answers for now, and the row under the message box shows it as long as the session has it. The words are `format::stood_in`, `format::who_answered` and `format::answers_for_now`.
- *A running answer can get shorter.* When a connection is lost in the middle of an answer, the engine takes away what that request wrote and starts over, with the same provider or the next one. `RunningTurn::text` is always the answer as it stands, so the app draws each view as it comes and adds nothing up. The list measures the last turn again when its text is another one, not only when it is longer (`ui::turns::Shape`).
- *What changed since the last turn is the engine's to say.* A record that is kept comes back with the setup of the turn before it, also when that was another run's. `SetupNews::of_turn` says what of the setup is another and which providers took over. The front asks it as a turn ends, tells it whether this answer or the one before had a stand-in and what the answer says of that already, and puts what it says on the answer's `Row` (`records::news_of_setup`). It is not saved with the chat. A turn whose record is only in memory says nothing, as there is nothing to hold it against.
- *A turn never fails for its record.* Where the engine cannot begin one, the turn goes on and the person is told (`Without::Record`). A chat that is saved nowhere and a setup with `record_chat = false` have no records, and the window then cannot say what the model was sent.
- *Deleting is the library's runtime's.* The engine's `RecordsRemover` runs beside the store, which is where a deletion is told of. It gets every folder the engine keeps something of a chat in (`Place::files`, `ChatFiles::to_remove`): the records, the copies of changed files, what was typed, and the runs of turns that were run again. It tells what came of it (`RecordsRemoved`), and the library keeps the path of everything that is left, with the reason, until the person has read them (`LibraryView::remains`). They are no `Notice`, because a later notice would take their place and nothing else leads to them once the chat is gone.
- *A chat is let go of when its last record is written.* The engine's session does both as it closes, in that order. So no window can delete a chat whose record is still being written, which would leave the file behind.

`tests/turn_records.rs` checks these on real files.

**What the person typed is kept by the engine as well.** `acton_ai::input::TypedMessages`, an actor in the runtime of the engine that answers, keeps each message the person sent in a file of its conversation, `typed/<conversation>.txt` beside the chats, with known keys taken out. `typed` is the app's side of it and draws nothing.

- *A message is kept once the session has taken it.* The front hears from the session what became of a `Submit`. One that was refused went nowhere and is not kept. The front sends `KeepTyped` and does not wait for the disk.
- *What was typed in other chats is read when a search begins.* `Intent::ReadTyped` names the conversations. The front asks the engine's actor with its own address to answer to, so its mailbox goes on, and the answer goes into the view (`ChatView::typed_elsewhere`). The same intent with no names lets go of it, so it does not stay in memory after the search.
- *Which chats those are is the engine's to say*, with `acton_ai::input::chats_searched`, a pure function over the library's list. The `acton-ai` command asks the same one.
- *A file with nothing in it begins with what the chat has.* As an engine takes a chat, `Typing::of` says in `OpenTyped` what that is, and the engine's actor writes it down once. After the chat went back, the new conversation begins with what was typed in the one it went on from. A chat from before the app kept any begins with the questions and commands of its rows.
- *What was typed before the chat was opened* is the answer to that `OpenTyped`. The view has it as `ChatView::typed_before`, and the window's `Up` goes through it before what is sent from then on. A window that had the chat already goes by its own list, which has the drafts that were put aside too.
- *What stands in the message box is kept beside that*, by the same actor (`KeepUnsent`). Whoever has the box sends `Intent::Written` with all of it as it changes, and once more before the chat is left. The window does so a moment after a change and not with every key (`ui::put_by::KeepWords`). What it sends includes the messages that wait, which are nowhere else once the app is closed.
- *Where the words go is the front's to know.* In a chat with something said in it, they are the conversation's. A chat in which nothing was said is deleted as it is left, so its words have a place of their own, which `Typing::of` takes with `TakeNewChat` and which no other window has at the same time. With the first message the front empties that place, lets go of it and keeps the words for the conversation (`Typing::has_begun`). A chat that goes back takes its words along to the new conversation.
- *What was there comes with the view.* `ChatView::unsent` has the words that came back, the other conversations that have some, and why keeping them goes wrong, until it goes right again. The view lets go of the words with the first `Written`, for whoever shows the chat has them then.
- *Words that could not be read stay where they are.* The window says nothing of an empty box in a chat of which it knows no words.
- *Deleting is the library's runtime's*, as with the records.

`tests/unsent_words.rs` and `tests/typed_messages.rs` check these on real files.

**Checking an answer is the engine's work on those records.** `acton_ai::case::Cases`, an actor in the runtime of the engine that answers, makes a case of a turn: its question, what went before it and what a right answer must have. It adds the case to a file in the project and asks a model for checks. `checks` is the app's side of it and draws nothing.

- *The checks as a person writes them are lines.* `checks::draft` holds a kind and a text for each, puts them to the answer the way the engine will (`judge`) and turns them into the engine's `Expect` and back. These are pure functions, so another front end can judge as somebody types without asking an actor. The window keeps what is being written, for each turn it was written for.
- *What is known of the turn on the page is the front's.* `chat::checking::Checking` holds which turn is shown, what was proposed and whether the case was kept, and the view carries it. `Intent::Check` names a turn or the last one, and `ProposeCheck`, `SkipCheck` and `KeepCheck` are about the turn that is shown.
- *No handler waits.* Each of these starts a tracked task that asks the engine and sends the answer back as a message with the turn it is about (`ToCheck`, `CheckCame`, `CheckKept`). An answer about a turn the person has left is not shown as another's, and one that comes after **Skip** is dropped, also when the model is being asked about the same turn again.
- *One task for each asking, and it skips its own.* The task that asks is the one that skips (`checks::Asking`), and it names its request (`SkipCheck::only`), so a skip that comes too late stops no later question. Closing the engine skips what is still asked, so nobody waits for a slow model to leave. So does the end of the front, however it ends.
- *A model is asked only when the person presses the button*, and never where the setup says `suggestions = false`: then the engine's actor is started without them.
- *What earlier tools returned goes into the file only by the person's choice.* The page lists the calls with their sizes, and `KeepCheck` carries the answer (`EarlierCalls`). Without one the engine keeps nothing.
- *Whether the case was added can be unknown.* The engine gets thirty seconds, and what takes longer goes on. The page then says that it is not known, and does not call it failed.

`tests/checked_answers.rs` checks these on real files.

**Running a turn again is the engine's too.** `acton_ai::again::RunsAgain`, an actor in the runtime of the engine that answers, makes the runs from the turn's record. Each has a small runtime, a copy of the files and a record of its own. `checks::runs` starts the actor and asks it for plans, and draws nothing.

- *The runs are launched with what the chat's engine was.* `engine::runs_with` gives them the same configuration, the file it came from and the models a file can't name: those of the ChatGPT plan and the scripted one.
- *A plan comes first, and it starts nothing.* `Intent::PlanRuns` has the engine say what the runs would do (`RunPlan`). `StartRuns` names that plan and the reasons the person said yes to, which are the ones the page showed. When the engine has another reason by then, it starts nothing, and the plan is shown again with that reason.
- *The front hears of each run as a message.* The engine's actor sends `RunFinished` and `RunsFinished` to the front, so no task waits for runs. Only the plan is asked for in a tracked task. `acton_ai::again::follow::Followed` is pure state in the view, which the front hands every answer: the plan, and the last batch of each turn. One batch is out at a time.
- *The same turn can be run as the chat is set now as well.* `PlanRuns` then has `compare`, and the engine puts the second set in the same plan (`RunPlan::compared`). What the next message would be sent with is asked of the conversation (`NextIsSentWith`) in a tracked task, once for the plan and once more for the start: the engine starts nothing when the two differ. The rates of the two sets and the change between them come with the end of the batch (`RunsFinished`), and the engine leaves the answers out that the token limit cut off.
- *A plan is for a turn, a number, one way or both, and the checks it was made with.* When one of these changes, the page takes the button away that starts it (`follow::fits`, and whether the plan compares). When another turn is shown, the plan is dropped.
- *Runs end with the engine that makes them.* A chat that goes back stops them, and so does the end of the front that began them, however it ends, because they would report to one that is gone. Going to another chat stops nothing: the front stays until the runs are over and the person has seen what they came to. When the engine stops, the actor stops its runs first, so runs do not keep the app open. A chat that is open can't be deleted, so no run is writing to the folder of a chat that goes.

`tests/runs_again.rs` checks these on real files.

**Asking the kept questions is the engine's as well.** `acton_ai::eval::Evaluation` asks every question of the project's `cases.jsonl` on the engine that answers in the chat, so what it costs counts on the same books and under the same cap. `evals` is the app's side of it and draws nothing. Its actor, the desk (`evals::desk`), runs where the chat has a project.

- *The desk decides by a pure state.* `evals::state::EvalsState` takes what happens (`Event`) and says what to do (`Effect`). What a front end reads is `EvalsView`, by a `watch`, and what it says is an `Intent`, by a queue.
- *The questions are asked as the chat in front would be*, by what answers in it and with its `AGENTS.md` files (`desk::Kit`).
- *A plan comes first, and it asks no model.* `Evaluation::prepare_beside` has the engine work out what asking would do. The person's yes names that plan (`Intent::Agree`). The model is told the `AGENTS.md` files that are in force in the chat and no others (`JobSetup::instructed_by`). Right before the start the desk looks whether they are still the ones agreed to, and prepares again when they are not.
- *No handler waits.* The engine's actor reports `TrialStarted`, `TrialFinished` and `EvaluationOver` to the desk as messages. The task that prepared the evaluation holds it and shuts it down when the desk lets go, which is before the engine stops. Another task watches the engine's actor, so an asking whose actor goes down without an `EvaluationOver` ends with what had come in (`Event::WentQuiet`). A desk that is cut off cancels its tasks as its state is dropped, so no model is asked for nobody.
- *A wait is part of what a front end reads.* The engine decides when to wait for a provider that fails, for how long and how often. It tells the desk with `EvaluationWaits`, and takes a trial back that it had begun with `TrialPutBack`. The state keeps the wait until something else happens to that model (`evals::state::Wait`), so a page that opens in the middle of it has it too. It holds the moment the wait ends, and the page counts down by a clock of its own, which runs only while something waits. A trial can also be put back with no wait after it, because no connection was made. It then begins anew. `TrialUnanswered` says that nothing of an answer has come for a while, and the state keeps that with the trial (`came::Slow`) until its result is in, it is put back or its model is over. A provider that never answered is not waited for, and neither is one that refuses every trial from the first: the engine ends that model with no `EvaluationWaits`. What was never sent comes as a result with `not_sent`, whose error is the failure that kept it back. The page says each such reason once and not again under every trial (`came::why_not_sent`), with how often it was waited for (`TrialError::waits`). Whether other providers answered in place of the one that was asked is the engine's count (`EvalResults::stand_ins`), and the page adds nothing up itself. It has no record, and `came::Stands::Unsent` keeps a question of which nothing was sent apart from one that nobody could judge.
- *Only a wrong answer is a failed one.* The engine tells it from one the provider never gave (`TrialResult::outcome`), and says of each call in a trial's record whether it was refused because nobody is asked. `evals::came` puts the trials of a question together.
- *A cost that is not known whole is a least.* A request that broke off may be charged for, and nobody says how much. The engine then gives a trial no cost, only the part it knows (`TrialResult::at_least_microusd`, with `unreported` requests). `came::paid` adds that up and counts the trials it is not sure of, and the page puts "at least" before the sum, or says that the cost is not known.
- *What was paid is told to everyone.* The desk broadcasts `PaidBeside` after each answer, and the front counts again, so the line with the chat's spending is never behind.
- *The results are the app's own.* `evals::shelf` keeps a folder for each project and asking. Which of them the next one is compared with is the engine's to find (`EvalFolder`): the last whole one of the same job, or of the same model asked with the same settings. Whether a change is more than chance is the engine's to say (`Comparison::is_shown`), and so is which questions it goes by: those that could be judged both times (`compared_cases`). With none of them the page says that nothing is compared.

- *Several models are the engine's line-up.* `acton_ai::eval::Lineup` asks them all, decides which take turns, and says which pairs differ by more than chance, which may once every answer is judged, and which have no question in common (`Pair`). The desk holds it the way it holds one evaluation: `LineupStarted`, `CandidateStarted`, `CandidateOver` and `LineupOver` come as messages, and `StopLineup` ends it. `evals::plan` has what a person chooses (`Choice`) and what that would do (`Plan`), for one model and for several.
- *The copies are the engine's.* `Choice::in_copies` has one model work in a fresh copy of the project for each answer (`EvalSetup::in_a_copy`). A line-up makes copies without being told. Whether the tools can change files at all is the engine's to say, by a notice in the plan, and `Plan::in_copies` reads it from there. So a front end offers the choice only where it does something.
- *A new place needs a yes of its own.* The engine says whether a model would send the questions somewhere the chat does not (`session::note::new_place`). The desk starts nothing until each such place is settled, whatever a front end draws.
- *A share is the engine's.* `Summary::rate_of_judged` leaves out the answers that nobody could judge, `Summary::interval` says how far to trust it, and `Summary::time_of_judged` how long an answer took. The app computes none of them.
- *Files are named by the engine.* Where a result went is read from `LineupOver` and `EvaluationOver`, and earlier ones from `EvalFolder`. The app knows none of the names.

`tests/kept_questions.rs` checks these against models of its own.

**The copies of changed files are the engine's too.** `acton_ai::kept_files::KeptFiles`, an actor in the runtime of the engine that answers, copies a file before `write_file` or `edit_file` changes it, to `kept/<conversation>/` beside the chats. It counts the commands that ran, because nobody knows what those change. `copies` is the app's side of it and draws nothing.

- *The session asks for them*, turn by turn, once the turn's record has begun and under the name the record has (`TurnId`), so what a turn changed can be told from what it was.
- *A turn never fails for them.* A chat that is saved nowhere, a chat without tools and a setup with `keep_changes = false` have no copies. Where the engine cannot make them, the turn goes on, and what it changed is not known.
- *Going back* to an earlier message, with its files or without, is the engine's session's (`acton_ai::session::back`). "Going back is asked of the session" below has the app's side.
- *Deleting them is the library's runtime's.* The engine that made them hears of no deletion, so the `RecordsRemover` beside the store is given their folder as well. What is left of them is on the same list. As it starts, `KeptFiles` also removes the copies of chats that the store does not have.

`tests/kept_files.rs` checks these on real files.

**Going back is asked of the session, and the chat is opened again after it.** `chat::back` keeps what the window draws of it as data (`Back`, `Came`), and names the message for the session that the person's pick stands for. The engine keeps running.

- *Nothing goes back before the person says so.* **Go back** at a message asks the session where the chat can go (`WhereTo`). The card lists what goes, what stays and what nobody knows. Only its buttons send a `GoBack`. A tracked task of the front waits for each answer, which comes back as a message.
- *The session ends when the chat goes back.* The conversation that goes on is another one, with a session of its own. `opening::Reopener`, a supervised child of the chat's supervisor, owns which session is the open one. It hears `SessionClosed` from the broker and opens the chat again when that names a conversation that goes on. When nobody can say whether the chat went back, the front tells it to open the chat again (`OpenAgain`), and what is saved shows it.
- *The files can go forward again without a card.* A chat that went back to before its first message has no message left a card could stand under. `Came` therefore has the engine's name for the last going back (`Came::undo`) and what came of undoing it (`Came::undone`), and `Intent::Undo` takes that one where no card offers any. The front holds back what the person sends until the answer is there, as it does for the card.
- *Each opening has a settings tool of its own*, because a session stops the one it was given as it ends. The desk, the copies, the records and the list of sessions stay, so a tool allowed with "Always" stays allowed.
- *Where the open chat is found.* The actor publishes `Standing` on a `watch` channel: the open session, how many times the chat was opened before, and whether it is being opened now or could not be. The front follows it, and `Engine::carried` and `Engine::shutdown` read it. A front that starts again finds the right session there.
- *An answer belongs to one opening.* What the front hears back carries the number of the opening it was asked in, so a late word about the session before says nothing about the one after it.
- *A message sent meanwhile waits in the outbox* and goes to the chat that goes on. When the chat cannot be opened again, the message goes back to the person, and the window shows why with a button for another try.
- *Closing in the middle of it is safe.* `Engine::shutdown` waits a moment for an opening that is on its way. One that ends later than that is closed by whoever finds it, so the claim on the chat is let go.

`tests/kept_files.rs` goes back through the real engine and store, also while the engine stops. `tests/front_of_session.rs` has the front between two sessions.

**One window writes to a chat.** Two windows of the app can run on the same file, and the store keeps them apart: a session of the store is claimed by whoever writes to it (`ClaimSession`). An engine's start claims the chat it goes on with (`OpenChat::take`), a saved chat is claimed before it is read (`Shelf::open`), and a deletion claims the chat first. A chat that is open in any window is refused with a notice, and none can be opened while it is being deleted. The list says which chats another window has open (`Listed::elsewhere`, from the store's `ListChats`, which looks at the claims and takes none). That is how it stood when the list was read, so it is shown and decides nothing: only a claim does. The engine's session lets the claim go as it closes. A chat that was read and that no session goes on with is let go by whoever holds it: the window keeps it as a `Held`, which sends `LetGo` when it is dropped. What becomes of a claim when an app ends without closing is the engine's to settle. The app kept lock files for this before, in `chat-locks` beside the chats' file. It leaves that folder alone.

**A chat in which nothing was said does not stay.** A chat is made in the store when an engine takes it, because the session saves into a chat that is there. It is not listed before something was said in it (`store::says_nothing`), and it is deleted when it is left empty (`OpenChat::left`). An app that did not close in order leaves one behind. So as the library starts it deletes the empty chats that nobody has claimed (`tidy`), before it says where the library is, so no chat of this run is among them. The store gets three seconds to list them. One that is busy for longer keeps them until the next start, and holds nobody up.
**Closing loses nothing.** `main` closes in order: `Shell` has the engines shut down (`Engines::close`), and each `Engine::shutdown` closes its chats first, while the engine still answers. A session hangs up its turn and saves it as stopped. Stopped side by side, the turn could end with whatever error a provider that was going away gave it. Then `Closing::close` puts a closing mark behind what the window sent. Stopping the actors at that point would not be enough, because the library may still have a title or a deletion to ask for. So the library is sent `Closing`, which arrives behind everything already in its mailbox, and from then on it says on a `watch` channel how many changes the store has not answered or has not been asked for (`LibraryState::unfinished`). The task that runs the library's life waits for that to reach nothing, for at most five seconds, and logs how many changes it gave up on if it does not. Only then are the actors stopped. `tests/saved_chats.rs` ends two turns of a new chat and gives it a title, closes at once, and reads the file with a store of its own.

**A library that is started again says what it may have lost.** The supervisor restarts a library that failed. The new incarnation reads the list afresh, and reads from the same `watch` channel how many changes the last one left unfinished. If there were any, the person is told that this many changes may not have been saved.

**A file from another version of the engine.** Before the store opens a file, the library asks the engine what opening would do (`schema_state`), which changes nothing. A file an older engine wrote would be upgraded in place, so it is copied first: `place::new_copy` makes an empty file beside it for its owner alone, never over an existing copy, and the database writes itself into that file whole (`VACUUM INTO`), journal included. The list then says where the copy is. With no copy there is no store, and the file is left as it was. A file a newer engine wrote is not opened, not changed and not copied, and the store's own message is what the window shows.

**The sidebar is drawn from what the library publishes.** The window holds the library's end of a bridge, as it holds the front's: `LibraryView` arrives on a `watch`, and the window sends `LibraryIntent`s (`Refresh`, `Rename`, `ThinkOfDeleting`, `Delete`, `LetGo`, `NoticeRead`, `RemainsRead`). `ui::sidebar` draws the list and changes nothing itself. Every press is a call on the window, which sends an intent to the library or emits an event to the shell. What the list says is decided in pure functions in `ui::format`: a chat's name, how long ago it was used, the folder's name, each notice in words, and the title that is made of what was typed. Which chat is an earlier version of which is no matter of the screen. The engine tells it (`memory::session_entries`), and the library puts it on each chat of the list (`Listed::under`). Which chats a person means by the words they type is the engine's rule too (`memory::SessionSummary::is_found`), so `Listed::is_found` asks it, and `ui::found` only says which of these the list shows and which part of a question a row needs so that nobody wonders why it is there. What is typed there is the window's own: nobody else has to know it, so it is no message to the library.

**Opening a saved chat is opening it in the engine of its folder, where that can have it.** The window emits `ChatPicked`. A chat that is open already is shown, in the engine that has it (see "Several chats at once"). For any other the shell asks the shelf on the workers (`Shelf::open`): that claims the chat, reads it, and gives back a `Reopened` with the engine's history and the session's rows. `own_model::opens_here` says whether the engine can take it with the model it had. If it can, `Way::go_to` gets it as a `Carried`, and starts the folder's engine when there is none. If not, that engine is replaced when nothing in it would be lost, and the window says what is in the way when something would. A chat another window holds, or one that was deleted since the list was read, is refused before anything here changes, and the list is read again. A new chat is the same step with nothing carried.

**Stopping the engine asks when it would stop something.** Going to another chat does not ask, because the one before goes on. What would stop, each chat's session says (`View::leaving`), as it does for the `acton-ai` command. The front publishes it with the view (`ChatView::leaving`), and `ui::leaving` decides whether to ask and says it in words. The card reads the view as it stands, so a call that starts or ends while the card is there changes what it says, and a yes covers what was on screen. A saved chat is claimed and read before the card appears, so one that can't be opened stops nothing here. When it would also reach a new provider, the one card says both. Other chats are named in it, and so is closing the app: `Going::Close` asks the same question before the window goes. After a yes the sessions are closed as always, which stops the turns, saves what they did and writes their records. Messages that only wait need no question: they are kept with their chat and are never sent by another one.

**A chat that somebody else went on with is not written into.** Between two engines nobody has the chat, and neither has this app while another window holds it and the chat goes on here unsaved. The engine's session takes what it finds in the store for what was said before, so the next turn would be saved behind turns this chat never saw. `Engine::launch` therefore compares the two after it took the chat (`library::holds_more`): a turn the carried rows do not have, by the name in its note, more questions or commands than they have, or another conversation, which is what going back leaves. Then the app lets go of that chat and goes on as a chat of its own, with everything that is on screen, and the list says so (`Notice::WentOnElsewhere`). Texts are not compared, because saved ones are without the setup's keys. `tests/saved_chats.rs` opens two libraries on one file for it.

**A saved chat is asked about before it goes anywhere new.** The model that answers is sent the whole chat with the next message. Each note says where its turn was answered (`note::Sent`: this machine, the app's own model, a host, the ChatGPT plan, or not known), from `models::places`, which an engine works out once from its providers as it starts. The window emits `ChatPicked` at once. The shell reads the chat (`Shelf::open`) and hands it to the window (`ChatWindow::read`), which decides with pure functions. `Reopened::last_sent` gives the place of the chat's latest saved question, and nothing when its note does not know. `models::opens_away` says where the chat would go with the model that answers. Whether that is somewhere new is the engine's rule (`note::new_place`), which the `acton-ai` command uses too: nowhere when that model is on this machine, and nowhere new when its place is the one the latest question was answered from. `opens_away_between` also counts a model that was picked a moment ago, for the time until the engine says that it answers, and `asks_again` makes a yes count only for the place the question named (`NewPlace::is_settled_by`). Only the latest question counts. A chat that was sent to a host and has been answered on this machine since is asked about before it goes to that host again, because the later turns were never there. While the question stands, the window holds the chat that was read, with its claim. Nothing is sent and no engine is started on it. A yes emits `ChatAllowed` and the shell goes on with that chat. A no, another pick, a new chat or deleting that chat lets it go. While the shell reads a chat, the model cannot be changed (`fetching`). Once the chat is open, the picker's own question covers any later move.

**A title is the store's, and the list is the only place it is read.** `Rename` goes to the library, which asks the store (`SetSessionTitle`) in its turn among the other changes and reads the list again when the store has answered. The window never keeps a title of its own: the card of the open chat and its row are both drawn from the list. A title the store refuses is a notice.

**A store that cannot be opened is said.** The library then publishes why and saves nothing. The window is never left with an empty list and no reason.

## acton-reactive 12, feature by feature

| Feature | Used | Where, or why not |
| --- | --- | --- |
| One actor owns each piece of state | Yes | The engine's session owns the conversation, and `Front` what the app adds to it. `Account` owns `AccountState`, the sign-in for the whole app. `Library` owns `LibraryState`, the list of saved chats, their titles and their deletion. `Reopener` owns which session of the chat is the open one. `spent::Tally` owns what the engines of this run have used. The engine's `Chooser` owns the choice of a first model while there is one to make. |
| Ordered handlers (`mutate_on`) | Yes | Every handler of the front. The ones that only take something in (a tick, a count, a setting that changed) are `mutate_on_sync`. The ones that can have something for the session (`Intent`, a new view, a choice that was taken) return a pending reply that delivers it, so it is on its way before the next message is taken. |
| Read-only handlers (`act_on`) | No | The window reads the published view, and nobody asks the front anything. |
| Supervision and restart | Yes | The engine supervises the session of the chat. `workspace` supervises a `chat` for each open chat, one for one, and `chat` supervises `front`, `opening`, `instructions`, `caller` and `pictures` the same way. `Engine::front` hands out the supervisor's view of it, which the restart tests use to end one incarnation and wait for the next generation. `standing` supervises `account` the same way, on the sign-in's own runtime, and the saved chats have a `standing` of their own over `library`. The state of `instructions` is all on disk, so a new incarnation looks again. `workspace` supervises `settings` too, and `catalog`, which goes on from what it last published, and `evals`, whose new incarnation starts with nothing asked: what came in before is in the files. The tally has no supervisor: it cannot fail in a handler, and it holds nothing a restart could bring back, since the count it stands for is only in it. The choosing of a first model has none either: it lives as long as one page, and looking again finds all it held. |
| Blueprints (`supervise_with`) | Yes | `chat::front::configure` builds every incarnation of the front, from what was published last. `opening::configure` builds every incarnation of `Reopener`, which goes on with an opening that was not finished. `account::actor::configure` builds every incarnation of the account actor, and `library::actor::configure` every incarnation of the library, which reads the list afresh. `settings::actor::configure` builds every incarnation of the settings actor, which asks the keeper afresh and keeps the run's record of changes. `catalog::actor::configure` builds every incarnation of the catalog. `evals::desk::configure` builds every incarnation of the desk of the kept questions. |
| Broker (publish and subscribe) | Yes | `Reopener` subscribes to `SessionClosed`, which says that a chat goes on as another conversation. The front subscribes to `CallAnswered` (what the desk was told), `LimitsChanged` (new prices), `ConfigChanged` (the caps) and the app's own `PaidBeside` (something was paid for beside the chat). The account actor subscribes to the sign-in service's `SessionEnded`. The task that asks the engine where a cap in tokens stands asks the broker `FlushBroadcasts` first, so that what the turn used is in the accountant's mailbox. The catalog subscribes to `ProvidersChanged`, and to `LimitsChanged` for the size of a model's context window. The settings actor subscribes to the keeper's `ConfigChanged`. |
| Request and reply (`ask`) | Yes | No handler ever asks: a handler that waits for a reply holds its mailbox. The window does not ask either, because it needs the newest state continuously, which is what the watch channel is for. An engine on its way asks the account actor for the sign-in service (`ServiceWanted`), also from a task of its own. The saved chats ask outside every mailbox only: while starting, whether the store opened its file and which chats are empty, and when a chat is claimed, made or read. The front asks from tasks it tracks: the session, to take a choice; the engine, where the count stands; the records, what a turn sent. Each has a deadline, and the answer comes to the front as a message. An engine asks the tally what was used so far from the task that starts it, and the task that stops an engine asks the engine for its last count. |
| Reply envelopes | Yes | What the front sends the session names the front as the place the answer comes back to (`create_envelope`), so `Submitted` is a message like any other. It answers each `CommandPrinted` of the engine's shell with `OutputShown`, which is how the shell knows that it may send more. The account actor keeps the envelope of a `ServiceWanted` that came before the saved sign-in was read. The library sends every request to the store in an envelope that names itself as the return address, and handles the answer as a message. The settings actor asks the engine's configuration keeper for its list the same way. |
| Scheduled sends | Yes | The elapsed time of a running turn is a `Tick` from `send_every`, cancelled when the turn ends. |
| The actor's clock | Yes | Time enters the drawing from the engine's clock (`ActonAI::now`), which also times the turns, so what is on screen and what is on the receipt go by the same one. |
| Lifecycle hooks | Yes | The front's `after_start` publishes the chat as it stands, follows the session and subscribes to the broker. It then asks the engine's keeper what it holds, by message, so that a front that starts again goes on by a rule about tool calls that was changed. Its `before_stop` ends the task that follows the session and cancels the clock. That hook runs only on a graceful end. So the front, the actor that opens a chat again, the desk of the facts and the desk of the kept questions also cancel their tasks as their state is dropped, which covers every end: what they leave behind would ask a model, or keep a chat or a store open, for nobody. The other actors' tasks only read, or end by themselves within a limit. The account actor's `after_start` subscribes and sends itself the message that reads the saved sign-in. The settings actor's `after_start` subscribes, gives back a change its last incarnation left held, and then asks the keeper for its list. Its `before_stop` tells its tasks that it is stopping, so that none goes on listening for a late answer. |
| Tracked tasks | Yes | The front tracks the task that follows the session, the reading of pictures, a choice on its way to the session, the one that follows the approval desk's rule, and the ones that ask for the count and the records. The intent carrier is tracked by the chat's supervisor. A change to a setting, and the word for one the keeper holds, are asked of the engine's keeper by tasks the settings actor tracks. The catalog tracks each question to the engine's provider registry, and tells the ones that wait for a service when it stops. The desk of the kept questions tracks the task that prepares and holds what asks them, and the one that watches the engine's actor. Stopping an actor waits for its tasks. Every question the account actor puts to the sign-in service is a tracked task whose result comes back as a message. |
| Runtime channels | Yes | The bridge (`mpsc`, `watch`), the session's view (`watch`), the approval desk's rule (`watch`) and the signal that a front is stopping (`CancellationToken`). That the program has to end is a `watch` too. The sign-in has a bridge of the same shape, a `watch` that says where the account actor is, and a `oneshot` per attempt for giving it up. The saved chats have a bridge of that shape as well, and a `watch` on which the library says how much is still on its way to the store, which is what the app waits for when it closes. |
| Child actors | Yes | The front and the app's other actors are supervised children of the workspace, or of a chat's supervisor under it. |
| Test support | Yes | `tests/streamed_turn.rs` and `tests/tool_approval.rs` run whole turns through the real engine and actors and read the result from the bridge, with no sleeps. `tests/chatgpt_sign_in.rs` runs the sign-in through the real account actor, the engine's real service and its stand-in for OpenAI. `tests/agents_file.rs` checks what the model is sent of a project's file. `tests/first_model.rs` chooses a model from a server of its own and starts an engine from the file that was written. `tests/sandboxed_files.rs` has the file tools work in the real sandbox beside the app's own files, and has a `main` of its own for that, since the sandbox starts the running program again. `tests/into_the_running_turn.rs` sends messages while a turn runs and checks what the model is sent, what the window shows and what a saved chat gives back. `tests/own_commands.rs` runs real commands through the engine's shell and reads what the model is sent of them. `tests/saved_chats.rs` runs the library against the engine's real store on a scratch file, alone and behind a real engine on the scripted model. |
| IPC, network exports, replicated state, placement, Wasm | No | The app is one process on one machine. The session database belongs to `acton-ai`'s own store actor. |

### A finding: where a task tracked from outside an actor runs

The engine runs its actors on an `ActorHost`: acton workers that carry the application's Tokio context, so actor code can use Tokio's network, timers and blocking pool. A task takes the runtime of the thread that spawns it. `TaskTracker::spawn` uses `Handle::current()`, and for a thread that is not an acton worker that is acton's shared process-wide runtime, whose threads have no Tokio context.

So the same call lands in two places:

```rust
// Inside a handler: the caller is one of the host's workers. The task
// runs on the host, and Tokio is there.
actor.handle().tracker().spawn(async {
    tokio::task::spawn_blocking(work).await // fine
});

// From the wiring, which runs on a Tokio worker: the caller is no acton
// worker. The task runs on acton's shared runtime.
let (_host, mut runtime) = ActorHost::launch().await?;
let root = runtime.new_supervisor::<Root>(SupervisionStrategy::OneForOne).start().await;
root.tracker().spawn(async {
    tokio::task::spawn_blocking(work).await
    // panics: "there is no reactor running, must be called from the
    // context of a Tokio 1.x runtime"
});
```

The task is still tracked, and stopping the root still waits for it. Only its thread differs, and nothing says so until the task first needs Tokio.

Two ways around it. `TaskTracker::spawn_on(task, host.runtime().handle())` names the host, so the library's carrier runs beside its actors. And acton's own `runtime::task::spawn_blocking` has a pool of its own and works from either runtime, so what it does can be awaited from either. The older carriers (`carry` in `account`, `carry_intents` in `engine`) are still spawned the plain way. They only use acton's channels and sends, which work on any runtime, and the engine keeps its host to itself.

## Where the model comes from

`setup` finds the model before anything starts. It looks for the app's own file first and then for the `acton-ai` command's file in the person's configuration folder, and it only reads them. It does not read the `acton-ai.toml` that the command reads from the folder it is started in ("Whose setup counts" above says why). From the file it keeps the providers, the default provider, the rules for cutting a long history, the spend cap, the sandbox, the rules for the tools, the MCP servers, the web search and the skills, and reads how the file wants changes approved. It drops every other section: saved sessions, audit records and telemetry belong to the command's own folders.

A spend cap is never dropped, in dollars or in tokens, and neither is a tool the person denied in writing or a sandbox they made stricter. One case cannot be honoured: a cap in the command's file that keeps its spending in a ledger, because the app would have to write to the command's ledger. That setup is refused with the reason, and a file of the app's own starts the app.

The result is a value, decided once: a setup to start the engine from, or a problem to show. What the engine can answer with never changes while it runs, so it is passed to the window as plain data (`models::Running`). Which of those models answers the next message can change, and the chat's session owns that ("Changing the model and the effort" above).

The person can pick any provider of the setup or one of the models of their ChatGPT plan in the window. That choice wins over the file's default provider, and the file still gives every rule: its spend cap, its sandbox and its tool rules. With no file at all the plan answers under the app's defaults.

### Choosing a first model

When there is no file, the window offers to write one. The engine's library does the work: its `FirstModel` actor looks for Ollama and for keys, asks a server for its models and creates the file (`acton_ai::first_model`). Its `Chooser` is the actor that owns the choosing: what the machine has, what a server of the person's own said, and how far the file is. The rules are in its pure part, `Choosing`, so they are the same on every front end. The app adds `first_model`: the ends a front end holds, which file is written, and what the file says above its settings.

- *Everything is a message.* What the person does goes to the chooser as a `Choice`, and what it shows comes back on a watch channel. One task of the app carries both, and no handler waits for a server.
- *An answer that is late is dropped.* A list is taken only from the server that was named last.
- *One choice writes one file.* While the file is being written, and once it is there, no other choice is taken. A provider whose key the app was not started with is not taken either.
- *The file is the app's own, and is only ever created.* `Problem::NoFile` carries its place. The library's `Choice::Use` names a file, and a front end has no way to: `Intents::choose` puts in the one the choosing was started for. If a file appeared there meanwhile, the library refuses, and the window offers to start with that file.
- *No key passes through.* The library says whether a key is there and not what it is. An address that holds a name or a password is refused before it is asked or kept.
- *The two actors end with the page.* They have no supervisor: all they hold is found again by looking again. When the front end drops its `Intents`, the runtime stops, after a file that is being written is finished.
- *Another front end needs only the `Bridge`.* `tests/first_model.rs` goes from a server's list to a running engine with nothing else.

## Opening the window

Reading the setup is quick. Starting the engine is not always: a server on the same machine may load its model first, which can take a minute. So `engine::begin` reads the setup, starts the engine in a task on the workers, and returns at once with an `Opening`: either the problem that is already known, or an engine on its way.

The window's root view, `ui::Shell`, is built from that value before the engine exists. While the engine starts it shows "Loading the model", the file the setup came from and a running time, and after a few seconds a sentence on why a start can be slow. When the task ends, the shell becomes the chat window or the window that explains the problem.

This is the one value that crosses from the workers to the window outside the bridge, and it crosses once: it is the task's result, and it carries the bridge. No actor of the app exists before it arrives, so there is nothing to send a message to. Closing the window during the start ends the app without waiting: when the window has gone, `main` lets the workers go without waiting for work that is still blocked on them.

The scripted model (`--scripted`) goes through the same engine with a provider client of its own. Tests and demos use it, so they need no server.

## What this slice leaves out

- The app's own files are the ChatGPT sign-in, which the engine writes, the choice of model, and the chats with their records and kept files. The model's tools write only what the person allowed, in the folder shown.
- The built-in tools, those of MCP servers and the two for skills only. Sub-agents are not offered to the model yet, though the window can show what one asks.
- A stop clears every question that is open, also one of an agent whose turn was over before.
- A server's prompts, resources and events have no place in the window.
- A session that is started again after a failure shows its text but not its tool calls or receipts: it rebuilds from the engine's history and draws only what was said. A saved chat that is opened again shows them, from its notes.
- A reopened chat is asked about by where its latest question was answered. There is no list yet of every place a chat has been sent.
- When a turn that was stopped or failed had taken in messages and its chat is then opened again, **Try again** asks the question as a new one: the engine's history does not say which messages went into the turn.
- A command of the person's own is saved as the model was given it: without its colors and the time it took, and without the lines that were left out of the note. One that still runs when the app closes or the chat is left is stopped and not saved.
- A cap whose setup names no ledger file is counted across the engines of one run of the app, for a cap in dollars as for one in tokens, and starts again when the app is closed. The list of models says so for a cap in tokens. A ledger file in the app's own setup keeps the count across restarts too.
- An edit to the setup file counts at once only where the engine follows it, and the rest from the next engine. The settings page shows the engine's own list of settings under its headings, and `settings::here::offer` says which of them it changes. A change used "for now" is the engine's "for this run". It holds for every chat in every folder, also in one that is opened later. Everything is set up anew for a change that only the next start reads, and for a model the only engine was not started with, so the change can end before the app is closed, and the page says so. What is read as an engine starts is offered only to be saved, since a change to it for this run would be taken by nothing. A cap or a price of the app's own file is taken out by the same message as any other value (`SettingChange::unset`), and whether that needs a typed word, or cannot be done, is the keeper's to say.
