# Security

The app runs what a model asks for, on your machine, so a way around its questions or its sandbox matters to us.

## Report a problem

[Report it privately on GitHub](https://github.com/Govcraft/acton-ai-desktop/security/advisories/new). Please don't open a public issue for it. Say which version you have (`acton-ai-desktop --version`) or which commit you built, which system you are on, and what to do to see it.

These are the kind of thing to report privately:

- a tool that changes a file or runs a command without the question the app promises, or with other content than the question showed
- a way out of the sandbox where the header says "sandbox on"
- a file in a cloned project, or text in an answer or a tool's result, that makes the app do something nobody agreed to
- a key, a token or a ChatGPT sign-in that ends up in a log, a record, a saved chat or a request it does not belong in

If the fault is in [acton-ai](https://github.com/Govcraft/acton-ai), the engine under the app, report it here all the same.

## What is fixed

The app is an early version. Fixes go to `main`, and older versions get none.

## What the app does not protect you from

These are known limits. The [guide](docs/guide.md#tools) says more about each:

- An MCP server you name in your setup is a program with your own rights. The sandbox does not hold it.
- A command you type yourself with `!` runs as you, outside the sandbox.
- Where the system can't keep a command's writes inside the folder, the header says "sandbox partial" or "sandbox off".
- A project's `AGENTS.md`, skills and agents are used only after you have read them and said yes. After that the model follows them.
