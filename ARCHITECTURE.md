# Architecture

Acton AI for the desktop is the `acton-ai` engine behind a GPUI window. The engine is the same one the `acton-ai` command uses. Nothing of it is reimplemented here and no command is run as a subprocess.

This note covers the rules the code follows, the actor tree, one streamed turn from the key press to the receipt, how a tool call waits for the person's answer, how the ChatGPT sign-in and the saved chats live beside the engine, and where each feature of acton-reactive 12 is used or why it is not.

## The rules

1. **Every piece of changing state has one owner.** A conversation is owned by one session actor. The window owns only what is the window's: where the transcript is scrolled to, which tool calls are opened and what is typed in the input box.
2. **Work and results are messages.** A question, a piece of the answer, a tick of the clock and the outcome of a turn all reach the session as messages.
3. **Nothing waits inside a handler.** A handler of the session decides and returns. The only thing one of them awaits is the delivery of an answer it has already decided, to a caller that is waiting for it. Waiting on the model happens in a task the session tracks, and waiting on the person happens nowhere: the question is state, and the answer is a later message.
4. **No shared locks.** There is no `Mutex` or `RwLock` in the crate's own code. (The lock file of a saved chat is a different thing: it keeps another window of the app out, and nothing in this process is shared through it. See "Saved chats".)
5. **GPUI owns the main thread.** The actors run on their own workers. One bridge joins the two, and neither side ever blocks the other.
6. **No answer means no.** A tool call that can change something runs only on an answer the person gave to that very question. Every way of not getting one refuses the call.

## Patterns in the window

| Pattern | Where |
| --- | --- |
| One-way data flow (model, view, intent) | The session publishes a `ChatView`. The window draws exactly that. What the person does goes back as an `Intent`. The window never edits the conversation. |
| Functional core, imperative shell | `chat::state::ChatState` is a pure state machine: `apply(Event) -> Vec<Effect>`. It knows no window, actor, clock or model, and is tested by replaying events. The session actor is the shell that feeds it and carries out its effects. |
| Derived view state | `ui::turns` groups the published rows into numbered turns, and `ui::format` writes every number and time. Both are pure functions with tests. |
| GPUI entities | `Shell` is the window's root view and holds what is shown: the start, the chat, or the explanation of a missing setup. `ChatWindow` is the chat's view entity. The component library's `MessageScrollerState` and `TextareaState` are entities it holds. |
| GPUI actions, key contexts and focus | Shortcuts are actions bound in the `Chat` key context (`Esc` is `StopTurn`, `F1` is `ToggleHelp`). The input box has the focus when the window opens. While the settings or the help are open in its place, that page has the focus, and `Esc` leaves the page before it stops a turn. |
| One theme module | `theme` holds every color, type size and distance, from the shared brand tokens. Nothing else names a color. |
| Progressive disclosure | Each tool call is one line: its name, what it was given, who allowed it and how it went. The line opens to the full arguments and result and closes again. Which lines are open is the window's own state, like the scroll position. |
| A confirmation that cannot be answered by accident | A waiting question is a card in the transcript with its own buttons. No button has the focus when it appears, `Enter` still belongs to the message box and never answers, and the buttons stay off for the first half second so a click aimed at something else cannot land on them. The buttons can be reached with `Tab` and pressed from the keyboard, which takes two deliberate keys and keeps the question usable without a pointer. `Esc` stops the turn, which is a no. |
| Untrusted text stays in its box | Everything the model or a tool wrote is drawn as one-line monospace text or inside a bordered block, with the window's own label above it. The engine's `approval::make_safe` replaces control codes, direction marks and characters that take no room with a visible mark, and `trust::shown` fences the text so it cannot close its block. Two texts of an edit are compared as they were written and made safe only for showing, so a difference in a hidden character is still a difference. The words "allowed by you" are only ever the window's. |
| Desktop chat conventions | The input is pinned to the bottom and the transcript scrolls above it and follows its end. `Enter` sends, `Shift Enter` makes a new line, `Esc` stops. The step, its running time and how to stop are always on screen while a turn runs. |

Still to come, on the same patterns: a command palette, and a drawer beside the chat for what belongs to one turn. The window is a row of columns, so the drawer is one more column.

## The actor tree

```mermaid
flowchart TD
    subgraph main["Main thread (GPUI)"]
        W["ChatWindow<br/>view entity"]
    end
    subgraph workers["Workers (acton-reactive)"]
        WS["workspace<br/>supervisor, one for one"]
        S["session<br/>owns ChatState"]
        ST["settings<br/>owns SettingsState"]
        AS["asker<br/>holds nothing"]
        IN["instructions, the engine's InstructionFiles<br/>owns which files are in force"]
        FA["facts<br/>owns FactsState"]
        CA["caller<br/>owns what was last seen"]
        PF["project-files, the engine's ProjectFiles<br/>owns what is known of the folder"]
        FF["files-found<br/>holds nothing"]
        CT["catalog<br/>owns CatalogState"]
        R["token relay<br/>one per turn"]
        subgraph engine["acton-ai engine"]
            K["kernel"]
            P["provider"]
            PR["provider registry"]
            CK["configuration keeper"]
            SP["setting proposals"]
            AG["agreements"]
            SH["shell"]
            FS["fact store and its watch"]
            AT["attention"]
            B(("broker"))
        end
    end
    W -- "Intent (queue)" --> S
    S -- "ChatView (latest value)" --> W
    ST -- "SettingsView (latest value)" --> W
    W -- "settings Intent (queue)" --> ST
    WS -- supervises --> S
    WS -- supervises --> ST
    WS -- supervises --> AS
    WS -- supervises --> IN
    WS -- supervises --> FA
    WS -- supervises --> CA
    WS -- supervises --> PF
    WS -- supervises --> FF
    WS -- supervises --> CT
    W -- "Looking (queue)" --> PF
    PF -- "FilesFound" --> FF
    FF -- "FilesFound (latest value)" --> W
    S -. "the turn's task asks PrepareMessage, with a deadline" .-> PF
    S -- "ChatView (latest value)" --> CA
    IN -- "InstructionsView (latest value)" --> CA
    W -- "whether the person is there (latest value)" --> CA
    CA -- "Happening" --> AT
    B -- "StandingChanged, Notice" --> CA
    CA -- "Calls (latest value)" --> W
    FA -- "FactsView (latest value)" --> W
    W -- "catalog Intent (queue)" --> CT
    CT -- "Catalog (latest value)" --> W
    CT -. "tracked tasks ask ListProviderModels and AddModel, with a deadline" .-> PR
    CT -. "a tracked task asks ChangeSettings, with a deadline" .-> CK
    B -- "ProvidersChanged" --> CT
    W -- "facts Intent (queue)" --> FA
    FA -. "tracked tasks ask ListFacts, SaveFact, UpdateFact and ForgetFact, with a deadline" .-> FS
    FS -- "ProjectMemoryChanged, while somebody looks" --> FA
    IN -- "InstructionsView (latest value)" --> W
    W -- "instructions Intent (queue)" --> IN
    IN -. "tracked tasks ask CheckAgreement and RecordAnswer, with a deadline" .-> AG
    S -. "the turn's task asks InForceNow, with a deadline" .-> IN
    SP -- "ProposeSetting, ProposalWithdrawn,<br/>ProposalStillOpen" --> AS
    AS -- "the same message" --> S
    S -- "ProposalAnswered, ConversationOn, PersonSpoke" --> SP
    SP -- "a change the person agreed to" --> CK
    ST -- "ListSettings" --> CK
    CK -. "SettingsList (reply, as a message)" .-> ST
    ST -. "a tracked task asks ChangeSettings or ConfirmChange, with a deadline" .-> CK
    ST -- "WithdrawChange (a held change nobody will answer)" --> CK
    S -- "ListSettings (at its start)" --> CK
    CK -. "SettingsList (reply, as a message)" .-> S
    B -- "ConfigChanged" --> ST
    B -- "ConfigChanged" --> S
    S -. "starts a tracked task for each turn" .-> R
    P -- "StreamToken" --> R
    R -- "TurnToken" --> S
    B -- "LLMStreamStart, TurnLifecycle,<br/>LLMStreamToolResult" --> S
    K -- "Question (from the approval desk)" --> S
    S -. "Answered (reply, later)" .-> K
    B -- "CallAnswered" --> S
    S -- "RunCommand, StopCommand" --> SH
    SH -- "CommandPrinted, CommandEnded" --> S
    S -- "OutputShown (reply)" --> SH
    K --- P
```

- **workspace** is the root of the app's own actors. It supervises each session and starts it again if it ends by accident. It holds no state.
- **session** owns one conversation, its tool calls and the questions that wait for the person. It is built from a blueprint (`chat::session::configure`), so a session that is started again rebuilds what it shows from the history the engine still holds. The engine keeps a question from the moment it sends it, and an answer only when it is whole. A turn that was cut off therefore comes back as its question and a line that says no answer is on record. Receipts are not part of the engine's history yet, so restored turns have none. `tests/session_restart.rs` ends a session after a turn, and in the middle of one, and reads what the next incarnation shows.
- **settings** owns what the window shows of the engine's settings. See "The settings" below.
- **asker** is the one address the engine sends a model's proposals to. It hands each to the session that runs now. See "A model's proposal to change a setting" below.
- **instructions** owns which `AGENTS.md` files are in force. It is the engine's actor (`acton_ai::instructions::InstructionFiles`), which `workspace` supervises here. See "A project's AGENTS.md" below.
- **facts** owns what a person sees when they go through what is remembered. It runs where the chat has a project. See "What is remembered about a project" below.
- **caller** tells the engine's attention actor what happens in the chat, and the window what the person is to be told. See "Calling the person back" below.
- **project-files** finds the files an `@` may mean and reads the pictures a message names. It is the engine's actor (`acton_ai::mention::ProjectFiles`), and **files-found** passes what it finds on to the window. See "Files and pictures in a message" below.
- **catalog** owns what a window shows of the models a provider has besides the ones the engine runs. See "Every model a provider has" below.
- **token relay** lives for one turn. The engine's `StreamToken` does not say which turn it belongs to, so each turn has its own relay that marks every piece with the turn's id. A piece still on its way when a turn is stopped arrives at a relay that has gone, and never at the next turn.
- The **engine's** actors (kernel, provider and the rest) are `acton-ai`'s own. The session shares their runtime and their broker.

Two actors of the engine's library live only while nothing is set up, on a runtime of their own: its `FirstModel`, and the `Chooser` that keeps the choosing. See "Choosing a first model" below.

Three more actors live as long as the app, each on a runtime of its own beside whichever engine runs: the account actor (the ChatGPT sign-in), the library (the saved chats) and the tally (`spent`, what the engines of this run have used).

## The bridge

`bridge` is the only connection between the window and the actors. It is handed to the window once, when the engine has started (see "Opening the window").

| Direction | What | Carried by | Why this one |
| --- | --- | --- | --- |
| Window to actors | `Intent` | An unbounded queue | Every intent matters and their order matters. Sending never blocks the main thread. A person cannot type fast enough to make the queue long. |
| Actors to window | `ChatView` | A watch channel: the latest value only | When pieces of an answer arrive faster than the window draws, the window skips to the newest view. No backlog can build up, so streaming stays smooth however fast the model is. |

The settings have a channel of the same kind beside it: the settings actor publishes a `SettingsView` on a watch channel and `Engine::settings` hands out a reader. What the person does on the page goes the other way through a queue of the same kind as the chat's: `settings::Intents`, which a tracked task (`settings::actor::carry`) carries to the settings actor, following it across a restart.

A task tracked by the workspace takes intents off the queue and sends them to the session. It asks the supervisor for the session's current handle each time, because a handle names one incarnation of an actor and goes stale across a restart.

## One streamed turn

```mermaid
sequenceDiagram
    actor Person
    participant W as ChatWindow
    participant S as session
    participant T as turn task
    participant R as token relay
    participant E as acton-ai engine

    Person->>W: Enter
    W->>S: Intent::Submit
    Note over S: apply(Submitted)<br/>effects: StartTurn, StartClock
    S-->>W: ChatView (question, step Sending)
    S->>T: spawn, tracked
    T->>R: start
    T->>E: conversation.send_streaming(question, relay)
    E-->>S: LLMStreamStart (broker)
    Note over S: step Thinking
    loop every 100 ms
        S->>S: Tick (send_every)
        S-->>W: ChatView (elapsed time)
    end
    loop each piece
        E->>R: StreamToken
        R->>S: TurnToken (answer id, text)
        Note over S: apply(Token), step Answering
        S-->>W: ChatView (longer answer)
    end
    E-->>T: CollectedResponse
    T->>R: stop, which drains it
    T->>S: TurnFinished (outcome)
    Note over S: apply(Finished)<br/>effect: StopClock
    S-->>W: ChatView (answer with its receipt)
```

