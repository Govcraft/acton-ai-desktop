# Architecture

Acton AI for the desktop is the `acton-ai` engine behind a GPUI window. The engine is the same one the `acton-ai` command uses. Nothing of it is reimplemented here and no command is run as a subprocess.

This note covers the rules the code follows, the actor tree, one streamed turn from the key press to the receipt, and where each feature of acton-reactive 12 is used or why it is not.

## The rules

1. **Every piece of changing state has one owner.** A conversation is owned by one session actor. The window owns only what is the window's: where the transcript is scrolled to and what is typed in the input box.
2. **Work and results are messages.** A question, a piece of the answer, a tick of the clock and the outcome of a turn all reach the session as messages.
3. **Nothing waits inside a handler.** Every handler of the session is synchronous. Waiting on the model happens in a task the session tracks.
4. **No shared locks.** There is no `Mutex` or `RwLock` in the crate.
5. **GPUI owns the main thread.** The actors run on their own workers. One bridge joins the two, and neither side ever blocks the other.

## Patterns in the window

| Pattern | Where |
| --- | --- |
| One-way data flow (model, view, intent) | The session publishes a `ChatView`. The window draws exactly that. What the person does goes back as an `Intent`. The window never edits the conversation. |
| Functional core, imperative shell | `chat::state::ChatState` is a pure state machine: `apply(Event) -> Vec<Effect>`. It knows no window, actor, clock or model, and is tested by replaying events. The session actor is the shell that feeds it and carries out its effects. |
| Derived view state | `ui::turns` groups the published rows into numbered turns, and `ui::format` writes every number and time. Both are pure functions with tests. |
| GPUI entities | `Shell` is the window's root view and holds what is shown: the start, the chat, or the explanation of a missing setup. `ChatWindow` is the chat's view entity. The component library's `MessageScrollerState` and `TextareaState` are entities it holds. |
| GPUI actions, key contexts and focus | Shortcuts are actions bound in the `Chat` key context (`Esc` is `StopTurn`). The input box has the focus when the window opens. |
| One theme module | `theme` holds every color, type size and distance, from the shared brand tokens. Nothing else names a color. |
| Desktop chat conventions | The input is pinned to the bottom and the transcript scrolls above it and follows its end. `Enter` sends, `Shift Enter` makes a new line, `Esc` stops. The step, its running time and how to stop are always on screen while a turn runs. |

Still to come, on the same patterns: more than one chat in the sidebar, a command palette, and a drawer beside the chat for what belongs to one turn. The window is a row of columns, so the drawer is one more column.

## The actor tree

```mermaid
flowchart TD
    subgraph main["Main thread (GPUI)"]
        W["ChatWindow<br/>view entity"]
    end
    subgraph workers["Workers (acton-reactive)"]
        WS["workspace<br/>supervisor, one for one"]
        S["session<br/>owns ChatState"]
        R["token relay<br/>one per turn"]
        subgraph engine["acton-ai engine"]
            K["kernel"]
            P["provider"]
            B(("broker"))
        end
    end
    W -- "Intent (queue)" --> S
    S -- "ChatView (latest value)" --> W
    WS -- supervises --> S
    S -. "starts a tracked task for each turn" .-> R
    P -- "StreamToken" --> R
    R -- "TurnToken" --> S
    B -- "LLMStreamStart" --> S
    K --- P
```

- **workspace** is the root of the app's own actors. It supervises each session and starts it again if it ends by accident. It holds no state.
- **session** owns one conversation. It is built from a blueprint (`chat::session::configure`), so a session that is started again rebuilds what it shows from the history the engine still holds. The engine keeps a question from the moment it sends it, and an answer only when it is whole. A turn that was cut off therefore comes back as its question and a line that says no answer is on record. Receipts are not part of the engine's history yet, so restored turns have none. `tests/session_restart.rs` ends a session after a turn, and in the middle of one, and reads what the next incarnation shows.
- **token relay** lives for one turn. The engine's `StreamToken` does not say which turn it belongs to, so each turn has its own relay that marks every piece with the turn's id. A piece still on its way when a turn is stopped arrives at a relay that has gone, and never at the next turn.
- The **engine's** actors (kernel, provider and the rest) are `acton-ai`'s own. The session shares their runtime and their broker.

## The bridge

`bridge` is the only connection between the window and the actors. It is handed to the window once, when the engine has started (see "Opening the window").

| Direction | What | Carried by | Why this one |
| --- | --- | --- | --- |
| Window to actors | `Intent` | An unbounded queue | Every intent matters and their order matters. Sending never blocks the main thread. A person cannot type fast enough to make the queue long. |
| Actors to window | `ChatView` | A watch channel: the latest value only | When pieces of an answer arrive faster than the window draws, the window skips to the newest view. No backlog can build up, so streaming stays smooth however fast the model is. |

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

