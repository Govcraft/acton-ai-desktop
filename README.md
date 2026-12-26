# Acton AI Desktop

A desktop app for [acton-ai](https://github.com/Govcraft/acton-ai), the Rust agent harness. The window is drawn with [GPUI](https://gpui.rs) and [GPUI Kit](https://gpui-kit.com). Behind it runs the same engine as the `acton-ai` command, on [acton-reactive](https://github.com/Govcraft/acton-reactive) actors.

**Status: an early working slice.** One chat with a live model, streamed answers, the built-in tools with a question before anything that changes something, a receipt under each finished turn, stop, and a clean close. Turns are not saved yet. Recorded runs and test cases come next.

![Four turns in the chat window: each has a numbered header, the question, the answer and a receipt line. The last turn was stopped and says so.](docs/screenshots/turns.png)

## Run it

```bash
cargo run
```

Type a question and press `Enter`. `Shift Enter` makes a new line and `Esc` stops the turn in flight.

### Which model answers

The app reads the same kind of file as the `acton-ai` command and uses the first of these that exists:

1. its own file, `acton-ai-desktop/config.toml` in your configuration folder (`~/.config` on Linux)
2. the `acton-ai` command's file, `acton-ai/config.toml` in your configuration folder

So if the command is set up, the app works at once, and the app's own file is the way to give it a different model.

The command also reads an `acton-ai.toml` in the folder it is started in. The app does not. A setup names the server your conversation is sent to, switches the sandbox, and can list tools that run without a question. A folder you open, such as a cloned repository, must not decide any of that for you. When the app finds such a file it leaves it unread and says so in the row under the input box. To use one that is yours, copy it to the app's own file.
 The app only reads these files, and takes the providers and the spend cap from them. A cap in the command's file stays in force. If that cap keeps its spending in a ledger file, the app does not start a model from the command's file, because it would have to write to the command's ledger: give the app a file of its own for that. The row under the input box names the model and the file in use.

A file like this is enough:

```toml
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:11434"
```

The window opens at once and says "Loading the model" until the engine has started, which can take a while when a local server loads its model first. With no file, or one the engine cannot use, the app still opens and says what is wrong and where it looked.

To look around with no model at all, use the scripted one. It has four answers and repeats them:

```bash
cargo run -- --scripted
```

### Tools

The model gets the same built-in tools as the `acton-ai` command, with the same defaults: they work in one folder, inside the sandbox, and a tool that can change something asks first.

The header says what holds the tools back. "sandbox on" means the system itself keeps a command's writes inside the folder, which on Linux needs Landlock in the kernel. Where the system cannot do that, the header says "sandbox partial": a command still runs apart from the app with a cleaned environment, and nothing keeps it inside the folder. "sandbox off" means there is no sandbox at all.

The folder is the one the app was started in. Name another like this:

```bash
cargo run -- --workspace ~/some/project
```

Started in your home folder or in `/`, the model gets no tools. The header says so and has a "Choose a folder" button, which starts a new chat with tools in the folder you pick.

Each call is one line in the answer: the tool, what it was given, and how it went. Click the line to open the full arguments and result, and again to close it.

![A turn in which the model listed a folder, read a file and now wants to edit it. The edit waits in a card that shows the file, the lines it adds, the folder it runs in, what the sandbox keeps in, and three buttons: Allow once, Always allow this tool, and Deny.](docs/screenshots/approval.png)

Before a tool writes a file, edits one or runs a command, the window shows what will run, where, and what the sandbox keeps in, and waits for you: "Allow once", "Always allow this tool" (until the app closes) or "Deny".

- A file edit is shown as the lines that go and the lines that come. A file write is shown as every line it writes, under a notice that it replaces the whole file.
- A long command or change shows its start and its end and says how much is between them. "Show all" shows the rest. A call of more than 200,000 bytes cannot be shown in full, so it cannot be allowed: only "Deny" answers it.
- Characters that do not show, or that change the direction text reads in, are replaced by a visible mark.
- Nothing you type in the message box answers the question, and `Enter` there never allows a call. The three buttons can be reached with `Tab` and pressed from the keyboard, and none of them has the focus when the question appears.
- `Esc` stops the turn, and a stopped turn's question counts as a no, as does closing the window.

Your setup can change this in two ways, and the header says so when it does:

- `[cli] approval = "deny"` turns every such call down without asking. The header says "refuses changes".
- A `[tool_policy]` section with an `allow` list is your standing yes. The tools it lists run without a question and every other tool is refused. The header says "runs the tools your setup lists without asking".

`approval = "auto"` does not switch the question off here: the app may be stricter than your setup, never looser. The setup's own sandbox and tool rules stay in force.

With the scripted model you can try this without a server: ask it to `list`, `write notes.txt` or `run ls`.

On Linux the engine writes its log to the journal under the app's name.

Linux needs the usual GPUI build packages (Wayland, X11, xkbcommon, fontconfig, Vulkan). macOS and Windows are supported by GPUI and have not been tried with this app yet.

## How it is built

[ARCHITECTURE.md](ARCHITECTURE.md) has the actor tree, follows one streamed turn from the key press to the receipt, and lists where each feature of acton-reactive is used.

In short: one session actor owns each conversation, and what it decides is a pure state machine. The window draws what the session publishes and sends back what the person does. One bridge joins the two.

## Check it

```bash
cargo nextest run
```

```bash
cargo clippy --all-targets -- -D warnings
```

```bash
cargo deny check licenses sources
```

## License

Acton AI Desktop is free software under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).

The app ships the IBM Plex Sans and IBM Plex Mono fonts under the SIL Open Font License 1.1. See [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

Every dependency is under a license that can be combined with GPL-3.0-or-later. `deny.toml` lists them and CI checks it.