**Stopping.** `Esc` sends `Intent::Stop`. The state machine marks the turn as stopping and asks for `CancelTurn`. The session fires a one-shot signal, the turn task drops the engine's future, and the engine cancels the request. The task then reports `Stopped`. What had arrived stays on screen, and pieces that arrive after the stop are ignored.

**Trying again.** `Intent::Retry` puts the last question to the model again. `ChatView::retry` says what that would be, so a front end only has to offer it: `TryAgain` for a question with no answer, `AskAgain` for one that was answered. An answered question is submitted once more. One with no answer keeps its row and the row of the try before, and its turn goes to the engine as another try (`TurnOptions::again`), which does not add the question to the history a second time and leaves the tool work of the earlier try in front of the model. So a question can have several answers in a row. The window draws them in one turn.

**Messages that wait.** One thing runs at a time, and what the person sends meanwhile waits in the session. The rules are the engine's, `acton_ai::input::MessageQueue`, a plain value that `ChatState` owns, so they are the ones `acton-ai chat` goes by. `chat::Queue` is that value with the names of the app's own rows in it:

- *A question goes into the running turn.* The engine asks the session for it at each pause of a turn (`TurnOptions::add_from`, `AnythingToAdd`), once the tools have returned and before the next request. The session answers through the reply envelope with what may go (`ChatState::hand_in`). One that names a file with `@` needs the disk first, so a tracked task reads the pictures and gives the answer. A late answer is dropped by the engine, which asks again at its next pause. `Added` says which messages went in. They leave the queue and become `Said` on the answer, with the place where they went in, so the window draws them there and a front end with another layout can too. The turn's task names them once more before it reports the end (`TookIn`), so that none is sent twice. A command waits for the end of the turn (`Goes::AfterTheTurn`), and so does what stands behind it.
- *What lets the next one go.* When a turn ends with messages still waiting, an answer that arrived or was stopped does. One that failed holds them all, and `Intent::SendNext` sends the first. A command of the person's own changes neither.
- *A message that waits is still what the person typed.* It is submitted when it goes, by the same way as one that did not wait, so a `!` in front of it is a command then. Nothing read from a saved chat gets into the queue, and nothing in it is saved.
- *Taking one back is asked for, not done by the window.* `Intent::TakeBack` names the message, and the next view says what was taken (`Queue::taken`). If the message went first, or is on its way into the turn, nothing comes back, so a message is never both sent and in the box.
- *Another model.* A pick made while messages wait pauses them (`Intent::Pause`) until that model has taken over, and `Intent::GoOn` lets them go. When it needs a new engine, the window sends `Intent::HandOver` and stops the engine only when a view says `is_handed_over`. The session takes its intents in order, so everything the person sent before is in that view, and the queue goes along in `Carried`. The next engine keeps them until its window says `GoOn`.
- *A session that was started again* gets the messages back held, because what became of the turn before is not known.

`ui::queued` draws the list. `acton_ai::input::Recall` is the way back through earlier messages with `Up` and `Down`, a plain value the window keeps, since what stands in the box is the window's alone.

**A command of the person's own.** A submitted text that starts with `!` is a command. Only `Event::Submitted`, at once or after it has waited, is looked at for one (`ChatState::submitted`): a question that is asked again, a restored row and anything a model or a tool wrote go another way and are never run. The engine's `shell` actor runs it, in the folder the tools work in, and the session is where its messages come back:

- `CommandPrinted` brings the next lines. The session puts them on the row and answers `OutputShown` through the reply envelope, which is what lets the shell send more. A command that prints faster than the window draws is so held back and never fills a mailbox.
- `CommandEnded` brings how it ended and the note for the model. A tracked task (`chat::command::put_on_record`) takes the tokens of the ChatGPT sign-in out of the note, gives it to the conversation (`Conversation::note`), waits for the conversation to settle and hands the saved chats what was added. It then sends `Over` to the session, which settles the row. Until then the chat is busy, so the next question always has the note in front of it.
- `ChatView::running` is the command that runs, and a settled one is a row of `Role::Command` with its output (`own_command::Ran`). Colors are kept as what the command asked for (`shell::Paint`), and only `Palette::terminal` turns them into colors of this window.
- The note is a message in the person's place that they did not write, so `note::is_question` leaves it out wherever questions are counted or looked for. The engine reads it back when a saved chat is opened (`acton_ai::memory::note::read`), and `noted::restored_rows` draws what it gives.

**On its way out: the session's own rules.** The engine has a chat session of its own (`acton_ai::session`), made for every front end, and it will take the place of `chat::session`, `chat::state`'s rules and `chat::noted`. What the window draws stays as it is. `chat::drawing::Drawing` makes a `ChatView` from the engine's `View` and from what only the app knows (`Known`): what a command prints while it runs, the pictures left out of a message, the pictures a model was not shown, spending and caps. It is a plain value with no actor and no clock in it, tested on the engine's own rules (`session::rules`), on its rows of saved chats against what `noted::drawn` makes of the same chats, and on a running session (`tests/drawn_from_session.rs`). Nothing in the app uses it yet. Two things are different from today. The engine tells that project memory changed in words for the model and not in numbers, so the line says that it changed and not how much. And a message that went in between two calls with no text between them is drawn behind both.

**Closing.** The window does not close at once. It starts the engine's shutdown on the workers and quits when that has finished, or after three seconds if it has not. The shutdown first closes the intent queue, which ends the carrier task, and then stops every actor. A session that stops hangs up its turn in `before_stop`, so closing never waits for the model.

## Tools and approvals

`trust` is the one module that knows the safety rules, and the rules are the engine's own, the ones the `acton-ai` command follows too: which tools can change something (`acton_ai::approval::needs_approval`), and the folder, the sandbox and the built-in tools as one call (`ActonAIBuilder::safe_start`, in `engine::configured`). With it goes the engine's own approval desk (`acton_ai::approval::desk`, given with `SafeStart::ask_through`), which rules on every call and refuses a change until someone can be asked. The app has no rules of its own beside the desk's. It asks for one thing: `never_unasked`, so that "auto" is "ask". What there is to show of a call is the engine's too (`approval::call_parts`): its arguments by name, the lines of a change, and where what is long is cut. The app has the drawing (`ui::calls`) and the words (`ui::came`).

**Where tools work.** The tools are confined to one folder, the one the app was started in or the one named with `--workspace`. Started in the home folder or in `/`, the model gets no tools at all, and the header says why and offers "Choose a folder". The header names the folder, what the sandbox keeps in and what happens before a change.

**What the sandbox really does.** The engine's sandbox runs a call in a process of its own with a cleaned environment, and asks the kernel to keep that process's writes inside the folder. By default it goes on without the kernel's part where there is none. So "a sandbox is configured" is an intention and not a fact. The engine asks the kernel itself and says what is in force (`ActonAI::safeguards`), and the app has the words for it (`trust::held` and `trust::holds`). The header says "sandbox on" only when the kernel confines, "sandbox partial" when the call only runs apart, and "sandbox off" when there is none. Every question repeats it as a sentence.

**MCP servers are the engine's.** The engine starts each server of the setup as a supervised actor, restarts one that dies, gives the model their tools and stops them in order when it shuts down. The app keeps no actor and no process of its own for them. It does five things around that:

- *It starts none where the model has no tools.* There is no approval desk then, so a call would run without a question. `engine::configured` takes the servers out of the setup in that case.
- *It says where a program starts.* `servers::started_in` fills in the tools' folder for a server with no `cwd`, which is the folder the command starts it in. A window is often started somewhere else.
- *It says whose tool a call is.* `servers::connected` lists the servers the engine is connected to, with the tools each offers, and `Tools::On` carries the list to the front end. The question about a call is worded from it (`ui::format::given_to`), because the folder and the sandbox named for a built-in tool hold no server.
- *It starts without one that fails.* The engine leaves out what does not work (`ActonAIBuilder::start_without_what_failed`) and says so as it starts. `missing::Missing` keeps that as data, for the servers and for the paths of skills. The reason is the engine's, which names an address by its host alone, with every key the engine knows taken out. `Tools::On` carries it, and the header and the settings page say what is missing.
- *It shows no key.* A server's arguments, its environment and all of its address but the host stay out of the list, since a setup may have a key in any of them.

Which web pages a turn drew on is worked out once, from its calls, when the turn ends (`chat::tools::sources`). The reading of the calls and the list are the engine's (`acton_ai::session::note::TurnSources`). The list is part of the answer's row and of the note saved with the turn, because a saved chat keeps only the start of a long page and the rest is what says how far it was read. A turn saved before there was a list gets one from its calls, if all of them were kept whole, and none otherwise.

**Skills are the engine's too.** The engine reads the files a setup names as it starts, and gives the model a tool that lists them and one that returns the text of a skill. The app does three things around that. `skills::looked_for_in` puts the tools' folder in front of a path written without one, because the command looks in the folder it was started in. `skills::read` lists what the engine read, `Tools::On` carries the list to the front end, and "names no place" stays apart from "nothing found there". And the model is told in a sentence when to look (`skills::told`), only where there are skills. `engine::configured` takes the section out where the model has no tools.

Whether a call is asked about is the engine's own rule (`needs_approval`), which asks for every tool of a server. `tests/mcp_servers.rs` checks it with a small server that notes each call it gets in a file.

**Whose setup counts.** Only a file in the person's own configuration folder is read: the app's, then the `acton-ai` command's. The command also reads `acton-ai.toml` in the folder it is started in, and the app does not. Such a file comes with the folder, and a setup can name the server the conversation is sent to, switch the sandbox off and list tools that run unasked. A cloned repository could otherwise have a command run on the first message with no click. `setup::candidates` marks that file `Origin::Folder`, `setup::first_existing` passes it over, and the window names it as left unread: in the row under the input box, or on the "no model is set up" screen with how to adopt it.

**What the person's setup decides.** `[cli] approval = "deny"` refuses every call that can change something, and the header says "refuses changes". A `[tool_policy]` with an `allow` list is the person's standing yes in writing: the engine's own rules refuse the rest, its desk lets the listed ones run and nobody is asked. The header then says "runs the tools your setup lists without asking". A "deny" that the person sets while the chat is open comes before the list, as it does in the command. A chat that began with "deny" goes over to the list once the person sets "ask", again as in the command, and the header says so (`Start::by_list`). The engine's checks for a saved sign-in allow for that from the start: where the setup lists tools, a folder around a sign-in has none, also while changes are refused. Everything else asks, including "auto": the app may be stricter than the file, never looser. The file's sandbox and tool rules are passed to the engine as they are.

**Who owns the rule.** The engine's approval desk does, and the settings page can change it while the engine runs. The engine is told the rule as its one setting `cli.approval` (`setup::with_approval`): the window's own rule (`trust::Changes::mode`), never the file's word, so a file that says "auto" is handed on as "ask". The rest of `[cli]` stays out. The engine's keeper lists the setting, takes a change to it, tells the desk and announces the change as `ConfigChanged`. The session keeps a copy only to say in the window what holds (`chat::state`, `changes`). It reads the announced value with `trust::Changes::ruled`: "deny" refuses and every other value asks, which is what the desk does under `never_unasked` with an "auto" that reaches the engine by another road. A session that is started again goes on with the rule its last incarnation published and then asks the keeper what it holds. A question that is on screen when "deny" arrives stays for the person, who can see it. A changed rule ends every "always" given before.

**What the person is shown.** The engine's `approval::call_parts` turns a call's arguments into what the card draws. Every argument is there by name. An edit is the lines that go and come. A write is every line it writes, marked as replacing the whole file, because the lines alone would read as an addition. What is long keeps its start and its end with a count between, and "Show all" draws it whole (`Extent::Whole`). Past 200,000 bytes a call cannot be drawn whole, and `chat::gate` refuses it without asking (`approval::too_long_to_ask`): what cannot be read in full cannot be allowed. Should such a question reach the card all the same, the two allowing buttons are off.

**How a question travels.**