**Closing.** The window does not close at once. It starts the engine's shutdown on the workers and quits when that has finished, or after three seconds if it has not. The shutdown first closes the intent queue, which ends the carrier task, and then stops every actor. A session that stops hangs up its turn in `before_stop`, so closing never waits for the model.

## acton-reactive 12, feature by feature

| Feature | Used | Where, or why not |
| --- | --- | --- |
| One actor owns each piece of state | Yes | `Session` owns `ChatState`. |
| Ordered handlers (`mutate_on`) | Yes | All five handlers of the session, as `mutate_on_sync`, because none of them waits. The relay uses `mutate_on` with a pending reply, so each piece is handed over before the next is taken. |
| Read-only handlers (`act_on`) | No | Nothing asks the session a question. The window reads the published view. |
| Supervision and restart | Yes | `workspace` supervises `session`, one for one. `Engine::session` hands out the supervisor's view of it, which the restart tests use to end one incarnation and wait for the next generation. |
| Blueprints (`supervise_with`) | Yes | `chat::session::configure` builds every incarnation of a session. |
| Broker (publish and subscribe) | Yes | The session subscribes to the engine's `LLMStreamStart`, which is how it knows the model has the question. Tool calls and plan updates will arrive the same way. |
| Request and reply (`ask`) | No | Nothing outside the actors needs one answer now: the window needs the newest state continuously, which is what the watch channel is for. Inside the actors `ask` is avoided on purpose, because a handler that waits for a reply holds its mailbox. |
| Scheduled sends | Yes | The elapsed time of a running turn is a `Tick` from `send_every`, cancelled when the turn ends. |
| The actor's clock | Yes | Time enters the state machine from `handle.clock()`, so a test can run on a manual clock. |
| Lifecycle hooks | Yes | `after_start` publishes the restored conversation and subscribes to the broker. `before_stop` hangs up the turn and cancels the clock. |
| Tracked tasks | Yes | Each turn runs in a task tracked by its session, and the intent carrier is tracked by the workspace. Stopping an actor waits for its tasks. |
| Runtime channels | Yes | The bridge (`mpsc`, `watch`) and the stop signal (`oneshot`). |
| Child actors | Partly | The session is a supervised child of the workspace. The token relay is a root actor, not a child of the session: a running actor's list of children is never pruned, so one child for every turn would grow for as long as the chat is open. |
| Test support | Yes | `tests/streamed_turn.rs` runs whole turns through the real engine and actors and reads the result from the bridge, with no sleeps. |
| IPC, network exports, replicated state, placement, Wasm | No | The app is one process on one machine. The session database belongs to `acton-ai`'s own store actor. |

## Where the model comes from

`setup` finds the model before anything starts. It looks for the app's own file first and then for the files the `acton-ai` command reads, and it only reads them. From the file it keeps the providers, the default provider, the rules for cutting a long history and the spend cap, and drops every other section: tools, the sandbox and MCP servers wait until the window can ask for approval, and saved sessions, audit records and telemetry belong to the command's own folders.

A spend cap is never dropped. One case cannot be honoured: a cap in the command's file that keeps its spending in a ledger, because the app would have to write to the command's ledger. That setup is refused with the reason, and a file of the app's own starts the app.

The result is a value, decided once: a setup to start the engine from, or a problem to show. Which model is in use never changes while the engine runs, so it is passed to the window as plain data and no actor owns it.

## Opening the window

Reading the setup is quick. Starting the engine is not always: a server on the same machine may load its model first, which can take a minute. So `engine::begin` reads the setup, starts the engine in a task on the workers, and returns at once with an `Opening`: either the problem that is already known, or an engine on its way.

The window's root view, `ui::Shell`, is built from that value before the engine exists. While the engine starts it shows "Loading the model", the file the setup came from and a running time, and after a few seconds a sentence on why a start can be slow. When the task ends, the shell becomes the chat window or the window that explains the problem.

This is the one value that crosses from the workers to the window outside the bridge, and it crosses once: it is the task's result, and it carries the bridge. No actor of the app exists before it arrives, so there is nothing to send a message to. Closing the window during the start ends the app without waiting: when the window has gone, `main` lets the workers go without waiting for work that is still blocked on them.

The scripted model (`--scripted`) goes through the same engine with a provider client of its own. Tests and demos use it, so they need no server.

## What this slice leaves out

- The model is offered no tools, and nothing is saved: no database is opened and no file is written.
- One chat. The sidebar lists it and nothing else.
- Tool calls, approvals, recorded runs, test cases and running a turn again are not drawn yet.
- Changing the model's setup needs a restart. There is no settings screen yet.
