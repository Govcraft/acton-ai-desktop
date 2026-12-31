# Contributing

Bug reports help most right now: [open an issue](https://github.com/Govcraft/acton-ai-desktop/issues/new/choose). For anything larger than a small fix, please open an issue first, so we can agree on the way before you spend time on it.

## Where a change belongs

The app is a window over the [acton-ai](https://github.com/Govcraft/acton-ai) engine. What an agent does, such as asking a model, running a tool, counting costs or saving a chat, belongs in acton-ai, where the `acton-ai` command uses it too. This repository has the window, its words, and what only a desktop app needs.

[ARCHITECTURE.md](ARCHITECTURE.md) starts with the six rules the code follows. In short: every piece of changing state has one owner, work and results are messages between [acton-reactive](https://github.com/Govcraft/acton-reactive) actors, nothing waits inside a handler, there are no shared locks, and no answer from the person means no.

## Build and run

You need a current stable [Rust](https://rustup.rs) and, on Linux, the packages in the [install section](README.md#install).

```bash
cargo run -- --scripted
```

`--scripted` answers from a script, so you can work on the window without a model or a key. Ask it to `list`, `write notes.txt` or `run ls` to see the tools and their questions.

## Before you open a pull request

CI runs these four, and so can you:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo nextest run
cargo deny check licenses sources
```

- The tests need [nextest](https://nexte.st), which gives them an empty home in the target folder. With `cargo test` they would use yours.
- A new dependency needs a license that can be combined with GPL-3.0-or-later. [deny.toml](deny.toml) has the list.
- When you change what a person sees or does, change [the guide](docs/guide.md) with it. When the feature is also in `acton-ai chat`, change its line in [the command and the app](docs/cli-and-desktop.md) too.
- A picture of the window, light and dark, makes a change to it much quicker to review.

## The license of what you send

Your contribution is under the license of this project, [GPL-3.0-or-later](LICENSE). By sending it, you also allow its use in [acton-ai](https://github.com/Govcraft/acton-ai) under the [MIT license](https://github.com/Govcraft/acton-ai/blob/main/LICENSE-MIT). Code that starts in the window often turns out to be useful to the `acton-ai` command too, and without this we could not move yours there.