```mermaid
sequenceDiagram
    actor Person
    participant W as ChatWindow
    participant S as session
    participant D as approval desk
    participant E as acton-ai engine

    E->>D: may write_file run?
    Note over D: the rules want a yes
    D->>S: Question (with a ticket and a leash)
    Note over S: apply(Asked)<br/>keeps the way back under a new approval id
    S-->>W: ChatView (the call, waiting on you)
    Person->>W: Allow once
    W->>S: Intent::Answer (approval id, yes)
    Note over S: apply(Answered)<br/>effect: Decide
    S-->>D: Answered (the ticket, yes)
    D-->>E: approve
    E-->>S: LLMStreamToolResult (broker)
    S-->>W: ChatView (the call with its result)
```

The desk is the engine's actor. It names its questions with a ticket and sends each to whoever staffs it, one at a time. The session staffs it from its `after_start`, so an incarnation that replaces another takes its place. The handler of a `Question` does not answer. It keeps an `OpenCall` (`chat::questions`: the ticket and `ctx.reply_envelope()`) in a map under an approval id of its own (made with `mti`), records the question in the state machine and returns. The `Answered` goes through that envelope later, when the person's `Intent::Answer` names the id. The words of a no go with it. The desk takes the setup's keys out of them before the model or a record sees them, and the session takes out the tokens of a sign-in first, which the desk does not know.

Every question comes with a leash, a watch channel that closes when the engine gives the call up, as it does with a turn that is stopped. A task on the session's own tracker waits for that and tells the session with `LetGo`, which takes the question down. The desk drops it by itself and goes on to its next one. The task ends with the question. `before_stop` ends those that are left, because a session that stops waits for what its tracker holds.

The desk also announces how it settled each call, as `CallAnswered` on the broker, before the call runs. The session reads from it what it was not asked about: a call that an earlier "always" let run says so, and so does one that nobody was there to answer for.

**No answer means no.** Each of these refuses the call, and `tests/tool_approval.rs` checks each against the real engine:

- `Esc` or Stop while a question waits. The engine gives the call up with its turn, and the window shows it as not answered. Nothing is said to the desk in the person's name.
- The session ends or is started again. Its turn is hung up with it. A question the desk still has open goes to the next session, which has no turn to ask it in and says no.
- The window closes. Shutdown stops the session.
- A question arrives with no turn running, or while one is stopping.
- Nobody can be asked: the desk refuses a change while nobody staffs it.

**An answer names its question.** The window sends back the approval id it was shown. An id the session does not know (a click that arrived after the question was gone) changes nothing, so a late yes can never approve the next call. Several calls can wait at once. The desk asks about one at a time, so the others show as running until it is their turn.

**"Always allow this tool"** is kept by the desk, which does not ask about that tool again in this chat. It lasts as long as the engine does, and a changed rule ends it. The session keeps the list too (`always`), for a chat that goes on in another engine after going back: there the first question about such a tool is answered with "always" at once, unseen. It is not written anywhere. A tool the person is asked about every time has none: see "What the model can read".

**A person's no** is a decision of its own, `ApprovalDecision::Declined`, with their words or without. The engine words what the model reads (`acton_ai::approval::refusal`) and keeps the memory of it. After a plain no its turn refuses the very same call again without the hook being called, so the person is not asked twice. After a no with words the same call may come up again, because the model may have done as it was told. The memory ends with the person's next message. A finished call says why it was refused as data (`acton_ai::policy::Refused`), and the state machine goes by that: `Consent::Declined` with the words, or `Consent::DeclinedAlready` for a call the engine refused unasked. It infers nothing from the text the model was given. The note keeps the reason with the call, so a chat that is opened again says it in the same words. `tests/declined_again.rs` checks both through the real engine.

The words are typed in a field on the question's own card (`ui::reason`), one field per approval id, which the window owns. A field whose question goes away is put away with it, and its words go to the message box if that is empty. The window never shortens the words: over the engine's limit the button is off and the card says by how much.

**The refusals nobody gave** are worded by the engine (`acton_ai::approval::refusal`): the tool did not run, and why. They never claim the person said something they did not.

One limit of the tests: the engine's process sandbox starts the app's own binary again as the sandboxed child, which a test binary cannot stand in for. The approval tests therefore run with the sandbox off, and the sandbox is tried by hand with the real app.

### A model's proposal to change a setting

A model with tools has the engine's settings tool (`acton_ai::config::tool`). Reading is all it can do by itself. A proposal goes to the person, and the parts are divided like this:

- **The engine holds the rules.** Its proposals actor decides whether a setting may be proposed, whether the value fits, whether it is in force already and whether the person said no to it before. The app lets it take proposals for the effort and the temperature (`engine::settings_tool`). The provider is left out: which one answers decides where the chat is sent, and the window asks about that itself.
- **The session holds the question**, in `ChatState` beside the questions about tool calls and by the same rules: an answer names its proposal, none is taken before the question has been up for a moment, stopping the turn takes it back, and a proposal with no turn running is never shown. `chat::proposal` has the question and the answers and says nothing of how they look, so another front end can put them its own way.
- **Who makes the change is whoever holds the value.** The chat holds the effort, so a yes becomes the chat's own pick and the session answers that it is done. The provider holds the temperature, so the session passes on how long to keep it and the engine makes the change, writes the file if asked, and tells the model what came of it.
- **How long a yes lasts is said as it is.** Nothing saves these values with the chat yet. A temperature kept for now is the engine's "for this run", and the shell starts another engine for each chat that is opened, new or saved, and for a model the engine was not started with. An effort goes along to the engine that carries the same chat on, and is not there when the chat is opened again. So the button says "Use for now" and the line under it says when that ends.
- **The engine is told what the chat holds before anything it could compare with it.** `advance` puts a changed `ConversationOn` in front of the other things it hands on, so the engine never judges a proposal by an effort the chat has left. `PersonSpoke` follows each message the person sends, which is what lets a declined value be proposed again.

**Why there is an asker.** The engine takes one address for as long as it runs, and wants it before the conversation is built. A session's address changes when its supervisor starts it again, and there is no session yet. The asker lasts, holds no question and hands on in order. It hands on with `try_send`, so a session that is gone or whose mailbox is full is told apart from one that took the message, and then the engine hears `Withdrawn` and the model does not wait. The engine asks every few seconds whether a question is still open. The session answers that, not the asker: one that was started again does not know the question and says so.

**No answer changes nothing.** `tests/settings_proposals.rs` checks a yes, a no, a stop, closing the app and a session that was started again against the real engine, by what the next request carries and what the setup file says.

**The model's words stay apart.** The question on the card is the window's own and is made from the setting and the two values (`ui::proposal::question`). The reason the model gave stands under a label that says whose words they are. The engine's `config::tool::proposal_parts` shortens a long one, and "Show all" draws it whole.

A setup that lists the tools that may run is left as it is. The engine does not offer the settings tool to a model whose setup lists others and not this one.

### The person's own instructions

`default_system_prompt` of the setup file takes the place of the app's opening words, and what is true of the window whatever anybody writes stays after it (`engine::system_prompt`): how answers are shown, the tools' folder, the skills. It comes from a file of the person's own, since a setup file that came with the folder is not read, so nobody is asked. A project's `AGENTS.md` and the facts stand after it.

### A project's AGENTS.md

Such a file comes with the folder, and its text goes in front of every question, so the person is asked before it counts. The engine's library does the work: one actor for each chat finds and reads the files and says what is in force (`acton_ai::instructions::InstructionFiles`), and another keeps what the person answered (`acton_ai::agreements`, an actor, on the file that is there for every front end of the engine, `agreements::shared_file`). Which file a run uses is one pure function, `library::place::answers`: a trial, a stand-in and a scripted run never touch the person's. The app decides whether a chat uses such files at all (`instructions::Wanted`), starts the actor under `workspace`, and gives a window two ends outside the actors: a feed of the engine's `InstructionsView`, and a queue whose carrier sends the engine's messages. The words and the card are in `ui::guidance`.

- *A question waits for a look that is at least as new as itself.* The turn's task asks `InForceNow` before it sends. The actor numbers its looks at the files, starts one for the question and replies when that look or a later one is back, so a file that changed a second ago is not used as it was. A look never starts while an answer is being kept: it follows the answer. When the actor does not reply in time, the question goes without any file.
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
- *What changed elsewhere is asked for by the turn's task*, just before the question goes out, and never by a handler. It is put into the conversation as a note of its own, and `NewsTold` then says so to the engine, which gives the same news again until it hears that. So the question waits for it a few seconds and no longer, and news that comes too late comes with the next one. Another try at a question asks for none: the note would stand behind the question it was meant for. A stop does not wait for the answer.
- *A question about a fact has the fact in it.* The engine's desk looks the fact up before it asks about a correction, and shows it among the call's arguments (`Approvals::show_facts_of`). `memory::lifted_fact` takes it out of them again, because the card has a place of its own for it. So the card holds the text as it is now. When the fact is gone, or was changed since the model read it, nobody is asked and the model is told why.
- *The file is out of the file tools' reach*, in every chat, also in one that uses no facts: a fact counts in the chats that come later, and only the memory tools show the person what it will say. The one exception is a chat whose tools work inside the folder of the facts, since closing it would leave them nothing.
- *A person goes through the facts by way of an actor of their own.* `memory::desk` owns a `FactsState`, which is pure (`memory::facts`), publishes a `FactsView` and takes `Intent`s, so another front end needs only `Engine::facts`. Its handlers start tracked tasks and never wait. The engine's `FactWatch` tells it what changed elsewhere, and runs only while somebody looks.
- *The desk uses the chat's store, or opens one of its own at the first look.* A chat with memory turned off can still show the facts, and a chat nobody looks in opens nothing. A store it opened stops with it.
- *A person's correction names the revision they saw.* The store refuses it when the fact has moved on, and the desk shows the fact as it is now. A change that was sent is seen through when the engine stops, since the person asked for it.
- `tests/project_memory.rs` has all of it with the real engine, on facts of its own.

### Files and pictures in a message

The engine's `ProjectFiles` does the work (`acton_ai::mention`). It looks through the folder beside its mailbox, says what fits the letters behind an `@`, and reads the pictures a text names. It reaches what the model's file tools reach and no more. A chat whose model has no tools has no such actor. `mention` starts it under `workspace` and gives a window two ends outside the actors: a queue of what its list is `Looking` for and a feed of the engine's `FilesFound`.

- *When a list is open and what a pick does is the engine's*, `acton_ai::mention::Picker`, a plain value the window keeps. The message box only says that something in it changed, so `ui::mentions::Files` tells what was typed from what was put there or pasted, which opens no list. A pick that is faster than the files waits for them: then the file goes in, or, where none fits, Enter sends the message.
- *Pictures are read when the turn starts*, by the turn's task (`PrepareMessage`), and not when a file is picked. So a message that waited in line sends the picture as it is then. When the reading fails or takes too long, the text goes alone and the person is told.
- *What went along is data.* `Attached` has how many pictures went and which stayed behind and why, `Event::Attached` puts it on the question's row, and `ui::mentions` has the words.
- *A refused picture does not end the chat.* The engine leaves out what the model's service refuses and asks again (`TurnOptions::leave_out_refused_images`). What it left out is data too: `Unseen` has the names and the counts, it goes with `Outcome::Answered` to the answer's row, and `ui::mentions` has the words. It is told once. It is not saved, so a chat that is opened again does not repeat it.
- *Another try sends the same message.* The question that stands in the history is taken as it is, with its pictures, and no file is read again. The engine compares whole messages to see that it is the same question.
- *A saved chat holds the pictures*, since they are part of the message. Which ones were left out is not saved, so a chat that is opened again says only how many went.
- `tests/files_and_pictures.rs` follows a picture through the real engine: found, sent, sent again after a failure, saved and opened again.

## Calling the person back

Someone who starts something long looks at another window meanwhile. When they are told something is decided in the engine's library, by the same rules as in the `acton-ai` command: `acton_ai::attention::Attention` is an actor that hears what happened (`Happening`: work began or ended, a question was asked or answered, where the person is) and broadcasts how the chat stands (`StandingChanged`) and that there is something to tell (`Notice`). It has the timers. The app has one chat for each engine, so nothing names a conversation.

