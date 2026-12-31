# Acton AI Desktop

**The AI agent you can test.** See which model gets your work right: keep an answer as a test case, ask it again after you change the prompt or the model, and compare models on your own questions. The app says how often each one was right and how sure that figure is. Every turn leaves a record of what the model was sent and what its tools did.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/compare-light.png">
  <img src="docs/screenshots/compare-dark.png" alt="The kept questions page after two models answered 12 questions 3 times each. A table has a row for each model: large-model passed 100.0% (76% to 100%), cost $0.1513 and took 1.4 seconds per answer. small-model passed 41.7% (19% to 68%), cost $0.0150 and took 0.5 seconds. Below it says that large-model passes more often than small-model, and that cost and time are for you to weigh.">
</picture>

It is for engineers who build and evaluate agents. Behind the window runs [acton-ai](https://github.com/Govcraft/acton-ai), the Rust agent harness: the same engine as the `acton-ai` command, on [acton-reactive](https://github.com/Govcraft/acton-reactive) actors. The window is drawn with [GPUI](https://gpui.rs) and [GPUI Kit](https://gpui-kit.com). To work in a terminal instead, [download the command](https://github.com/Govcraft/acton-ai/releases/latest) or run `cargo install acton-ai --locked`.

**This is an early version.** What you can download is a candidate for the first release, for people who want to try it before that. [Install it](#install) on Linux, macOS or Windows. On macOS and Windows only automatic tests have used it so far, not a person. These pages describe the newest source, which can be ahead of the download: for the documentation that fits your download, choose its tag, such as `v0.1.0-rc.1`, in GitHub's list of branches and tags.

## What you can do

- **Turn an answer into a test.** Write what a right answer must have, or let the model propose it, and see at once whether this one passes. The cases go to `cases.jsonl`, the file that `acton-ai eval` runs. [Checking an answer](docs/guide.md#checking-an-answer)
- **See how steady an answer is.** Run a turn up to 20 more times. In a git repository each run works on its own copy, so your files stay as they are. Or run it both as it was and as the chat is set now, to see whether your change helped. [Run it again](docs/guide.md#checking-an-answer)
- **Compare models on your own questions.** Several models answer the kept questions, and the page shows how often each was right, the range that rate would most likely fall in with many more questions, what it cost and how long it took. It says that one passes more often only when that is more than chance. [Asking the kept questions](docs/guide.md#asking-the-kept-questions)
- **Know what an answer took.** The line under it has the time, the tokens and, once you give a price, the cost. A record on your disk has what the model was sent and what its tools did. [What a chat costs](docs/guide.md#change-the-model-and-the-effort)
- **Use the model you want.** Ollama, Anthropic, OpenAI, any server that speaks OpenAI's API, or your ChatGPT Plus or Pro plan. Before a chat goes to a service it has not been sent to, the app asks. [Choose a first model](docs/guide.md#choose-a-first-model)
- **Bring what you have.** MCP servers, skills, agents and a project's `AGENTS.md` work as they do in the `acton-ai` command. [All of it, feature by feature](docs/cli-and-desktop.md)
- **Keep several chats at work,** in different folders at once. The app tells you when one needs you. [Saved chats](docs/guide.md#saved-chats)
- **Say yes before anything changes.** The app shows the lines an edit takes out and puts in, or the command and its folder, and waits. On Linux with Landlock in the kernel, the sandbox keeps a command's writes inside the folder. [Tools](docs/guide.md#tools)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/approval-light.png">
  <img src="docs/screenshots/approval-dark.png" alt="The app's window. The chat is called Add a test for a partial refund. The model has read two files and now wants to edit tests/test_refund.py. A box shows the three lines it would add, says that the sandbox is on, and asks: Allow edit_file to run this? The buttons are Allow once, Always allow this tool, Deny, and Deny and say why.">
</picture>

<sub>Both pictures are of the running app, with a scripted model and an invented project. The figures show the layout and measure nothing.</sub>

## Install

Take the file for your computer from [the releases](https://github.com/Govcraft/acton-ai-desktop/releases):

| Your computer | File |
|---|---|
| Mac with an M1 or newer | `macos-apple-silicon.dmg` |
| Mac with an Intel processor | `macos-intel.dmg` |
| Windows 10 or 11, x86_64 | `windows-x86_64-setup.exe` |
| Debian, Ubuntu and their relatives, x86_64 or arm64 | `.deb` |
| Any other Linux, x86_64 or arm64 | `.AppImage` |

The app is not signed yet, so macOS and Windows stop it the first time. [How to install it](docs/install.md) takes you past that and says what each system needs. On Windows the model's commands need [Git for Windows](https://git-scm.com/downloads/win).

### Build it from source

You need a current stable [Rust](https://rustup.rs). On Debian or Ubuntu, install the packages the window is built against:

```bash
sudo apt-get install build-essential clang cmake pkg-config \
  libasound2-dev libfontconfig-dev libssl-dev libvulkan-dev \
  libwayland-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libzstd-dev
```

Then build and start it:

```bash
git clone https://github.com/Govcraft/acton-ai-desktop
cd acton-ai-desktop
cargo run --release -- --workspace ~/some/project
```

`--workspace` names the folder the model's tools work in.

## Your first chat

If you already use the `acton-ai` command, the app starts with the same setup. Otherwise the first screen lists what you can use: the models of your Ollama server, Anthropic or OpenAI with an API key, a server of your own, or your ChatGPT plan. **Use** beside a model starts the chat.

To look around without a model, start the app with `--scripted`, or from its source with `cargo run --release -- --scripted`. It answers from a script. Ask it to `list`, `write notes.txt` or `run ls`.

`F1` lists the keys and what you can do in the chat you have open.

## More

- [Installing it](docs/install.md), updating and removing it, system by system
- [Guide](docs/guide.md): every screen and setting
- [The command and the app, feature by feature](docs/cli-and-desktop.md)
- [Architecture](ARCHITECTURE.md): the rules, the actors and how a turn goes through them
- [Contributing](CONTRIBUTING.md) and [reporting a security problem](SECURITY.md)

## License

Acton AI Desktop is free software under the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).

The app ships the IBM Plex Sans and IBM Plex Mono fonts under the SIL Open Font License 1.1. See [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

Every dependency is under a license that can be combined with GPL-3.0-or-later. `deny.toml` lists them and CI checks it.