- **`calling::Caller` stands between the chat and that actor.** The session and the actor that keeps the project's files publish what they show anyway. A task the caller tracks waits on those channels, and on one that says whether the person is at the window. It sends the caller a look at how things stand (`Scene`: the work that goes on, the questions that wait, the person), and only when that has changed, so pieces of an answer cost no message. The caller compares it with the last one (`Seen::turn_to`, a pure function) and says what happened in between. So neither the session nor the files know that anybody is called.
- **A question is one of three kinds**: whether a call may run, whether a setting may change as the model proposes, and whether a project's file may be used. The library knows each by a number the caller gives it.
- **A caller that is started again has seen nothing.** It has the library forget the chat (`Forget`) and says how things stand as from the start. A question that waits can then be told a second time, which is better than not at all.
- **A front end has a `calling::Bridge`**: `Here`, to say where the person is, and a `Feed` of `Calls`, the latest value of how the chat stands and what was last to be told. Each call has a number, so one that is read twice is told once. Neither has a word in it for the person, nor anything a person, a model or a tool wrote.
- **How it looks is the window's.** `ui::calling` has the words of a notification, the marks of the title and the line in the card. The person is there while the window is active (`observe_window_activation`). `cx.show_system_notification` posts the notification and one handler for the whole app brings the window forward when it is clicked. On Linux GPUI cannot take a notification back.
- **`[cli] notify = false`** keeps `Notice`s from being published. The engine is given that key and lists it among its settings, and `setup::calls_back` reads it.

`tests/calling_back.rs` asks the scripted model for a change while nobody is there and reads both from the bridge.

## Choosing a folder

The folder is fixed when an engine starts. Picking one in the window therefore stops the engine and starts another: `engine::reopen` takes the first engine's shutdown, waits for it on the workers and then begins as `engine::begin` does. `Shell` shows "Loading the model" in between, and the new chat starts empty. Nothing is carried over, because nothing is saved yet.

## Changing the model and the effort

One engine holds every model it can: each provider of the setup, and one provider for each model of the person's plan, named `chatgpt plan: <slug>` (`models::plan_provider`). The plan's models are registered when somebody is signed in on a plan, their models had been listed by the time the engine started, and no spend cap keeps them out (`setup::cap_keeps_plan_out`).

```mermaid
flowchart LR
    W["ChatWindow<br/>list of models"] -- "Intent::AnswerWith / Reason" --> S["session<br/>owns ChatState"]
    S -- "set_provider / set_sampling<br/>(awaited in the handler)" --> C["Conversation<br/>(acton-ai)"]
    S -- "ChatView.answers" --> W
    W -- "Answering / Reasoning" --> SH["Shell"]
    W -- "EngineNeeded" --> SH
    SH -- "AccountIntent::Choose / Reason" --> A["account<br/>writes answering.json"]
    SH -- "reopen_carrying(Carried)" --> E["next engine"]
```

- **The session owns what answers.** `ChatState.answers` holds the provider, its model and the effort. `Event::Picked` and `Event::EffortPicked` change it and emit `Effect::AnswerWith` and `Effect::Reason` once. The window draws `ChatView.answers` and keeps no copy of its own to edit.
- **A pick is in the engine before the next question.** The session's `Intent` handler is `mutate_on` and returns a pending reply that awaits `Conversation::set_provider` and `set_sampling`. Both only put the change in the conversation's own queue, so nothing waits for a turn. Because the session takes its next message after that future, a question sent right behind a pick is queued behind it and is answered by what was picked. A turn that runs finishes where it started.
- **The list is a pure function.** `models::menu(running, account, answering, busy)` turns what the engine was started with (`models::Running`), the published sign-in and the provider that answers into lines: answers now, ready, needs a new engine, or blocked for a reason the window can say (sign in first, the cap and its file, a turn is running). `models::is_new_place` says whether handing a chat over sends it to a place it has not been sent to.
- **A model the engine lacks takes a new engine, and the chat goes with it.** The window emits `EngineNeeded`. `Shell` takes the chat from the engine between turns (`Shutdown::carried`: the engine's history and the rows as they were drawn), stops the engine and starts the next with `engine::reopen_carrying`. The new conversation is built with `restore`, and the new session starts from the carried rows, receipts and all. `Shell` keeps the carried chat until an engine has started, so a start that fails does not lose it: the window that explains the problem says the chat is kept, and the model picked there goes on with it.
- **A pick made while an answer arrives is kept by the window.** An engine cannot be replaced under a running turn, so the window holds the provider's name (`queued`), the line says "takes over after this answer", and the first published view without a running turn hands the chat over. `Menu::after_waiting` decides that, as a pure function: the line to take over through, or why not (`Missed`), which the window says in a line instead of dropping the pick. The person can take the pick back while it waits. It is the one piece of the pick that lives in the window, because it is about what the person sees and asked for, and the session does not start engines.
- **Each receipt names its model.** `ChatState` notes the model when a turn starts, so a pick made during the turn does not change what its receipt says.
- **Tokens against a cap are the engine's count.** A setup can cap a provider in tokens, and everything that uses the ChatGPT sign-in together. The engine's accountant counts and refuses. The app keeps no count: `caps::Books` asks the engine where each capped provider stands (`ActonAI::usage`), once when the engine starts and once after each turn, whichever way the turn ended. The turn's task asks, behind a `FlushBroadcasts` to the broker, because a provider reports what a request used through the broker before the request's answer is handed back. The task puts the standing of the provider that answered into the outcome (`Outcome::against`), so the receipt that is drawn and the one that is saved say the same, and sends every standing with `TurnFinished`. The session applies it as `Event::Counted` and publishes it in `ChatView.caps`, which the window lays over the list of models (`Menu::held_to`). Every engine that keeps a count has `Books`, with or without a cap, because the same answer says what was spent. A turn that was stopped may still be settling in the engine when the task asks, so its tokens can show one turn late. A provider that reported no usage is counted by the engine's estimate, and the app says so: `caps::counted` marks the standing (`TokenCap.estimated`) when the engine counted one of the provider's requests that way, or was handed an estimate for it by an earlier engine, and `format::token_cap` then says "about".
- **The count goes on from one engine to the next.** See "The count from one engine to the next" below.
- **Which cap holds a model is the engine's to say.** A model picked from the plan's list is a provider of its own (`chatgpt plan: <slug>`). A cap on one provider holds that provider, and `[budget] chatgpt_tokens` holds every provider that uses the sign-in, the listed models among them. `caps::Books` names the providers on the sign-in (`ActonAI::uses_chatgpt_plan`) and `caps::counted` asks the engine's account which cap each reaches first (`UsageSnapshot::plan_use`), so `caps::Caps` has each cap by itself for the settings page and the one that counts for each line of the list. A count that is of the whole sign-in is marked (`TokenCap::whole_sign_in`), and the list and the receipts say so. The app keeps no rule of its own on tokens. A cap on a provider counts its further models too, and one of them can have a cap of its own: `caps::nearest` picks the one with the least left, in tokens and in dollars, by the engine's account of which provider each belongs to (`BudgetStatus::services`). Where a cap is on one ChatGPT provider alone, `Menu::capped_alone` has the list say that the other models of the plan are free of it.
- **A cap in dollars can keep the plan out.** The plan has no prices, and the engine starts such a provider under a cap in dollars only where the setup allows requests without a price or caps the sign-in in tokens. `setup::plan_kept_out` is that condition, read before a start. The lines stay in the list, blocked, with the file, the reason and the ways out. A cap can also be set while the engine runs: `Menu::held_to` blocks by the caps the engine counts against now, and `Running::with_the_sign_in` takes a block of the start away once the setup itself has the cap on the sign-in, which the next engine will read. One that was set for this run only takes nothing away, because the next engine would not have it.
- **A cap on the sign-in waits where nothing uses it.** The plan's models come with the sign-in and not with the file, so a chat can start with nothing that uses it. The engine starts all the same and keeps the cap, and `caps::Caps::waits` has the settings page say beside it that there is nothing to count yet.
- **Remembering is the account actor's.** `Shell` forwards a pick as `AccountIntent::Choose` or `AccountIntent::Reason`, and the account actor writes `answering.json`. It also keeps `Start.source` in step, so an engine started later in this run, for a new folder for example, answers with the same model and effort.

**The facts about a model are the engine's.** Where a provider's requests go and which efforts they can carry come from the engine's own list of its providers, `ActonAI::providers()`: when an engine has started, `models::as_running` gives every model it has the engine's word. A model can be listed before any engine has it, such as one of the plan's right after a sign-in, and then `models::of_setup` and `of_plan` ask the functions the engine fills that list with (`ProviderLocation::of`, `reasoning_efforts()` of the provider's setup). The further models of a provider (`[providers.NAME.models.MODEL]`) come from the engine alone: `as_running` puts each after its main model, by `ProviderInfo::service`, and the app never cuts a name at its slash. Before a start, `setup::further_models` only names them, so that one can be remembered as the pick. The app reads no address itself. It keeps two things of its own: a machine on the same network is named by its address and never called this machine, and the built-in model, whose client the engine cannot speak for, sends nothing anywhere. Which effort levels a model takes is the engine's to say too: the levels of its own where they are known, every level where only the server can tell, and none for a model without the setting. `models::levels` offers those, and the level that is picked, which stays picked when the next model lacks it. Then `Offer::lacks` is true, which asks the engine's own check (`acton_ai::providers::check_effort`), and the picker and the row under the message box say so before anything is sent. The engine refuses such a request itself.

### Every model a provider has

A provider's service has more models than a setup names. The engine asks the service for its list (`ListProviderModels`), and takes one more model in while it runs (`AddModel`). The `catalog` actor stands between those and a window.

- **The catalog knows no window.** `catalog::state::CatalogState` is a pure function of what happened: `apply(Event) -> Vec<Effect>`, with tests that need no actor. It publishes one value, `Catalog`: each service with its models, its age and its reason for having none, the model that is joining, what came of the last pick, and which models that joined are written down. Which list is open, and what is typed to find a model, is the window's (`ui::more`).
- **Services are asked when the list is opened,** never at the start. A chat that never changes its model sends no such request. The engine keeps a list for a while itself, so opening it often does not ask the service each time.
- **A name can be typed that is on no list.** Some services give no list, and some serve more than they list. `Catalog::typed` says what a name stands for: a model the engine has, which is picked like any other, one on the list, or another, which goes to `AddModel` as it was typed. Whether there is such a model is the engine's and the service's to say. `ModelAdded` tells whether the service lists it (`Joined::listed`), and the window warns when it does not. The provider's own model comes back under the provider's name, and is never written as a further one. Typing or pasting picks nothing: that takes a press or Enter, and Enter does nothing on what may be the beginning of a listed name.
- **One model joins at a time,** and a pick is answered under the number the window asked with. The window then picks the model as it picks any other, so the question about a chat that leaves this machine still comes first. A pick of another model meanwhile leaves the chat where the person put it, and the model still joins.
- **The list of what runs is read, not kept.** `roster::Roster` asks the engine for its providers and lays them out as the start did. The catalog reads it when the engine says `ProvidersChanged`, and once before it publishes that a model joined, so a window that is told finds the model there. The session reads it when it is told to answer with a name it does not know.
- **A model is written down when the chat goes to it,** not when it joins, and only to the app's own file. `ChangeSettings` with an empty table for the model goes to the engine's configuration keeper, as the settings page's changes do. A change the keeper holds for a confirmation is given back, because nobody was shown one: the model stays for as long as the engine runs, and the list says why. On the command's own file nothing is written either. There the app's own record of the last pick (`account::choice`) names the provider and the model, and the model joins again behind each engine.
- **A model joins again after the start, not in it.** `setup::joins_again` is the rule: only for the command's file, and only while that file has the provider and not the model. `Opened::joins_again` hands it to the window, which asks the catalog for it as for a pick by hand. So a start neither waits for the model nor fails because of it. Meanwhile the session is paused, and nothing goes to the setup's own model that was meant for the other. `catalog::again::Again` is how that stands, a value with tests of its own: joining, not there and the setup's model answers, or not there and the person is asked, because the setup's model runs somewhere the chat has not been let through for. Where that is goes from window to window with the chat (`Brought::at`). A model that does not join stays on record until the person picks another.
- **Tasks and the end.** A task that waits for a service is dropped when the actor stops. The one that has a model written down is not: the person has used the model, and the keeper answers in a moment.
- `tests/provider_models.rs` goes the whole way with a server of its own: the list, a model that joins, the answer from it, the file, and the next start. It also checks that the command's own file is never written.

## The count from one engine to the next

A cap is on a provider, and the app starts an engine for each new chat, each other folder and each model the running engine lacks. An engine counts from what it is started with. So the count is handed on, with the engine's own means: `UsageSnapshot::to_carry` gives tokens by provider, and `ActonAIBuilder::spend_carried` starts the next engine's caps from them, priced at that engine's rates.

- **One actor owns the count for the run.** `spent::Tally` holds a `SpendCarried` and has two messages. `Used` adds what an engine used itself (`spent::own`, the engine's hand-over without what the engine was started with), and `SoFar` is answered with what is held. Both handlers are ordered, so an engine that asks hears of everything an engine that stopped before it has told. The actor lives on a runtime of its own from the start of the app to its end, as the account actor and the library do, and `spent::Keeper` is the engines' way to it.
- **Why an actor and not a value passed along.** The count has to outlive both engines and every start that fails in between. A start can be refused before any engine exists, or fail while it starts, and the next one is started from the window that explains the problem. Passed along by value, the count would have to come back out of each of those. Kept by an actor, a failed start changes nothing: the next engine asks and is told the same.
- **The engine asks when it starts and tells when it stops.** `Engine::launch` asks the keeper before it builds the engine (`engine::starts_with`), from the task that starts it and never from a handler. `Engine::shutdown` tells the keeper after the app's own actors have stopped and before the engine is. `engine::reopen` starts the next engine only when the stop has ended, so the question comes after the answer it needs. Each engine is told about once, and what it tells is its own use only, so nothing is added twice.
- **The count is read when no request is open.** A request the person stopped is closed by its provider a moment after the turn is, and the provider reports what it used as it closes it. The engine knows which of its turns and requests are open, so the app leaves the wait to it: `Engine::shutdown` stops the app's own actors and then calls `ActonAI::shutdown_with_usage`, which waits until every turn and request has ended, streamed or not, reads the count and stops the engine. The wait has a deadline of a second: past it the count is read as it stands and a warning is logged. The window lets nobody start another engine while a turn runs, so this covers only the turn that was just stopped.
- **A stop that fails still hands a count on.** The engine reads its count before it stops and hands it back with how the stop went (`FinalUsage`: the usage, whether every request had ended, and the stop's own result). So the count is handed on whether or not the stop was clean, and the error of a stop that failed is still returned.
- **A ledger file wins.** A setup that names a ledger keeps its count in that file, across chats and restarts. An engine of such a setup is not given the run's count: it would leave it out, and say so in the log at every start. It still tells the keeper what it used, so a setup that stops naming the file goes on from the whole count.
- **The count ends with the app.** It is held in memory. `SpendCarried` could be written to a file, and is not: that is what a ledger is for.

`tests/carried_count.rs` starts real engines one after another the way the window does, on a model server of the test's own: a cap that is reached in the fourth chat and refuses there with nothing sent, a start that fails in between, an estimate that stays one, an answer that was stopped and is counted once, an engine that stops while a request is announced as open and waits for it as long as the deadline, and a setup with a ledger.

`tests/cost_shown.rs` does the same for dollars, with prices in the setup file: each receipt has its answer's own cost, the run's figure goes on into the next chat, a spend cap's standing is on each receipt until the cap refuses, a model on this machine shows no dollars and leaves the run's figure standing, and a run that only such a model answered never shows a zero.

## The settings

The engine has a configuration keeper: the actor that holds what the setup said, with every credential taken out, makes each change to it and announces the change. The app keeps no list of settings of its own. It asks the keeper and draws the answer.

- **One actor owns what is shown.** `settings::actor::Settings` is a supervised child of the workspace, started with every engine, beside the session. Its state, `settings::state::SettingsState`, is a pure function of what the keeper says: `apply(Event) -> Vec<Effect>`, with tests that need no actor.
- **It asks by message and never waits.** `ListSettings` goes to the keeper in an envelope that names the settings actor as the place the answer comes back to (`create_envelope(Some(keeper.reply_address()))`), and the keeper's `SettingsList` is handled as a message like any other. No handler asks.
- **The list is the engine's, word for word.** Each `SettingEntry` gives the setting's name, its heading, a sentence about it, the value as a list shows it, where the value came from and what the next start will have. `settings::actor::entry` copies those into `settings::state::Entry` and adds nothing. The value is also kept as a setup file writes it, because that is how the keeper announces a change, and the record says what a change replaced. `settings::state::grouped` puts the settings under their headings in the order the engine first names each. The app names no setting and no heading itself, so a setting the engine adds shows up without a change here.
- **Where the window does not go by a setting, the page says so.** `settings::here` is a pure function of a setting, what answers the chat and the tools the model has. It gives a sentence for the few lines the window has its own rule for: the provider and the effort picked under the message box, what happens to a change (`trust::Changes`, as the session holds it now: it refuses for "deny" and asks for anything else, "auto" included), and the sandbox the tools really have (`trust::Confinement`). The settings of the `acton-ai` command are not given to the engine, but for the three that are about chats of any kind (`setup::chat_only`), so the engine lists its defaults for them, and each such line says the window does not use it. `tests/settings.rs` checks that with a file that sets them.
- **One thing the engine says is left out.** The keeper compares what it holds with its file and says what the next start will have. For a key the app never hands the engine that is false at every start. `setup::handed_on` says for which keys the engine is given what the file says, a test ties it to what `chat_only` keeps, and `settings::actor::entry` drops the next-start value of every other key. The rule about changes is given to the engine as the window's own rule and not as the file's word, so its next start is read the window's way (`settings::actor::entries`): a file that says `approval = "auto"` would otherwise read "at the next start: changes without asking".
- **It hears of every change through the broker.** The keeper broadcasts `ConfigChanged` whoever asked for the change: the person, the model through a tool, or a program. The actor subscribes in `after_start`, before it asks for the list, so no change falls between the two. Each change is recorded with what the key held before, how long the change is kept and who asked, and then the keeper is asked for its list again: a change can take a whole table out, and only the keeper knows what is left.
- **An edit to the app's own file is news from the keeper.** The keeper looks at the file it was given and takes what loosens nothing and what a running engine can follow. That comes as `ConfigChanged` by `Caller::File` and is recorded like any change. After it comes `ConfigReloaded` with what waits for the next start and what was held back, or `ConfigFileInvalid` with why the file is of no use. The actor turns either into `Event::FileRead`, leaves out the keys that make no difference to the app (`setup::counts_here`), and asks for the list again, since what the next start will have may be another value now. `SettingsView.file_news` keeps the last such edit until one counts whole. An edit that takes the last one back is not announced by the keeper, so the page speaks of the edit in the past tense. The effort a setup gives a model is shown from the keeper's list (`SettingsView::effort_of`) and not from what the file said at the start, since the engine follows it.
- **The revision orders the two.** A change and a list can arrive either way round. A change that follows the list in hand is recorded with what the setting held, and the value is kept for the change that may come right behind it. One that does not follow it, or names a key the keeper does not list, is recorded without a guess. Either way the keeper is asked for its list again: only the keeper knows how the setting reads now and where its value comes from. A list older than what is held is let go.
- **The record is the run's.** An actor that is started again asks for the list afresh and goes on with the record its last incarnation published, the way the session goes on with what it published. The record keeps the newest 200 changes.
- **The window reads the latest value.** The actor publishes a `SettingsView` on a watch channel, and `Engine::settings` hands out a reader. `ui::settings` draws it in the place of the chat and keeps no state. The pane has a focus handle of its own, so `Esc` goes on working while the message box is away. A question that waits for the person is answered in the transcript, which the pane covers: while the running turn's step is `Asking` (`ui::turns::Turn::asks`), the pane has a box above its scrolling part that says so, and all of the box leads back to the chat.
- **A change is asked of the keeper by a task of the actor's own.** The page sends `settings::Intent::Change` with the key, what the person typed and how long to keep it. The state judges what it can without the keeper: that the page has a control for the setting, that what was typed is a number, that it is inside the range the engine's list gives, and that there is a file to save to. The page holds a number to that range itself, whatever the keeper would take. Then the state numbers the change, and the actor starts a tracked task (`actor.handle().tracker().spawn`) that asks the keeper as `Caller::Person` with a deadline of five seconds (`ask_with_timeout`) and sends what came of it back to the actor as a message with that number. No handler waits. An answer is taken only for the change whose number it carries, so a late one is never taken for the next change's. The actor changes nothing in the list by itself: the keeper announces the change and lists the setting anew. One change waits at a time, so the line under a setting is about one change.
- **A keeper that says nothing does not leave the page waiting.** When the deadline passes, or the keeper has stopped, the task reports that no answer came, and the page says that it is not known whether the change was made and to look at the value above. It then takes another change. An actor that is started again reads a change its last incarnation was still waiting on the same way: the answer went to an actor that is gone.
- **A change the keeper holds waits for what the person types.** The keeper holds a change that loosens something, such as a cap that is raised, and answers `SettingsOutcome::Held` with a ticket, a word and a sentence for each thing the change loosens. The state keeps them as `Standing::Held` and the page shows them with a field (`ui::settings::word_box`). `Intent::Confirm` carries what the person typed, and a second tracked task asks the keeper `ConfirmChange` with exactly that (`settings::actor::confirm`). The keeper compares it. The app never fills the field, trims what was typed or compares it, so there is one door and the keeper is at it. A word the keeper refuses spends the change, and the page says that it has to be asked for again.
- **The word is for the person's eyes.** The word and the sentences travel in `settings::ForEyes`, whose `Debug` prints nothing of what it holds, and so does what the person typed. They are in the settings view while the change waits and in nothing else: no conversation, no saved turn, no record of changes, no log line. A model that could read the word could ask for it to be sent.
- **A held change that nobody will answer is given back.** The actor sends the keeper `WithdrawChange` when the person leaves the change, asks for another one, or closes the page (`Intent::Leave`). An actor that is started again gives back the change its last incarnation published as held, before it asks for the list, and the page says so: the word on the page belonged to an actor that is gone. A window that closes stops the engine and its keeper with it.
- **A held answer that comes too late is given back as well.** The task tells the actor at five seconds that no answer came, and goes on listening for thirty (`settings::actor::heard`). All it does with a late answer is to give back a change the keeper turns out to hold, since the page has moved on and shows no word for it. It stops listening when the actor stops (`before_stop` cancels a token the task holds), so a stop never waits on a silent keeper for longer than the page does. A held change that is answered to an actor already stopping is told and given back both, and giving back twice changes nothing. The task uses the runtime's own clock (`runtime::time::timeout`), because it runs on the actor runtime's threads.
- **A change is offered only where it is carried out.** The engine marks a setting `AtOnce` when a running program can take a change to it. For most settings it leaves the carrying out to whoever owns the value. `settings::here::offer` is a pure function of a setting and what answers the chat. `settings::here::offer` also takes the tools the model has. It offers a change for four things. One is a temperature of any provider the setup has, which the provider follows by itself. Another is what a provider's tokens cost, which the engine's accountant follows. The next is a cap, in tokens on a provider or in dollars on the whole run, a first one as well as a change to the one there is. The accountant follows it itself (`ActonAI::caps_follow_configuration`, and the list then marks the cap `AtOnce`), counts what was used before it, and refuses one in dollars that it has no prices for. The last is the rule about calls that can change something, which the session carries out, offered wherever the model has tools. Where the setup lists the tools that run, the rule goes between that list and refusing. Which model answers and how much it reasons are the pick under the message box, which the app remembers and starts every engine with, so the page changes neither and leads to the pick instead. A cap or a price is not taken away. A price is one value with two amounts (`settings::state::Price`), so both are changed together and go to the engine in its own form (`SettingKind::price`), which leaves the prices for cached input as they are. An amount in dollars is read by `settings::state::dollar_amount`, which takes a comma only where it sets thousands apart: `5,00` is five to one person and five hundred to another.
- **What opens on the page is brought into view.** `ui::reveal` scrolls the settings page when a field, the choices, the box for a word or the engine's answer appears under a setting, only as far as it takes to show all of it, and only once. From then on the page stays where the person scrolls it. How far is a pure function of where the page and the part are.
- **The rule about changes is a choice between two words.** The engine lists `cli.approval` as one of `ask`, `auto` and `deny`. `settings::here::taken_here` keeps the two the window has a rule for, so the page has no button for `auto` and the state refuses the word without asking the keeper. `deny` is stricter and is made at once. `ask` after `deny` loosens, so the keeper holds it for the person's typed word like a raised cap. What the next start has is read the window's way (`settings::here::next_rule`), and only where the keeper has the app's own file: a file that says "auto" asks at the next start as it does now, so no next start is named for it. `tests/settings_approval.rs` checks all of it against the real engine, with a model that asks to write a file in every turn: whether the file is there is the witness.
- **Nothing typed is nothing sent.** `Enter` in the field for a value can bring the word's field up under the same key press. The state sends the keeper nothing for an empty word, since the keeper would take it for a wrong one and drop the change. Whether anything was typed is all that is looked at.
- **Dollars are the engine's too.** The app holds no rate and multiplies nothing. What one answer cost is `ActonAI::pricing().cost_for` on the usage the engine reports for the turn (`caps::Books::cost`): the engine keeps its rates at hand and follows a change to them itself, so the turn's task calls it without asking an actor. When a rate changes, the engine counts the run again and broadcasts `LimitsChanged`. The session, which is subscribed to it, then reads which providers have no price (`caps::Prices`) and asks for the count again. What the run has spent is `UsageSnapshot::spend()`, read from the same answer as the caps (`caps::Counted::of`, `caps::spent`), so it costs no further question. The engine counts what earlier engines of the run handed on, with a cap and without one, and prices it at its own rates.
  - **No price is never zero.** `caps::cost_of` decides from the engine's price and from where the turn was sent (`note::Sent`): a price is taken at its word, a service by name without one is `NoPrice`, and a model on this machine, in the app or on a plan says nothing. A usage of all zeros means that the provider reported none, so a priced answer with one is `NotReported` and not the zero the engine makes of it. `caps::spent` gives no figure when tokens were counted and none of them has a price. `format::dollars` writes an amount below a hundredth of a cent as "under $0.0001".
  - **A figure that stays.** When the engine that runs has answered with a model without a price, `spend()` has nothing to give without a cap. The run's dollars are still in `counted_microusd`, so `caps::spent` shows them and marks the figure (`Dollars.partial`), and `format::spend_line` says that such a model adds nothing. That is expected for a local model or a plan and is not worded as something missing.
  - **Where each figure goes.** The receipt has the answer's own cost (`Receipt.bill`, saved with the turn in `note::Receipt.bill`, which a turn saved earlier reads as nothing and a bill that says nothing does not write). A run total goes on a receipt only against the setup's spend cap, where the words say that it is the cap's count (`Bill::of`, `format::spend_cap`). Without a cap the total is the window's: `ChatView.spend`, shown once under the models and on the spend cap's line of the settings page (`ui::settings::spent_lines`).
  - **Only the right prices.** Where the setup gives a provider a failover chain, `Books::cost` says nothing: a finished turn does not tell which provider of the chain answered. The run's figure is right there, because the engine prices each request at the rates of the provider that served it.
  - **The cap that refused.** The engine's error names the setting behind it, as one of the steps that may put a failure right (`Remedy::RaiseCap`). The window offers the change only where the settings page has it, and only opens the field: the person decides what the cap becomes.
  - **The other failures.** `turn::outcome_of` hands all the steps on (`ActonAIError::remedies`), and `ChatView.remedies` holds them, as the engine's data, until something else is started. `ui::remedy::fixes` picks the ones this window can take and names their buttons. A step taken elsewhere, such as adding credit with a provider, has no button, and none of the buttons sends the message again.
  - **Said once.** That a service has no price stands on the settings page for as long as it is so (`ChatView.unpriced`: the providers of `models::paid` that the engine's `is_priced` says no to), and in a chat on the first receipt it holds for. `ChatState::once` drops it from later receipts, also in a chat opened again, and the row that is saved is made the same way.
- **What the model was sent is read from the turn's own record.** `records::Recording` gives each turn a recorder of the engine's and a turn ID ("The records of the turns" below). When the turn is over its task ends the record and makes the engine's `ContextAt` of it. That goes to the session with `TurnFinished`, are applied as `Event::Sent` and are published in the same view as the turn's end, so the button under a turn never opens the figures of the turn before. `ChatView.context` holds the last turn only, and `Carried` takes them along to the next engine. `ui::sent` turns the figures into words with functions that know nothing of a window.
- **The count follows a changed cap.** The session hears `ConfigChanged`, and when a key under `budget` changed it starts a tracked task that asks the engine where the count stands (`caps::Books::count`, which asks the broker first so that the accountant has heard of the change) and sends the answer back as a message. So the count under the message box is against the cap the next request meets, and the settings page says on a cap's line when it is reached (`ui::settings::reached_line`): a cap lowered below what the run has used refuses the next message.
- **A changed temperature is the provider's to carry out.** Each provider in the engine follows a change to its own temperature. The session sends only the picked effort with a turn (`chat::session::sampling`) and never a temperature: a request's sampling wins over the provider's own, so one sent along would hide the next change.
- **A session that starts again asks what the keeper holds.** In `after_start` it subscribes and then sends the keeper `ListSettings`, with itself as the place the answer comes back to. So a session its supervisor starts again goes on by a rule for tool calls that was changed while the engine ran, and the page never shows a rule the chat does not follow. A list older than a change the session has heard of is let go by its revision. `tests/settings_change.rs` checks all of this by what the requests to a model carried.
- **Only the app's own file is named to the engine.** The keeper writes a saved change to the file it was told the configuration came from (`ActonAIBuilder::config_file`). `engine::written_by_the_keeper` names that file only when it is the app's own. An engine started from the `acton-ai` command's file has a keeper with no file, so nothing in the engine can write to it: a change to keep is refused, whoever asks. `tests/settings.rs` checks both.
- **What is listed is what the engine was given.** The app starts the engine with `setup::chat_only` of the file, and the models of a ChatGPT plan are added to the builder afterwards. Those models are not in the keeper's list, and the page says so. Of `[defaults]` the app hands on what a turn goes by (`setup::KEPT_DEFAULTS`): its limits, and whether the model is told the date. The rest of that section stays out, and so does all of `[cli]` but the keys about chats of any kind (`setup::KEPT_OF_THE_COMMAND`: `notify`, `record_chat` and `record_chat_max_mb`).

## The ChatGPT sign-in

A sign-in outlives every engine. Choosing another model, or another folder for the tools, stops one engine and starts the next, and the person must stay signed in across that. So the sign-in is not part of an engine: it has a runtime of its own for the life of the app, started in `main` beside the first engine and stopped after the window has closed.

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

**What the model can read.** Two kinds of folders are closed to the tools (`trust::Closed`), and they are closed differently because one way has a price. A sign-in's is closed to shell commands too (`SafeStart::sign_in`). Once such a folder exists, the sandbox can no longer let any tool create a file directly in a folder around it. The app's own folder, the answers and the facts are named as the app's own (`SafeStart::own_files`): the file tools refuse them by where a path leads, whether or not they exist yet, and nothing else is limited. A command the person allows can reach those from a folder around them or with the sandbox off, and the README says so. In a sign-in's folder or the app's own, or inside one, there are no tools. In the folder of the facts there are, because the memory tools change the same facts anyway: the engine leaves that one open and says so. A third kind is only held still: the file tools may read the person's setup files and not change them, the one this run was started from included (`SafeStart::settings_file`).

A tool reads files in its folder without a question, and the tokens of a sign-in are files. Three things keep a tool from them, and the app uses the engine's for the first two.

- *The engine keeps its tools out of the folder.* The engine's safe start closes every folder a sign-in is kept in, whatever model answers: the places it lists itself (`acton_ai::safe_defaults::sign_in_folders`: the app's, the app's for a stand-in, the `acton-ai` command's and the one `ACTON_AI_CHATGPT_DIR` puts in its place), and the folder this run's sign-in really uses, which `engine::open_signed` adds. The file tools then refuse the folder by where a path really leads, and the sandbox gives a command everything around it and not the folder itself.
- *Where the sandbox does not hold, the person reads every command.* The safe start counts on the window's question wherever the setup lists no tools. When a sign-in is inside the tools' folder and the engine cannot prove that its sandbox keeps a command out, it relies on the question and says so (`Safeguards::shell_each_time`). The session is then started with the shell among the tools it asks about every time, and its state takes no "always" for one of those: the question says so, the window draws no "Always allow this tool" under it, and an "always" that arrives anyway is a yes to that one call. What the engine said about it when it started (`Safeguards::notices`) stays under the header in its own words.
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
        S["session"]
        T["turn task<br/>tracked by the session"]
        TR["turn records<br/>acton-ai's actor"]
    end
    SH -- "LibraryIntent (queue)" --> L
    L -- "LibraryView (latest value)" --> SH
    ST -- supervises --> L
    S -. starts .-> T
    T -- "TurnEnded" --> L
    L -- "CreateSession, SaveSessionTurn, SetSessionTitle,<br/>DeleteSession, ListSessionSummaries" --> MS
    MS -. "the answers, as messages<br/>to the library's own mailbox" .-> L
    T -- "TurnBegan, TurnOver" --> TR
    MS -. "a session was deleted<br/>(broadcast)" .-> RR
    RR -. "RecordsRemoved<br/>(broadcast)" .-> L
```

The parts, all in `library`:

- `id::ChatId` names a chat. It is an identifier with the prefix `chat`, and it is the name of the chat's session in the store. A session whose name does not parse as one is not the app's: it is never listed and never deleted.
- `place` decides, in one pure function, where a run keeps its chats. Only the person's own run on a real model uses their data folder. The scripted model and a build with the `driver` feature keep chats in memory, so a test or a driven trial can never open the person's file. The file and a folder made for it are their owner's alone.
- `state::LibraryState` is the functional core: `apply(Event) -> Vec<Effect>`. Its one rule is that the store is asked for **one change at a time**. A chat's session is made before its first turn goes in, two turns of a chat are saved in the order they ended, and an answer from the store always belongs to the one change that is out. A change that fails is a notice for the window, and the next change still goes.
- `store` is the one file that names the engine's store types. Everything the library asks of the store is built there, and everything it reads from an answer is read there: the list as the engine's session summaries (how each chat begins, its title, its folder), a chat's session, a turn, a title and a deletion. It also holds the one thing the app does to the file itself, the copy before an upgrade, below.
- `actor` is the shell. The `library` actor owns the state and is the only one that asks the store to change anything. It sends each request in an envelope whose return address is its own (`create_envelope(Some(store.reply_address()))`), so the store's answer arrives as a message in its mailbox. No handler waits for an answer: what a handler awaits is handing its requests to the store's mailbox.
- `hold` is the lock of a chat, below.
- `Shelf` is what an engine gets: it takes a chat to write to (`OpenChat`), and reads a saved one to go on with. Reading changes nothing, so the shelf asks the store itself, from the engine's start, outside every mailbox.

**A turn is handed over before the session hears that it ended.** The task that runs a turn (`chat::turn::run`) notes how long the engine's history is, runs the turn, and then waits for the conversation to settle (`Conversation::sync`), which matters after a stop: the conversation is still putting the turn away. The engine says what the turn added to the history: its question and what came back, also where a summary left the history shorter than the turn found it (`acton_ai::session::turn`). `turn::Before` holds how the turn found the history and makes the record from that, with no waiting in it. That goes to the library as `TurnEnded`, and only then does the session get `TurnFinished`. The session starts the next turn after that, so every turn finds the history settled and knows which part of it is its own. A turn that was stopped leaves its question. One that was stopped before the engine had taken the question leaves nothing, and nothing is saved for it.

**What is saved is what the engine holds.** The messages go to the store as the conversation has them, with the summaries the engine made of older messages, so a saved chat reads back as the history the engine would go on with. The engine keeps each turn's tool work in that history, between the question and the answer: the calls the model asked for and what each returned. It is saved with the turn and handed back to the model when the chat is opened again. It is not a row of its own in the window, and it is never counted as something the person asked. Before the messages go, the engine takes every key and token it knows out of them (`Secrets`): the keys of the providers and of the search service, and the tokens of the ChatGPT sign-in. They go out of the text, out of the arguments of every call down to the names of their fields, and out of what a call returned. Reasoning that a provider wants handed back is left out whole where it holds one, because a provider refuses it changed. Everything else about a message stays as it was. The tokens are renewed as the app runs, so `chat::keys::Keys` asks the engine each time. That looks at the disk, so a task asks and never a handler. The note about a command the person ran, and the words they send with a no, are cleaned the same way before the model gets them. What the session drew of the turn goes with it as a note, below.

**What the window showed of a turn is saved with it, as a note.** The engine's history has the words of a turn. Who allowed each call, what it returned, how the turn ended, its receipt and where it was answered are the session's, so the app writes them into the note the engine's store keeps with each turn (`TurnNote`). The task that runs the turn asks for them before it hands the turn over. First it asks the broker to finish handing on what it was told (`FlushBroadcasts`): the engine tells of each tool call through the broker, and once the broker has answered, all of it is in the session's mailbox. Then it asks the session what the turn leaves, ending now (`Ends`). The session answers in an ordered handler, behind those events, with the row it would settle (`ChatState::ending_in`, which ends a copy of the turn). It changes nothing of the conversation and remembers only the time, so the receipt on screen and the receipt in the file say the same. A session that is stopping takes no questions, and the task then makes the row from the last view the session published (`state::cut_off`). `turn::kept` turns the row into a `Note` (`chat::noted::of`), takes the same keys and tokens out of every text in it, and only then cuts what is long: a cut made first could leave half a key, which nothing would know any more. A turn the engine let go of because the app is closing was stopped, not failed, and is saved as that.

**The note's format is the engine's.** `acton_ai::session::note` is the only place that knows it, so that every front end on the engine reads a saved turn the same way: a JSON object with a name, a version, the number of the question it belongs to among the chat's questions, how the turn ended, who answered and from where, the receipt and the calls. The name is `acton-ai`. The app wrote `acton-ai-desktop` before the format moved to the engine, and both are read. A build of the app from before that skips the newer notes and shows those turns from their messages alone. Reading is strict about whose note it is and forgiving about the rest. A note with another name, a version this build does not know, or does not fit is skipped, and the chat opens without it. A word this build does not know inside a note it does know (how a turn ended, who allowed a call, the kind of place) reads as not known and never as a guess. What a tool was given or returned is kept whole up to 16 KiB and as its first 4 KiB with the full size past that. A note stays under 512 KiB: outputs go first, the largest first, then arguments, then calls from the end, and the note says how many. `chat::noted::drawn` puts the notes back on the rows of a chat that is opened, and a call that was cut says that only its start was saved.

**A note is numbered by what was really saved.** A note names its question by number, and the engine's folded history cannot be counted for that: one summary stands for several questions. So the library counts the questions among the stored messages of a chat (`store::questions`, with summaries left out whatever role they are loaded with) the first time it saves a noted turn of that chat (`Effect::Count`), and from then on adds the questions of each turn the store took. A new chat starts at nothing without asking. A save that fails forgets the count, so the next noted turn is counted afresh and no later note sits on the wrong question. A turn whose chat cannot be counted is saved without its note. A message that went into a running turn is stored as a question too, and counts as one. The turn's note keeps the number of the question that was asked by itself.

**Another try is saved without its question.** What such a turn left begins after the last message that was in the history when it started (`Attempt::Again`), so the tool work of the earlier try is not saved twice. The library leaves out the question (`TurnRecord.again`) and gives the note the number of the question before it. When the earlier turn could not be saved, the store has no question to answer, and the library, which remembers that (`lost`), saves it with this try. A question then has a note for each try. Its messages read back as one answer, so the text of every try is kept in its own note, and `noted::drawn` makes a row of each.

**A turn's note says where a message went into it.** `Note::added_at` has the place in the answer's text for each message the person added while the turn ran, and the engine's `note::began_a_turn` tells from that which questions of a chat were part of the turn before them. In a chat from before notes kept this, it goes by where a message stands: behind a tool's result, or behind another such message, with no note of its own. `noted::drawn` puts each at its place in the answer, and `note::latest` leaves them out when it looks for the place of the latest question. The place in the text does not say whether a message came before or after a call where the model wrote nothing between two of them, so `drawn` reads that from the messages.

**A chat keeps its folder.** The folder the tools work in is fixed when an engine starts. A chat started then is given that folder (`engine::chat_folder`: the path as `trust::folder` resolved it, so the same folder is always the same text), and it goes into the session's `project` when the chat's first turn is saved. A chat that another engine takes over keeps the folder it was started in.

**A chat stays the chat it is.** An engine holds its chat as an `OpenChat`. When another engine takes the chat over, for a model the first one did not have, `Engine::carried` hands the `OpenChat` on with the history, so the new engine's turns go to the same saved chat.

**The records of the turns are the engine's.** `acton_ai::record::TurnRecords`, an actor in the runtime of the engine that answers, writes what each turn sent and did to a file of its own, `turns/<conversation>/<turn>.json` beside the chats, and removes the oldest records once all of them take more room than the setup gives them. `records` is the app's side of it and draws nothing.

- *A chat has its conversation's name before its first turn.* The records are filed under the conversation the store saves the chat as, and the first turn is recorded before the chat is in the store. So `Shelf::new_chat` picks the `ConversationId`, the `OpenChat` carries it, and the library makes the session with it (`CreateSession::for_conversation`).
- *The task that runs the turn does the asking.* `Recording::begin` asks for the turn's recorder before the first request and `Recorded::over` ends the record when the turn has settled, each with a deadline of five seconds. No handler waits. The session hears that the turn ended before the record is on the disk. The task then waits for that as well (`WhenKept`), and sends the session `OfTheRecords` only when the person has something to know. `ChatView.records` holds it until the next turn begins.
- *An earlier turn is read from its record when the person asks for it.* `Intent::Look` names a turn, or the last one. The session starts a tracked task that asks the engine for it with `ReadContext` (`Recording::read`), and the answer comes back as a message. The engine says what the turn sent (`ContextSent`: its last request, that it asked no model, that its record is gone, or why it cannot be read) and which turns are beside it, and never offers the running one. `chat::look` keeps which turn is shown: an answer about a turn the person has left meanwhile is dropped, and a turn that ends leaves the page where it is. When the engine does not answer, the page stays and says why (`WasSent::not_there`). As a session starts it reads the last record the same way, so a chat that is opened again has its figures before the next turn.
- *What changed since the last turn is the engine's to say.* A record that is kept comes back with the setup of the turn before it, also when that was another run's. `records::MadeWith` holds what `Setup::change_from` found and the providers that took over. It reaches the session with `TurnFinished`, stands on the answer's `Row`, and is not saved with the chat. A turn whose record is only in memory says nothing, as there is nothing to hold it against.
- *A turn never fails for its record.* Where the engine cannot begin one, the turn is recorded in memory instead (`ActonAI::record_run`) and the person is told. A chat that is saved nowhere and a setup with `record_chat = false` have the same in-memory record, and "what the model was sent" is read from it either way.
- *Deleting is the library's runtime's.* The engine's `RecordsRemover` runs beside the store, which is where a deletion is told of. It gets every folder the engine keeps something of a chat in (`Place::files`, `ChatFiles::to_remove`): the records, the copies of changed files, and the runs and typed messages, which the app does not make yet. It tells what came of it (`RecordsRemoved`), and the library keeps the path of everything that is left, with the reason, until the person has read them (`LibraryView::remains`). They are no `Notice`, because a later notice would take their place and nothing else leads to them once the chat is gone.
- *A chat is let go of when its last record is written.* `Engine::shutdown` stops the app's own actors, which ends the last turn, and then sends the records `LetGo`. The `Recording` holds the `OpenChat`, and so the lock of the chat, until that is answered. No window can delete a chat whose record is still being written, which would leave the file behind.

`tests/turn_records.rs` checks these on real files.

**The copies of changed files are the engine's too.** `acton_ai::kept_files::KeptFiles`, an actor in the runtime of the engine that answers, copies a file before `write_file` or `edit_file` changes it, to `kept/<conversation>/` beside the chats. It counts the commands that ran, because nobody knows what those change. `copies` is the app's side of it and draws nothing.

- *The task that runs the turn asks for them.* It asks (`Copies::of_turn`) once the turn's record has begun, with a deadline of five seconds, and under the name the record has (`TurnId`), so what a turn changed can be told from what it was. The turn's options hold what the engine gave (`TurnFiles`), and the turn counts as running for as long as they do.
- *A turn never fails for them.* A chat that is saved nowhere, a chat without tools and a setup with `keep_changes = false` have no copies. Where the engine cannot make them, the log says why and the turn goes on. The engine knows of no change by such a turn.
- *Going back is the session's.* `chat::back::Returning`, a part of the session actor's state, holds the message the person looks at and how far it has come: looking, offered, going, done, failed or unknown. It is unknown when the engine did not say in time which files went back: some may have, so the model is told to read files again, and the person can look again. `Intent::GoBack` only looks. The session starts a tracked task that asks for the changes (`ListChanges`), and `acton_ai::session::back::points` tells what they mean for each message. Files go back on `Intent::PutBack` alone, which names the files somebody else changed that go too, and on `Intent::Undo`.
- *The chat goes back between two engines.* A conversation of the engine only grows, so a chat that gets shorter takes another engine, as another model does. On `Intent::TakeTheChatBack`, or when the files of a `PutBack { and_the_chat: true }` have gone back, the session publishes `Stands::Leaving` and sends nothing any more. A front end then calls `engine::reopen_earlier`. It stops the engine, which saves all of the chat, has the library shorten it (`OpenChat::go_back`, with the store's `BranchSession`), and starts an engine on what is left. What it goes on with is told before that engine starts, because the chat it was is not the one to go on with even when the start fails. When the chat could not go back, the next engine has it as it was, with the reason. When nobody can say whether it did (`NotBack::NotKnown`), the chat is let go and the next engine has a new one: what is on the screen must be what is saved. `Shelf::open` looks a chat up by its name for the same reason, because a list can be older than the last going back.
- *The place is told by counting, and checked.* `chat::noted::places` finds the questions in the saved chat, and `Leaving::place` takes the one the person means only when there are as many as the person saw. The store looks at it once more.
- *What goes along is said by the type.* `engine::Earlier` holds what the shorter chat has besides its messages: the turns whose copies it takes over (`CopyKept`), the note for the model, and the "Always" answers.
- *While files go back, the chat waits.* Nothing goes back while a turn or a command runs, and a message sent meanwhile stays in the queue until the answer is there. The task is tracked, so closing the app waits for it as well.
- *The model is told.* The task that puts the files back leaves a note in the conversation, saved with the chat, which the model reads with the next message. It looks at the guidance files again, because one of them may have gone back. Whether a file is there afterwards is looked up on the pool for blocking work.
- *What is not known is said.* A turn without copies is shown as one whose changes are unknown, never as one that changed nothing.
- *Deleting them is the library's runtime's.* The engine that made them hears of no deletion, so the `RecordsRemover` beside the store is given their folder as well. What is left of them is on the same list. As it starts, `KeptFiles` also removes the copies of chats that the store does not have.
- *A chat's copies are let go of after its records.* `Copies` holds the `OpenChat` until the engine has answered `LetGoOfFiles`, for the same reason as the `Recording` does.

`tests/kept_files.rs` checks these on real files.

**One window writes to a chat.** Two windows of the app can run on the same file. `hold::Locks` takes a lock on a file named after the chat, in `chat-locks` beside the chats' file, with the standard library's `File::try_lock`. An `OpenChat` keeps that lock for as long as any engine goes on with the chat. A deletion takes the same lock first, in the task that carries the window's intents, and keeps it until the store has answered: a chat that is open in any window is refused with a notice, and no window can open a chat while it is being deleted. The operating system lets a lock go when the app ends, however it ends. The lock is a resource of the process, like an open file, and is never taken inside a handler: taking it touches the disk, so it runs on the actors' pool for blocking work (`runtime::task::spawn_blocking`).

**A lock file goes when its chat does.** A deleted chat's file is removed by the deletion, while it holds the lock. A new chat has a lock file before anything is said in it and is saved only with its first turn, so a chat in which nothing was said would leave a file for good. As the library starts, the task that runs its life asks the store which chats it has and removes the lock files of the others that nobody holds (`Locks::clear`, with the choice in the pure `hold::unkept`). It does so before it says where the library is, so no turn of this run is saved yet and the list cannot miss a chat that was saved and let go meanwhile. The store gets three seconds to answer. A store that is busy for longer leaves the lock files for the next start, and holds nobody up. A chat another window has open is held there and stays, and so does any file that is not named after a chat. Because lock files are removed, a lock counts only if its file is still the one under the name (`owner::is_at`): a window that opened the file just before it was removed would otherwise hold a lock nobody else can see.

**Closing loses nothing.** `main` closes in order: the window stops the engine, whose session waits for its turn task, which has handed over what the turn left. `Engine::shutdown` stops the app's own actors first and the engine after them, so the turn is hung up and put away while the engine still answers, and is saved as stopped. Stopped side by side, the turn could end with whatever error a provider that was going away gave it. Then `Closing::close` puts a closing mark behind what the window sent. Stopping the actors at that point would not be enough, because a change can take several steps: the first turn of a chat needs its session made, the store's answer back in the library's mailbox, and only then the turn. So the library is sent `Closing`, which arrives behind everything already in its mailbox, and from then on it says on a `watch` channel how many changes the store has not answered or has not been asked for (`LibraryState::unfinished`). The task that runs the library's life waits for that to reach nothing, for at most five seconds, and logs how many changes it gave up on if it does not. Only then are the actors stopped. `tests/saved_chats.rs` ends two turns of a new chat and gives it a title, closes at once, and reads the file with a store of its own.

**A library that is started again says what it may have lost.** The supervisor restarts a library that failed. The new incarnation reads the list afresh, and reads from the same `watch` channel how many changes the last one left unfinished. If there were any, the person is told that this many changes may not have been saved.

**A file from another version of the engine.** Before the store opens a file, the library asks the engine what opening would do (`schema_state`), which changes nothing. A file an older engine wrote would be upgraded in place, so it is copied first: `place::new_copy` makes an empty file beside it for its owner alone, never over an existing copy, and the database writes itself into that file whole (`VACUUM INTO`), journal included. The list then says where the copy is. With no copy there is no store, and the file is left as it was. A file a newer engine wrote is not opened, not changed and not copied, and the store's own message is what the window shows.

**The sidebar is drawn from what the library publishes.** The window holds the library's end of a bridge, as it holds the session's: `LibraryView` arrives on a `watch`, and the window sends `LibraryIntent`s (`Refresh`, `Rename`, `ThinkOfDeleting`, `Delete`, `NoticeRead`). `ui::sidebar` draws the list and changes nothing itself. Every press is a call on the window, which sends an intent to the library or emits an event to the shell. What the list says is decided in pure functions in `ui::format`: a chat's name, how long ago it was used, the folder's name, each notice in words, and the title that is made of what was typed. Which chat is an earlier version of which is no matter of the screen, so `library::entries` tells it.

**Opening a saved chat is starting an engine that has it.** The window emits `ChatPicked`. The shell asks the shelf for the chat on the workers (`Shelf::open`): that takes the chat's lock, reads what was said, the engine's history and the turns' notes, and gives back a `Reopened`. Only then does the shell stop the engine that runs and start another with the chat as its `Carried`, the same way a chat moves to a model the first engine did not have. A chat another window holds, or one that was deleted since the list was read, is refused before anything here changes, and the list is read again. A new chat is the same step with nothing carried. Both wait for an answer that is arriving.

**A saved chat is asked about before it goes anywhere new.** The model that answers is sent the whole chat with the next message. Each note says where its turn was answered (`note::Sent`: this machine, the app's own model, a host, the ChatGPT plan, or not known), from `models::places`, which an engine works out once from its providers as it starts. The window emits `ChatPicked` at once. The shell reads the chat (`Shelf::open`) and hands it to the window (`ChatWindow::read`), which decides with pure functions. `noted::latest` gives the place of the chat's latest saved question, and nothing when that question has no note this build can read or the note does not know. `models::opens_away` says where the chat would go with the model that answers: nowhere when that model is on this machine, and nowhere new when its place is the one the latest question was answered from, with hosts compared as `Place` compares them. `opens_away_between` also counts a model that was picked a moment ago, for the time until the engine says that it answers, and `asks_again` makes a yes count only for the place the question named. Only the latest question counts. A chat that was sent to a host and has been answered on this machine since is asked about before it goes to that host again, because the later turns were never there. While the question stands, the window holds the chat that was read, with its lock. Nothing is sent and no engine is started on it. A yes emits `ChatAllowed` and the shell goes on with that chat. A no, another pick, a new chat or deleting that chat lets it go. While the shell reads a chat, the model cannot be changed (`fetching`). Once the chat is open, the picker's own question covers any later move.

**A title is the store's, and the list is the only place it is read.** `Rename` goes to the library, which asks the store (`SetSessionTitle`) in its turn among the other changes and reads the list again when the store has answered. The window never keeps a title of its own: the card of the open chat and its row are both drawn from the list. A title the store refuses is a notice.

**A store that cannot be opened is said.** The library then publishes why and saves nothing. The window is never left with an empty list and no reason.

## acton-reactive 12, feature by feature

| Feature | Used | Where, or why not |
| --- | --- | --- |
| One actor owns each piece of state | Yes | `Session` owns `ChatState`. `Account` owns `AccountState`, the sign-in for the whole app. `Library` owns `LibraryState`, the saved chats, and is the only writer to the store. `spent::Tally` owns what the engines of this run have used. The engine's `Chooser` owns the choice of a first model while there is one to make. |
| Ordered handlers (`mutate_on`) | Yes | Every handler of the session. The ones that only record something (a piece of text, a tick, a lifecycle event) are `mutate_on_sync`. The ones that can settle a question (`Intent`, `Question`, the end of a turn) are `mutate_on` and return a pending reply that delivers the answers, so an answer is on its way before the next message is taken. The same reply hands a pick of model or effort to the conversation, so the question behind it is answered by what was picked. The relay uses `mutate_on` the same way for each piece of text. |
| Read-only handlers (`act_on`) | No | The window reads the published view. The one question the session is asked, what a turn leaves (`Ends`), has to come behind the events before it and records when the turn ended, so it is an ordered handler. |
| Supervision and restart | Yes | `workspace` supervises `session`, one for one. `Engine::session` hands out the supervisor's view of it, which the restart tests use to end one incarnation and wait for the next generation. Each incarnation staffs the engine's approval desk itself when it starts, so the desk asks the one that runs now. `standing` supervises `account` the same way, on the sign-in's own runtime, and the saved chats have a `standing` of their own over `library`. `workspace` supervises `settings` and `caller` too, and the asker, which is `RestartPolicy::Temporary`: the engine holds the address of that one incarnation, so another would never be sent anything. `workspace` supervises `instructions` as well: its state is all on disk, so a new incarnation looks again. It supervises `catalog` too, which goes on from what it last published. The tally has no supervisor: it cannot fail in a handler, and it holds nothing a restart could bring back, since the count it stands for is only in it. The choosing of a first model has none either: it lives as long as one page, and looking again finds all it held. |
| Blueprints (`supervise_with`) | Yes | `chat::session::configure` builds every incarnation of a session. `account::actor::configure` builds every incarnation of the account actor, and `library::actor::configure` every incarnation of the library, which reads the list afresh. `settings::actor::configure` builds every incarnation of the settings actor, which asks the keeper afresh and keeps the run's record of changes. `catalog::actor::configure` builds every incarnation of the catalog. |
| Broker (publish and subscribe) | Yes | The session subscribes to the engine's `LLMStreamStart` (the model has the question), `TurnLifecycle` (a tool call started) and `LLMStreamToolResult` (it finished, and how). The account actor subscribes to the sign-in service's `SessionEnded`. A turn task asks the broker `FlushBroadcasts` before it asks the session what the turn leaves: the broker's answer means every event broadcast before it is in the session's mailbox. It does the same before it asks the engine where a cap in tokens stands, so that what the turn used is in the accountant's mailbox first. The catalog subscribes to `ProvidersChanged`. The settings actor subscribes to the keeper's `ConfigChanged`, and so does the session, for the rule about tool calls and for the caps. |
| Request and reply (`ask`) | Yes | No handler ever asks: a handler that waits for a reply holds its mailbox. The window does not ask either, because it needs the newest state continuously, which is what the watch channel is for. An engine on its way asks the account actor for the sign-in service (`ServiceWanted`), also from a task of its own. The saved chats ask outside every mailbox only: while starting, whether the store opened its file and which chats it has (to clear lock files nobody needs), and when a saved chat is read to go on with. A turn task waits for the conversation to settle with the engine's `sync`, which is an `ask` too, and asks its session what the turn leaves (`Ends`), with a deadline, from the task and never from a handler. Where the setup caps a provider in tokens, the same task asks the engine's accountant where the count stands (`caps::Books`), and so does the start of an engine, before any actor of the app runs. An engine asks the tally what was used so far from the task that starts it, and the task that stops an engine asks the engine for its last count. |
| Reply envelopes | Yes | The session answers the engine's `AnythingToAdd` with the messages that may go into the running turn, at once or from a tracked task that read their pictures. It answers each `CommandPrinted` of the engine's shell with `OutputShown`, which is how the shell knows that it may send more. The session keeps the envelope of each `Question` of the engine's approval desk and answers through it when the person has decided. See "Tools and approvals". The account actor keeps the envelope of a `ServiceWanted` that came before the saved sign-in was read. The library sends every request to the store in an envelope that names itself as the return address, and handles the answer as a message. The settings actor asks the engine's configuration keeper for its list the same way. |
| Scheduled sends | Yes | The elapsed time of a running turn is a `Tick` from `send_every`, cancelled when the turn ends. |
| The actor's clock | Yes | Time enters the state machine from `handle.clock()`, so a test can run on a manual clock. |
| Lifecycle hooks | Yes | `after_start` publishes the restored conversation and subscribes to the broker. It then asks the engine's keeper what it holds, by message, so that a session that starts again goes on by a rule about tool calls that was changed. `before_stop` hangs up the turn and cancels the clock. The account actor's `after_start` subscribes and sends itself the message that reads the saved sign-in. The settings actor's `after_start` subscribes, gives back a change its last incarnation left held, and then asks the keeper for its list. Its `before_stop` tells its tasks that it is stopping, so that none goes on listening for a late answer. |
| Tracked tasks | Yes | Each turn runs in a task tracked by its session, and the intent carrier is tracked by the workspace. A change to a setting, and the word for one the keeper holds, are asked of the engine's keeper by tasks the settings actor tracks. The catalog tracks each question to the engine's provider registry, and tells the ones that wait for a service when it stops. The session tracks the task that reads the count again after a cap changed, and the one that puts a command of the person's on record. Stopping an actor waits for its tasks. Every question the account actor puts to the sign-in service is a tracked task whose result comes back as a message. The turn task also hands the saved chats what the turn left, so stopping a session waits for that. |
| Runtime channels | Yes | The bridge (`mpsc`, `watch`) and the stop signal of a turn (`oneshot`). Not for approvals: those use the reply envelope. The sign-in has a bridge of the same shape, a `watch` that says where the account actor is, and a `oneshot` per attempt for giving it up. The saved chats have a bridge of that shape as well, and a `watch` on which the library says how much is still on its way to the store, which is what the app waits for when it closes. |
| Child actors | Partly | The session is a supervised child of the workspace. The token relay is a root actor, not a child of the session: a running actor's list of children is never pruned, so one child for every turn would grow for as long as the chat is open. |
| The pool for blocking work | Yes | `runtime::task::spawn_blocking` takes and removes a chat's lock file. It works from a task of any runtime, which a task tracked from outside an actor needs: such a task runs on acton's shared runtime, where Tokio's own blocking pool cannot be reached. |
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

Two ways around it, and the saved chats use both. `TaskTracker::spawn_on(task, host.runtime().handle())` names the host, so the library's carrier runs beside its actors. And acton's own `runtime::task::spawn_blocking` has a pool of its own and works from either runtime, so taking a chat's lock can be awaited from that carrier and from an engine's start alike. The older carriers (`carry` in `account`, `carry_intents` in `engine`) are still spawned the plain way. They only use acton's channels and sends, which work on any runtime, and the engine keeps its host to itself.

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

- The app's own files are the ChatGPT sign-in, which the engine writes, the choice of model, and the chats with their lock files. The model's tools write only what the person allowed, in the folder shown.
- The built-in tools, those of MCP servers and the two for skills only. Sub-agents are not offered to the model yet. A server's prompts, resources and events have no place in the window.
- A session that is started again after a failure shows its text but not its tool calls or receipts: it rebuilds from the engine's history and draws only what was said. A saved chat that is opened again shows them, from its notes.
- A reopened chat is asked about by where its latest question was answered. There is no list yet of every place a chat has been sent.
- When a turn that was stopped or failed had taken in messages and its chat is then opened again, **Try again** asks the question as a new one: the engine's history does not say which messages went into the turn.
- A command of the person's own is saved as the model was given it: without its colors and the time it took, and without the lines that were left out of the note. One that still runs when the app closes or the chat is left is stopped and not saved.
- Recorded runs, test cases and running a turn again are not drawn yet.
- A cap whose setup names no ledger file is counted across the engines of one run of the app, for a cap in dollars as for one in tokens, and starts again when the app is closed. The list of models says so for a cap in tokens. A ledger file in the app's own setup keeps the count across restarts too.
- An edit to the app's own setup file counts at once only where the engine follows it, and the rest from the next engine. The `acton-ai` command's file is not followed at all, since the keeper is not told of it. The settings page shows the engine's own list of settings under its headings and changes four kinds of them so far: a model's temperature, a provider's price, a cap, and the rule about tool calls. A change used "for now" is the engine's "for this run". The app starts another engine for each chat that is opened, new or saved, and for a model the one that runs was not started with, so the change never reaches another chat and can end before this one does. A temperature cannot be taken out on the page, only set.
