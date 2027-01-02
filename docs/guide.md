# Guide

How to use Acton AI Desktop, screen by screen. [The command and the app, feature by feature](cli-and-desktop.md) lists the same features beside their commands in `acton-ai chat`. [ARCHITECTURE.md](../ARCHITECTURE.md) says how the app is built.

The pictures are of the running app, with a scripted model and an invented project. Their figures measure nothing.

- [Run it](#run-it)
- [Which model answers](#which-model-answers)
- [Choose a first model](#choose-a-first-model)
- [Change the model and the effort](#change-the-model-and-the-effort)
- [When the model proposes a setting](#when-the-model-proposes-a-setting)
- [See and change the settings](#see-and-change-the-settings)
- [Sign in with ChatGPT](#sign-in-with-chatgpt)
- [When you look away](#when-you-look-away)
- [Checking an answer](#checking-an-answer)
- [Asking the kept questions](#asking-the-kept-questions)
- [Saved chats](#saved-chats)
- [Tools](#tools)
  - [A plan first](#a-plan-first)
  - [Web search](#web-search)
  - [MCP servers](#mcp-servers)
  - [Skills](#skills)
  - [Agents](#agents)
  - [Projects](#projects)
  - [Files and pictures in a message](#files-and-pictures-in-a-message)
  - [Pictures in an answer](#pictures-in-an-answer)
  - [Code in an answer](#code-in-an-answer)
  - [Your own commands](#your-own-commands)
  - [Your own instructions](#your-own-instructions)
  - [Instructions from AGENTS.md](#instructions-from-agentsmd)
  - [What is remembered about a project](#what-is-remembered-about-a-project)

## Run it

```bash
cargo run
```

<picture>
  <source media="(prefers-color-scheme: light)" srcset="screenshots/turn-light.png">
  <img src="screenshots/turn-dark.png" alt="A finished turn: two files read, one edit marked as allowed by you, the answer, and under it one line with 3 tool calls, 1 you approved, the model, 9.3 seconds and the tokens in and out. Below are the buttons Ask again, What the model was sent and Check this answer.">
</picture>

Type a question and press `Enter`. `Shift Enter` makes a new line and `Esc` closes what is open, such as the list of models, a question or a page, one with each press. With nothing open it stops the turn in flight. `Ctrl+N` starts a new chat, `Ctrl+M` opens the list of models and `Ctrl+,` opens the settings. `Page Up` and `Page Down` go through what is open: a page, the list of models, or the file a question is about, which they do from the message box too. **Help** in the side column, or `F1`, lists the keys and what you can do in the chat you have open.

**Copy**, at the right of the line under an answer, puts the whole answer on the clipboard as Markdown. A code block has a **Copy** of its own that takes only the code. The button says for two seconds that it was done.

Under the last turn is a button for another try. **Try again** is there when the turn was stopped or failed, when the chat was closed while it ran, or when the app was killed or crashed under it. The question is not asked a second time: the model takes up from what its tools had done, and the new answer comes under the earlier try, which stays. **Ask again** is there when the question was answered, and asks it once more as a new turn. You can choose another model first. What you have typed in the message box stays there.

You can type the next message while the model works. `Enter` puts it in line above the message box. The model reads it at its next step: once the tools it called have returned, before it goes on. It then stands in the answer at the place where the model got it. If the model calls no more tools, the message goes when the answer has ended or you have stopped it. Several keep the order you wrote them in. A command with `!` can be one of them. It waits for the end of the answer, and so does what you send after it.

- **Take back** puts a message that waits in the message box again, to change it or drop it. `Up` in the empty box takes back the last one. One that is on its way to the model can no longer be taken back.
- After an answer that failed, the messages stay where they are, since the next one would likely fail too. **Send**, or `Enter` in the empty box, sends the first, and the rest follow once it is answered.
- If you pick another model meanwhile, they go to that model, after it has taken over.
- Messages that wait stay with their chat. Open another chat, and they still go when their turn comes. Close the app, and they no longer wait: their text is in the message box when you open that chat again.

`Up` in the first line of the box brings back what you sent earlier in this chat, one message at a time, and `Down` goes the other way, back to what you were writing. It works for a chat you open again too, also for messages that are not part of it any more because you went back to an earlier one.

`Ctrl+R` finds a message by some letters of it. A field opens over the message box, and the newest message that has the letters is shown above it. `Up`, or `Ctrl+R` again, goes to an older one, and `Down` to a newer one. `Enter` puts it in the message box, where you can change it before you send it, and `Esc` goes back to what you were writing. When you take a message while the box holds one you had not sent, `Up` brings that one back.

- The messages of this chat come first, then those of your other saved chats, the chat used last first. A message from another chat says which one.
- The other chats are those of the same folder and those without one, at most the 50 used last. A chat you last opened before the app kept what you type is searched once you have opened it again.

A message that starts with `!` is a command of your own, such as `!git status`. See "Your own commands" below.

### Which model answers

The app reads the same kind of file as the `acton-ai` command and uses the first of these that exists:

1. its own file, `acton-ai-desktop/config.toml` in your configuration folder (`~/.config` on Linux)
2. the `acton-ai` command's file, `acton-ai/config.toml` in your configuration folder

So if the command is set up, the app works at once, and the app's own file is the way to give it a different model.

The command also reads an `acton-ai.toml` in the folder it is started in. The app does not. A setup names the server your conversation is sent to, switches the sandbox, and can list tools that run without a question. A folder you open, such as a cloned repository, must not decide any of that for you. When the app finds such a file it leaves it unread and says so in the row under the input box. To use one that is yours, copy it to the app's own file.
 The app only reads these files, and takes the providers and the spend cap from them. A cap in the command's file stays in force. If that cap keeps its spending in a ledger file, the app does not start a model from the command's file, because it would have to write to the command's ledger: give the app a file of its own for that. The row under the input box names the model and the file in use.

With neither file, the app asks you to choose a model and writes its own file for you: see "Choose a first model" below. To write it yourself, a file like this is enough:

```toml
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:11434"
```

The window opens at once and says "Loading the model" until the engine has started, which can take a while when a local server loads its model first. With a file the engine cannot use, the app still opens and says what is wrong and where it looked.

### Choose a first model

When nothing is set up, the first screen lists what you can use, and **Use** beside a model writes the app's own setup file and starts the chat.

- **On this machine** are the models of your Ollama server, with their sizes. The app asks the server that `OLLAMA_HOST` names, or the usual address. After you start Ollama or pull a model, **Look again** asks once more.
- **With an API key** are Anthropic's models and a field for the name of an OpenAI model. Each is there when the app was started with that provider's key, in `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`. The app never shows a key and never writes one: the setup file names the variable. An app started from a menu often does not get the variables of your terminal, and the page says so when a key is missing.
- **A server of your own** is any server that speaks OpenAI's API, by its address, such as `http://localhost:8080/v1`. **List its models** asks it, without a key. If it has no list to give, you type the model's name. If it wants a key, you write the file yourself, with `type = "openai-compatible"` and `api_key_env` for the variable that holds the key.
- **ChatGPT plan** needs no file. See "Sign in with ChatGPT" below.

When a setup file is there and the app can't start a model from it, the first screen says what is wrong and what to write. **Open the file** opens it in your editor, and **Try again** starts once more with the same model and the same chat after you have saved it.

The choice goes to the app's own file and never to the one of the `acton-ai` command. A file that is there is never written over.

The engine tells the model today's date, so a question about dates is answered from the day you ask it. `date_in_prompt = false` under `[defaults]` in your setup keeps the date out, as it does for the `acton-ai` command.

### Change the model and the effort

The row under the message box always says which model answers your next message, with what reasoning effort, and where your chat is sent: "this machine", or the name of the service. When two providers of your setup have a model of the same name, the one that answers is named too: "qwen3 from local". That first part is a button. It opens one list of every model you can use: each provider of your setup file with all of its models, and the models of your ChatGPT plan once you are signed in. Before you sign in, the list says that signing in adds your plan's models. OpenAI lists them for each account, so they cannot be shown earlier.

The list also says how much each model reads at once: "context of 200,000 tokens". The instructions, the chat and the answer share it. Look there before you give a long chat to a smaller model, because what does not fit is summarized or left out. "context not known, taken as" and a number means that nothing says how large it is, so the app goes by a careful size. You can set the right one in **Settings**, and the list follows. A plan model that has not been started yet shows no size.

Once the model has been asked, the row also says how full the chat is: "41% context" is how much of the room the model has for the chat was taken when it was last asked. The figure moves while a turn works. "context full" means that the chat is larger than that room, and the oldest of it is summarized or left out. A click opens **What the model was sent**. After you pick another model the figure is gone until that one has been asked, because its room is another. It is an estimate, and there is none for a model whose window is not known: give that one a `context_window_tokens` in the setup file.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="screenshots/models-light.png">
  <img src="screenshots/models-dark.png" alt="The list of models open above the message box. It has two models of the setup with the size of their context, what this run has spent, a line about signing in with ChatGPT, and the effort levels.">
</picture>

"Use" hands the chat to another model. The chat stays, and all of it goes to that model with your next message. A pick made while an answer is arriving takes effect after that answer. A model the engine was not started with, such as a plan model right after you signed in, needs the engine to start again, and the chat is carried over. Picked while an answer is arriving, such a model's line says "takes over after this answer", and it does. "Cancel" beside it takes the pick back. If the model cannot take over when the answer ends, for example because you signed out meanwhile, a line above the message box says why. Each turn's receipt names the model that answered it.

The whole chat is sent to whichever model answers next. So before a chat with messages in it goes to a service it has not been sent to, the window asks: from a model on this machine to a hosted one, and from one service to another. Only a model at an address of this machine itself counts as "this machine". A machine on your network is named by its address.

The window also asks when the chat would lose something with the next model:

- The next model does not take the effort or the temperature you gave the chat. When you go on, the chat goes by the settings again for that.
- The chat is longer than what the next model reads at once, so its oldest turns would be summarized or left out. The question names both sizes, as far as the engine knows them.

A provider can have more models than its main one. Each gets a table of its own in the setup file, and takes the address and the key over from the provider:

```toml
[providers.claude]
type = "anthropic"
model = "claude-sonnet-5-5"
api_key_env = "ANTHROPIC_API_KEY"

[providers.claude.models."claude-opus-5-5"]
```

The list shows them after the main model, and **Settings** has a price and a temperature for each. Its name there, and in `default_provider` or under `[budget]`, is `claude/claude-opus-5-5`.

You don't have to write such a table yourself. Each time you open the list, the app asks your providers which models they have, and says how many more there are than the list shows. **Show** beside a provider lists them, with a field to find one by name. **Use** gets the model ready and hands the chat to it, without a new start. The provider's address and key are used for it, as for the main model.

- When your setup is the app's own file, a model you use is written to it, and is in the list at the next start. The app only reads the file of the `acton-ai` command. When that is your setup, the app remembers the last model you used and gets it ready again at each start and in each new chat. The window opens without waiting for it, and what you send meanwhile goes to it once it is there. If it can't be used, the window says why, and the model of your setup answers. If that one runs somewhere this chat has not been sent, you are asked first. To have more than one such model in the list, add their tables to that file yourself.
- If a provider does not say which models it has, the list says why. A list it gave earlier stays, with its age.
- If a model is not on the list, type or paste its name into the same field and press **Use** or Enter. A provider with no list has **Type a name** in place of **Show**. The name goes to the provider as you typed it. If the provider gave a list without that name, the app says that it may refuse the model.
- If the engine can't use a model, the list says why and the chat stays with the model it has. Under a cap in dollars, for example, a model needs a price first.

The effort is picked in the same list and goes out with your next message. "the model's own" sends none, which leaves it to the model. When your setup file sets a `reasoning_effort` for the provider, that is what goes out instead, and the button and the row name it: "the setup file's: medium". The list shows the levels the engine knows for the model: the makers' own for Anthropic and OpenAI, and what the server says for Ollama. For any other model it shows all seven. A model that takes no effort is sent none, and the list says so. If you picked a level that the next model lacks, the window asks before the chat goes to that model, and the chat then goes by the settings again. If a model refuses a level all the same, the answer fails with the reason, which the list shows beside the levels so you can pick another.

A spend cap in your setup file is kept. It counts dollars and a plan has no prices, so under such a cap alone the plan's models are listed and cannot be picked, and the list names the file. They can be picked once the ChatGPT sign-in has a cap in tokens as well. Only you change a cap, under **Settings**.

What has no price can be capped in tokens instead. One cap holds everything that uses your ChatGPT sign-in, and a provider can have one of its own:

```toml
[budget]
chatgpt_tokens = 2000000

[budget.provider_tokens]
local = 500000
```

The engine counts what the provider is sent and what it writes, and refuses its next request once the count has reached the cap. The app shows the engine's count and keeps none of its own: each receipt ends with where the count stood after its turn, such as "412,300 of 2,000,000 tokens used", and the provider's line in the list of models says the same. Some servers do not say what a request used. The engine then estimates it, and the count reads "about 412,300 of 2,000,000 tokens used" from there on.

- `chatgpt_tokens` counts every model that uses the sign-in together: the models of your plan's list and any provider with `type = "chatgpt"` in your file. Their lines and their receipts then read "412,300 of 2,000,000 tokens used on your ChatGPT sign-in". While nobody is signed in and no provider of the file uses the sign-in, there is nothing to count, and the cap says so under **Settings**.
- A cap under `[budget.provider_tokens]` covers only the provider it names, with all of its models together. To cap one of several models, name it: `"claude/claude-opus-5-5" = 500000`. On a ChatGPT provider of your file it leaves the models of your plan's list free, and the list says so. Where a provider has both caps, its line shows the one it reaches first.
- `[budget.providers]` caps what one provider may spend in dollars, again with all of its models together. Its line then says where it stands: "$0.42 of the $2.00 cap on it used".
- The count lasts as long as whatever keeps it. When the file names a `ledger` under `[budget]`, the count is kept there across chats and restarts and never starts again by itself. Without one the app keeps it for as long as it runs: a new chat, another model and another folder all go on from the same count, and closing the app starts it again. The list says which of the two holds.
- The cap counts tokens, not what OpenAI counts against your plan, and a plan has limits of its own.

**Near a cap, a chat waits.** What a request costs is known when it has ended. So while others are on their way, a request that could cross a cap together with them waits until they have ended, and then goes out by itself. It does so in every chat, whether you look at it or not. The others can be of another chat, in this folder or in another, of a turn that is run again, or of a kept question. Where the answer goes it says "Waits for other requests to finish. Together they could cross the cap.", and the chat's row in the list says "Waits near a cap". `Esc` ends the wait like any other work. A request is refused only once the cap is reached. With a `ledger` it is the same, with two differences. A request that would not fit under the cap on its own is refused too. And a request you stop counts the most it could have cost, because nobody knows what the provider bills for it.

**What a chat costs.** Where a provider has a price, the app shows dollars. You give the prices, under **price** on the settings page or in your setup file, and the arithmetic is the engine's: the app works out no price itself.

```toml
[providers.claude.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0
```

- Each receipt says what its answer cost, after its tokens: "38s · 14,210 in, 1,932 out · $0.0421". That is the answer's own cost, not the chat's. Less than a dollar is given to a hundredth of a cent, and less than that reads "under $0.0001".
- What this run has spent stands once under the models in the list, and on the line of the spend cap on the settings page: "$0.42 spent in this run, at the setup's prices." It goes on across chats, models and folders, and closing the app starts it again.
- With a spend cap in the file, the figure is what the cap counts: "$0.42 of the $5.00 spend cap used." Each receipt then ends with where the cap stood after its turn, and says when the cap is reached. A total is put on a receipt only against a cap, where it says that it is one.
- A model on this machine, the models of a ChatGPT plan and the model built into the app show no dollars. They have no price and miss none. When one of them has answered in a run that also spent money, the run's figure says that such a model adds nothing to it.
- A service without a price never shows as costing nothing. The settings page names it on the line of the spend cap, and the first receipt of a chat it answers says "no price in the setup, so what it cost is not known". Later receipts of that chat do not repeat it. **Set a price** on the settings page ends it.
- Some servers do not say what a request used. The engine then estimates it, and the run's figure reads "about" from there on. The receipt of such an answer says "cost not reported", not that it cost nothing.
- Where the file names other providers to try when the first cannot answer (`failover`), a receipt counts each request at the prices of the provider that took it. That comes from the record of the turn, so a chat without records shows no dollars there. When one of them has no price, the receipt names no figure, because the rest would be less than the answer cost. When one of them did not say what it used, the receipt names the rest as "at least $0.02". What agents used for the turn is in the tokens and the cost of its receipt, which names their part: "of that, agents 9,000 in, 400 out". Without a record, or when an agent was cut short, nobody can add it up, and the receipt says that it is without what its agents used.
- When the connection is lost in the middle of an answer, what had arrived is taken away and the answer starts over. The same provider is asked again, and then the next one, where the file names one. The provider may charge for the request that broke off and did not say what it used. So the receipt says "at least $0.02" when the model has a price. The tokens are a least then too: "at least 14,210 in, 1,932 out".
- When another provider takes over like that, a line under the first answer it is true of says which one did not answer, why, and which model did. It is not repeated while that stays so. Every such answer names both: "small instead of large". The row under the message box says who answers for now, and where when that is another place, until the model you chose answers again.
- A turn saved with a chat keeps what its answer cost, so a chat you open again shows the same receipts.
- Under an answer that you stopped, that failed or that broke off otherwise, the line says how it ended, how long it ran, how many tools it called, which model was asked and which turn it was. When a request of that turn reported what it used, the line has that too, as "at least 14,210 in, 1,932 out" and "at least $0.02": the request that broke off reports nothing, so the turn took more. When no request reported anything, the line says "tokens not known". The figures come from the record of the turn and are saved with the chat.
- Under an answer that the token limit ended (`max_tokens` in the setup), a line says that it is not complete. The line is saved with the chat. When the limit cut off a tool call, the call does not run. The model is asked for a shorter one, and if that does not help the turn fails and says why.

The model and the effort you pick belong to the chat that is open, and are saved with it. When you open the chat again, it has its own again, whatever you picked in other chats meanwhile. A new chat starts with the model and the effort you picked last, also after a restart of the app, and keeps them from then on. A chat that was saved before the app did this has the last pick once more, and keeps that.

If your setup file does not have a chat's model any more, the app does not choose another one for it. The chat opens, and the window says which model is missing and which one you picked last stands in for it. If that one runs on this machine, it answers what you send. If it runs anywhere else, what you send waits until you say whether the chat may go there. With **Stay with** that model, or a pick of another one, the chat has that model from then on. Until then it keeps the one it had, and has it again if your setup file gets it back.

### When the model proposes a setting

A model that has tools can look up its settings, which changes nothing and asks nothing. It can also propose another **effort** or another **temperature** for itself. The proposal is a box in the answer that shows the value now, the value proposed and, apart from the app's own words, the reason the model gave. A long reason shows its start and its end, and **Show all** has the rest. The model's turn waits until you answer:

- **Use in this chat** makes the change from your next message on. The chat keeps it, also when you open it again, and no other chat has it. New chats start with the effort you picked last under the message box, and with the temperature of your settings.
- **Save to the app's file** is there for a temperature, when the engine was started from the app's own file. It then counts in every chat that has no temperature of its own. An effort is never saved from here.
- **Leave it as it is** changes nothing. The same value is not proposed again until you have sent another message.
- **Leave it and say why** opens a field on the box for why not, or what to do instead. Nothing changes, and what you write goes to the model as your next message, in the same turn. `Enter` there sends it and `Esc` goes back to the buttons.

While a chat has a temperature of its own, the line under the message box names it, and a change to the temperature on the settings page is not felt in that chat. **Go by the settings again**, in the list of models, takes it away. The models of a ChatGPT plan take no temperature. When one is to answer in such a chat, the line and the list say before you send that it would refuse.

Only the box's own buttons and that field answer. `Enter` in the message box never does, and the buttons take no click in the first moment, so that a box that appears under your pointer is not answered by accident. `Esc` or **Stop** takes the proposal away with the turn, and nothing is changed.

The model can propose nothing else. For any other setting it is told where in the window you change it yourself. If your setup file lists the tools that may run (`[tool_policy] allow`), that list decides: the model has this tool only if the list names `acton_settings`.

### See and change the settings

**Settings**, at the foot of the sidebar, shows what the engine runs on. **Done** or `Esc` goes back to the chat. In a field `Esc` closes the field first. A value you typed and did not use is still in its field when you come back, and until then **Settings** has a dot. An answer that is arriving keeps arriving meanwhile, and the page says what the chat is doing. When the model asks whether a tool may run, nothing goes on until you answer, so the page says so in a box at its top that stays there however far you scroll. A click on the box goes back to the chat, where the question is.

- The page shows one section at a time. Their names stay under the page's name while the page scrolls, and so does **Find a setting**, which looks through the settings of every section by name, provider, sentence or value. `Esc` clears what you looked for first.
- A dot at a section's name means that something you typed there is not used yet, or that a change there waits for you. `Esc` closes only what is on the screen, so it is still there when you come back.
- **Setup file** names the file and whose it is. The file of the `acton-ai` command is read only where the app has none of its own, and never written to. **Open the file** opens it in your editor, and **Show in its folder** shows where it is.
- The settings come first, under the engine's own headings: **Model**, **Safety**, **Context** and **Chat**. After them come **Tools**, **Instructions**, **Memory** and **Setup file**. Each setting has its name, its value, a sentence on what it does and where the value came from: the app's own file, the `acton-ai` command's file, the default, this run, or an environment variable. When the next start will have something else, the line says what. The list, the names and the wording are the engine's own, not a second reading of the file. A key or token is never shown: the engine says only whether one is set. A setting that each provider has is explained once, with a line for each provider and model.
- A few lines have a sentence of the app's own, where the window does not go by the setting. The provider and the effort picked under the message box are named when they differ, and both lines have **Choose**, which opens that list. The approval line says what the window does now: it asks before each change, or refuses every change. A setting that says `auto` is not followed, whatever set it. The sandbox line says what the tools really have in this chat. The line for `AGENTS.md` says that you are asked first. The other settings of the `acton-ai` command are listed and said not to be used.
- **Changes in this run**, in the same section as the setup file, lists each change the engine makes to a setting while it runs: the key, what it held and holds now, whether the change was saved to the file or lasts for this run, who asked for it, and when.

A setting that can be changed on the page has **Change** on its line, which opens a field or a few choices. Some count from your next message:

- a model's temperature, and what a provider's tokens cost
- a model's context window (**window**), and whether older messages are summed up as it fills (**summaries**)
- how many rounds of tools a turn may take (**tool rounds**)
- a cap in tokens or in dollars, and whether you are asked before a change

The others are read when a chat is opened: the longest answer a model may give (**answer limit**), whether it is told **today's date**, the room for **turn records**, whether copies of changed files are kept and in how much room (**file copies**, **copies limit**), notifications (**notify**), and whether a web search looks for **latest releases**. A change to one of those counts in the next chat you open while nothing is at work and no results wait, and from the app's next start, and the page says so while the open chats go on without it. It can only be saved, so it is offered when the engine was started from the app's own file.

How long a change lasts is yours to pick:

- **Save to the app's file** writes it to the app's own setup file as well, so that it stays. `Enter` in the field does the same. The button is there only when the engine was started from that file. Where it is missing, `Enter` uses the value for now. The file of the `acton-ai` command is never written to.
- **Use for now** keeps it until you close the app, in every chat you open meanwhile, and writes nothing. It counts in every folder you have open, and in those you open later. A model the engine was not started with and a change that only the next start reads need another start of the engine, which can end it sooner. The list of models says so while a cap on your ChatGPT sign-in is set this way.
- **Back to what it was** ends a change you used for now. If the file was edited meanwhile, the setting gets what the file says now, unless that is looser. **Back to the default** takes a value out of the app's own file, so that the default counts again.
- A value that is not a number, or is outside the range the engine lists for the setting, is not sent. The line says why, and the field stays so that you can put it right.
- If the engine does not answer a change within five seconds, the line says that it is not known whether the change was made. The value on the line above is what the engine holds.
- The temperature of a model that does not answer now can be changed too. It counts once you pick that model.

A cap can be set and changed here too, in dollars for everything or for one provider, and in tokens for one provider or for the ChatGPT sign-in. Where there is none yet, the button says **Set a cap**. A cap in tokens takes a whole number above zero, and commas are fine: `2,000,000`. A cap in dollars takes an amount above zero: `5`, `$12.50` or `1,250.00`. A comma sets thousands apart there, so `5,00` is not taken.

- A first cap counts at once, and so does what was used before it: in this chat, and in your earlier chats since the app was started. A cap in dollars is counted with prices, so every provider of your setup needs a price or a cap in tokens first. Without one the engine refuses the cap and says which provider it is. The models of a ChatGPT plan have no price, so they need the cap on the sign-in. A cap in tokens needs no price.
- A lower cap is changed at once, and the count in the list of models and the dollars on the page are against the new cap. A cap put below what this run has already used says on its line that it is reached and that the model's next message is refused.
- A higher cap is held by the engine until you agree to it. The line shows what the change means in the engine's own sentences and what to type, with a field, **Go ahead** and **Leave it as it is**. Nothing is changed until you have typed it. What you type goes to the engine as you typed it, and the engine decides. The app never fills the field in and never checks it. The same goes for a cap saved to the file above the one the file has.
- **Take the cap away** takes a cap out of the app's own file. More can be used without it, so the engine holds that too until you have typed what it asks for. It counts at once: a message the cap refused can be sent again. If the cap is the only one and `[budget]` has another key, such as `allow_unpriced`, the engine refuses and the line says why: take the whole section out in the file then. A cap you used for now has **Back to what it was** instead.
- If what you typed is not what the engine asked for, nothing is changed and the engine drops the change. The field for the value comes back so that you can ask again.
- A change that waits for you is given back to the engine when you leave it, ask for another change or close the settings. The engine then goes ahead with it for nobody.
- When a cap refuses a message, **Change the cap** under it opens the settings at that cap, whichever of them it was.
- A message that failed for another reason has a button for what may put it right, where the window can do that: **Sign in with ChatGPT**, **Pick another model**, **Allow more repeats**, which opens that setting, or **Start a new chat** once the chat no longer fits the model. None of them sends the message again. **Try again** does. When the failure came before anything was sent, a line says so: that try cost nothing.
- What the engine asks you to type is shown on the page and nowhere else. It is not in the chat, in a saved chat or in a log, so a model cannot read it.

A **price** is two amounts, in dollars for a million tokens: one for input and one for output. Where a provider has none yet, the button says **Set a price**. Zero is a price, and the amounts are written like a cap in dollars.

- The engine counts everything used since the app was started once more, at the new price, so the run's figure and the count against a spend cap change at once. A receipt keeps what its answer cost when it came.
- Under a cap in dollars, a price that goes down would leave more room, so the engine holds it until you have typed what it asks for, as it does for a higher cap.
- Prices for cached input that your setup file gives stay as they are when you change the price.
- **Take the price away** takes the whole price out of the app's own file, with what it says of cached input. Where a cap in dollars needs the price, the engine refuses and says why.

**approval**, under **Safety**, is what happens when the model asks for a tool that can change something. **Change** on its line opens two choices, each with **Save to the app's file** and **Use for now**:

- `deny` refuses every such call without asking you. It counts at once, from the next call. A question that is already on screen stays yours to answer, and your yes to it still counts. The header then says "refuses changes".
- `ask` shows you each change and waits. Going from `deny` back to `ask` loosens what holds the model back, so the engine holds it until you have typed what it asks for, as it does for a higher cap.
- `auto` is not offered. The window never changes anything without asking. If something else sets `auto` in the engine, the window still asks, and the line says so.
- A changed rule ends every "Always allow this tool" you gave before, so `ask` asks again.
- Saved, the choice is written to the app's own file, and the window starts with it from then on. Saved as `deny`, every change is refused at each start until you change it back on this page or in the file. Used for now, the line says what the next start will have.
- The choice is not offered when the model has no tools in this chat.
- Where your setup lists the tools that may run under `[tool_policy]`, deny comes before the list: the listed tools are refused too, from the next call on. Going back to ask goes back to the list. That also holds for a chat that was opened with deny in the file.

A cap or a price of the `acton-ai` command's file is not taken away here, since the app never writes to that file. Take it out there, or with the command.

The model and the effort are picked under the message box, as above. Everything else is changed in the setup file.

You can edit the setup file while the app runs, the app's own or the `acton-ai` command's. It is looked at every two seconds:

- A temperature, an effort, a price, a stricter cap, a rule of `deny`, the sizes under `[context]` and how many rounds of tools a turn may take count from your next message. The page lists each under "Changes in this run", as made by an edit to the file.
- What loosens something, such as a higher cap, is not taken, because the app can't tell who made the edit. The page names it and says what it would mean. Change it on the page, or open another chat while nothing is at work and no results wait, which starts with the file as it is then.
- Everything else counts when you open another chat while nothing is at work and no results wait, or start the app again, and the page names it.
- A file that can't be used changes nothing, and the page says why.

The app starts the engine with the parts of the file a chat uses: the providers, the default provider, the context, the cap, the sandbox, the rules for tools, the MCP servers, the web search, the skills, and four keys under `[defaults]`. One is whether the model is told the date (`date_in_prompt`). The others are the limits of a turn: how many times a turn may call tools (`max_tool_rounds`, 200 where the file says nothing), how many times in a row it may repeat itself before it is stopped (`max_repeated_rounds`), and how long one tool may take (`tool_timeout_secs`). It also reads whether you want `AGENTS.md` files used, and your own instructions. The engine never sees the rest of the file, so a setting from the rest reads as the engine's default on this page. The models of a ChatGPT plan are not listed, and the MCP servers, the skills and the `AGENTS.md` files have sections of the app's own: see "MCP servers", "Skills" and "Instructions from AGENTS.md" below.

### Sign in with ChatGPT

If you have a ChatGPT Plus or Pro plan, the app can answer with your plan's models, and needs no key and no setup file. OpenAI offers this to open-source apps that run on your own machine.

The panel "ChatGPT plan" is on the first screen when no model is set up, and at the foot of the sidebar in the chat. There it is one line that says how the sign-in stands. A click opens the rest, and it opens by itself while you sign in or when there is something to read. "Sign in with ChatGPT" asks your system to open OpenAI's sign-in page in your browser, and the window says "Finish in your browser" with a running time until you have approved there. The app cannot see whether a browser really showed the page, so "Copy the address" is always there to open it yourself. "Cancel" gives the attempt up at once.

Once you are signed in, the models your plan offers this app join the list of models under the message box, described above. On the first screen, when no model is set up, the panel lists them itself. What you ask counts against your plan's limits, which "See your usage" opens. The models of your setup stay in the list after you sign out or your session ends, so a chat on a plan model always has a way on.

"Sign out" ends the session at OpenAI as well as on this machine, and the app goes back to your setup's model at its next start. If you sign in again before closing the app, it remembers your plan model again.

A few things to know:

- The app signs in under its own name, "Acton AI Desktop", and keeps its sign-in in `acton-ai-desktop/chatgpt` in your configuration folder, in files only you can read. Signing in here does not sign the `acton-ai` command in, or out.
- Your setup file still gives the rules when your plan answers: its sandbox, its tool rules and its spend cap. A cap counts dollars and a plan has no prices, so the engine refuses to start a plan model under that cap alone. The app shows that refusal and which file to change. A cap in tokens on the ChatGPT sign-in is the cap for a plan: see "Change the model and the effort" above.
- A provider with `type = "chatgpt"` in your setup file uses the same sign-in.
- No built-in tool reads or writes a ChatGPT sign-in, whichever model answers and whether or not anybody is signed in. That covers the app's own sign-in folder and the `acton-ai` command's (`acton-ai/chatgpt` in your configuration folder). An MCP server of your setup is a program of its own, and nothing here keeps it from a file you can read yourself.
  - In a folder that has a sign-in somewhere inside it, such as your home folder or your configuration folder, the tools work and the sign-in's folder is closed to them. With the sandbox on, a command also cannot create or list entries directly in the folders that lead down to the sign-in. Where the sandbox cannot keep a command out, every shell command is asked about: the header says "asks about every command", and the question has no "Always allow this tool". A line under the header says which of the two it is.
  - The model's file tools also refuse the app's own folder, `acton-ai-desktop` in your data folder (`~/.local/share` on Linux), where your chats are, and the folder with your answers about the `AGENTS.md` files of projects, `acton-ai/agreed` in your configuration folder. A shell command can reach these two when the tools work in a folder that holds them, such as your home folder, or when the sandbox is off. A command you allow can then read or change what is there, and so can one that your setup lists to run without a question.
  - In a sign-in's own folder or the app's, or inside one, the model gets no tools. The header says "tools off: ChatGPT sign-ins or the app's own files are kept in this folder", and "Choose a folder" picks another.
  - A setup that lists tools to run without a question gets no tools in a folder with a sign-in inside it, because nobody would read a command before it runs.
- When you sign in again while a sign-in is still saved, to allow plan usage for one, the address of the sign-in page carries your email address as a hint of who you are, and no token. The app never logs the address. It hands it to your system's opener, and to the clipboard when you press "Copy the address".
- The model and the effort you picked last, which a new chat starts with, are kept in `acton-ai-desktop/answering.json` in your data folder (`~/.local/share` on Linux). What a chat has for itself is saved with the chat.

### When you look away

Start something long and go to another window. The app calls you back with a notification of your system when

- a question has waited three seconds for your answer and you are not there, or
- an answer, or a command you ran with `!`, took ten seconds or more and is over. One that you stopped is not told.

You are told once for each, and not at all while the app's window is the one in use. A click on the notification brings the window forward. Some Linux desktops mark the window instead, and there the notification stays until the desktop or you take it away.

The card of the open chat says how it stands: "Working", "Waits near a cap" (see [caps](#change-the-model-and-the-effort)), "Waits on you", and "Finished" or "Failed" when work ended since you were last there. The window's title has a mark for each: `…`, `?`, `✓` and `✗`. Chats that go on while you are in another one have the same in their row of the list. See [Saved chats](#saved-chats).

A notification has a few fixed words and the name of the chat's folder, never what you, the model or a tool wrote, because it can show on a locked screen. A chat in your home folder is not named.

`notify = false` under `[cli]` in the setup file turns the notifications off, as it does for the `acton-ai` command. A change to it counts from the next start of the app. The card and the title go on saying how the chat stands.

### Checking an answer

**Check this answer**, under the last question, opens a page with the answer and room for what a right one must have: words it contains or must not contain, an exact text, a pattern, JSON, and tools it must or must not have called. Each check says at once whether this answer passes it. **Earlier turn** goes to any other turn that has a record.

- **Ask the model to propose checks** has the model of the turn think of some. That is a request of its own and costs what a short question costs. What it proposes is added to the page for you to change or remove. Nothing is kept by itself. `suggestions = false` under `[cli]` in your setup file takes the button away.
- **Keep** adds the question with its checks to `cases.jsonl` in the chat's folder, or in the folder the app was started in when the chat has none. The page names the file. It is the file that `/case` of the `acton-ai` command writes to, and **Ask the kept questions** asks every question in it again: see [Asking the kept questions](#asking-the-kept-questions).
- When tools had worked in the chat before the question, the page lists their calls with how much each returned, and you choose whether the results go into the file. They can hold what was in your files, so read the file before you share it.
- An answer that misses a check can be kept too, to see when a later one gets it right.
- A turn in which you said something while the model worked cannot be kept, and the page says so. A chat without records, as with `record_chat = false`, has no such page.

**Run it again**, on the same page, asks the question of the turn up to 20 more times, with the messages and the prompt it was sent then. One answer says little about the next one, and this shows how steady it is.

**Compare with the chat as it is set now** asks it both ways, up to 10 times each: as the turn asked it, and with the model, the prompt and the settings the chat has now. So you can change something and see whether the answers get better.

- **See what it would do** starts nothing and asks no model. It says which model is asked and where, what the runs cost as far as that is known, what is left of your spend cap, what the tools may do, and where the runs can't be the same as the turn. The button that starts them stands below that, says when it can spend money, and lists what you agree to by pressing it.
- Each run works on a copy of the chat's folder, so your files stay as they are. A folder that is not in a git repository can't be copied, and the page says what that means.
- Each answer is held to the checks on the page, kept or not. The page then says how many passed and how little a few runs prove. The turn itself stands above the runs and is not counted. Without checks it says how many answers began the same way.
- When both ways are compared, the page first says what differs. **Show the change** has the lines of the prompt that went and the ones that came, such as those of an edited `AGENTS.md`. The results stand in two columns, and the page says whether the runs show a difference at all. An answer that was cut off at the token limit is in neither rate. A fact that was saved after the chat was opened is not in its prompt, so the runs don't have it, and a change to a skill can't be measured this way.
- The chat goes on meanwhile. A line over the message box says how far the runs are, and has **Stop**. They also go on while you are in another chat, and what they came to is there when you return. Going back in the chat, answering with another model or closing the app stops them, and the app asks before it closes.
- The runs are not saved with the chat. Each has a record in the `again` folder beside the chats, which goes when the chat is deleted.

### Asking the kept questions

**Kept questions**, in the side column, opens the page that asks them all again, to see after a change to a prompt or a model which answers are wrong now. Its name says how many the project keeps in its `cases.jsonl`. Where there are none yet, the page says how to keep the first one.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="screenshots/compare-light.png">
  <img src="screenshots/compare-dark.png" alt="The kept questions page after two models answered 12 questions 3 times each. A table has a row for each model: large-model passed 100.0% (76% to 100%), cost $0.1513 and took 1.4 seconds per answer. small-model passed 41.7% (19% to 68%), cost $0.0150 and took 0.5 seconds. Below it says that large-model passes more often than small-model, and that cost and time are for you to weigh.">
</picture>

- They are asked as the chat is set now: with its model, its prompt and its tools. What is remembered about the project, the date and skills from the app's own extra folders are left out. When your setup file has jobs, you choose between **As a chat** and each job, which answers with its own prompt, model and tools.
- **Compare models** has several models answer the same questions. They come from the list a chat picks from, each with an effort of its own, so one model can be there twice with two efforts.
- **See what it would do** starts nothing and asks no model. It says who is asked and how many answers that makes, what the last time cost, what is left of your spend cap, where the tools work and what is left out. Then the button that has the questions asked comes beside it and says when it can spend money. Both stay at the bottom of the page wherever it is scrolled to, and **Stop** takes their place while the questions are asked. When a question of the page has to be answered first, the words there say so, and **Go to that question** brings it into view.
- The tools of one model work in the project's folder itself. Where they can change files, **Tools work in** can be set to **A fresh copy for each answer**, so no answer finds what an earlier one did and your files stay as they are. Several models that are compared always work in copies then. A copy is made with git and leaves out the files git ignores, so the project has to be in a git repository. Folders outside the project and MCP servers are not copied, and the page names them. A call that would need your yes is refused, because nobody is asked, and the answer says so.
- The page fills while the answers come in, and **Stop** ends it. You can go on with the chat meanwhile. They go on while you are in another chat too, also in another folder. The sidebar then says "Asking in ~/ledger", and "Result in ~/ledger" once they are through, also when no chat is open there any more. A click opens the page. The result stays until you press **Clear the result**, ask again, or close the app. Answering with a model that needs another start of the engine, or closing the app, stops the rest. While models are compared the app asks before that, and says how many of them have a whole result by then.
- At the end the wrong answers stand first. Each opens to its text, what was wrong with it, and what the model was sent. An answer that never came because the provider failed is not a wrong one: it stands under **NOT JUDGED**.
- When the provider fails several times in a row, nothing more is sent to it for a while. The page says which provider that is, when one question tries it again, and which wait this is of how many. The side column says that it waits, and **Stop** ends it then too. After the last wait the rest is not sent: the page says how many answers that is and why, and names them "Not sent", apart from those that failed or could not be judged. A question that found no connection to a provider that had answered before is asked again, and has not failed.
- A provider that has not answered at all is not waited for, and one that refuses every question from the first is not asked the rest, because the name of the model, the address or the key is most likely wrong. The page gives what the provider said.
- With `failover` in your setup another provider can answer in place of the one that was asked. The page then says who that was and how many of the answers it gave, because the share that passed says nothing of the model alone then. Each such answer names who gave it. While models are compared no other answers for them, so a model whose provider fails goes without the answer.
- When nothing of an answer has come for a minute, the page names the question and says when the model's time for it is up. The model can still be thinking, and the line goes when the answer is in.
- The share that passed is that of the answers that could be judged, so an outage does not lower it. Beside it stands where it would most likely be with many more questions of the same kind, which is a wide range when there are few.
- The page compares with the time before, over the questions that could be judged both times, so an outage doesn't look like a worse model. It calls a change better or worse only when it is more than chance explains, which takes several questions.
- Models that are compared stand side by side in the order you picked: how many answers passed, what they cost and how long one took, counting only those that could be judged. Below that the page says which model passes more often than which, again only when it is more than chance. Where answers that could not be judged may be all that keeps a difference from showing, it says so, and two models that share no judged question are not compared. It names no best model. One that was stopped before its last answer, or never answered, stands apart and has no rate.
- When a model you compare would send the questions to a place this chat doesn't send to, the page asks you about that place first. Nothing is asked until you have said yes or left the model out.
- When your spend cap ends it, the questions that were not asked do not count as failed, and that time is not compared with later.
- The results are kept beside the app's chats, for each project, and are not removed by themselves.

### Saved chats

Each turn of a chat is saved when it ends: your question and the answer, as the engine holds them. While it runs, your question is saved, and each tool call as it begins and as it returns. If the app is killed or crashes then, the chat opens with the line "cut off when the app ended" under that turn. A call that had not returned says that it may have partly run, so look at what it was doing before you try again. The last words of the answer may be missing. When the system ends the app, because you log out, shut down or close the terminal it was started from, the answer is saved as far as you saw it, under the same line. A turn that you stopped, that failed, or that still ran when the chat was closed keeps what had arrived of the answer, and says which of these it was. With your next message the model is told that its answer broke off and what it had written, and it goes on with that only when you ask. When you try it again, the question stays there once, with every try under it. Nothing is saved for a chat in which nothing was said.

- The chats are in `acton-ai-desktop/chats.db` in your data folder (`~/.local/share` on Linux), a file only you can read. It is the engine's own session store, opened on a file of the app's: the `acton-ai` command's sessions are in another file and are never touched.
- A key the app uses for a model or for web search, and a token of your ChatGPT sign-in, is taken out of a turn before it is saved: `[redacted]` stands in its place. It is also taken out of what the model reads about a command you ran, and of what you write with a no. Any other secret stays as it is, because the app does not know it.
- Beside the chats, in the folder `turns`, is a record of each turn: what the model was sent, what its tools did and what came back, and how the turn ended. The keys and tokens named above are taken out, and everything else is there in full, so it can hold what was in your files. Only you can read it, and the model's file tools are kept out of it as they are kept out of the chats. The records of a chat go when the chat is deleted. **What the model was sent**, under the last question, reads them: it is there in a chat you open again, and **Earlier turn** goes back through the turns that have a record. The page also says where the record of its turn is, with buttons to copy the path and to show the file in its folder.
  - `record_chat = false` under `[cli]` in your setup file keeps no records. `record_chat_max_mb` says how much room all of them may take, 1024 MB unless you change it, and 0 is no limit. The app reads both when it starts the engine, and the oldest records make room for new ones. The `acton-ai` command goes by the same two keys and keeps its own records apart.
  - A line under the last turn says when older records had to go, or when one could not be kept. The turn itself is not affected.
- Before a tool writes or edits a file, a copy of the file as it was goes into the folder `kept` beside the chats, so that it can be put back. A copy is the file as it is, with any key that was in it: a cleaned one could not be put back. Only you can read the copies, the model's tools are kept out of them, and those of a chat go when the chat is deleted. What a command changes is not copied, and neither is a file of more than 5 MB.
  - `keep_changes = false` under `[cli]` in your setup file makes no copies. `keep_changes_max_mb` says how much room all of them may take, 200 MB unless you change it, and 0 is no limit. The oldest make room for new ones. The app reads both when it starts the engine, and the `acton-ai` command keeps its own copies apart by the same two keys.
  - **Go back**, at the head of a turn, shows the files the model's tools changed from that message on, and what would become of each. Nothing changes until you press the button that says what goes back: the files, the chat, or both. A file you or another program changed after the model stays, unless you mark it to go back too. **Undo** brings the files back as they were before you did it. When only the files go back, the model reads with your next message which of them are different now.
  - What commands and the tools of other programs changed is not undone. The card says how often the model used them, and names a turn whose changes nobody knows as such.
  - A file that goes back is written anew: it keeps its permissions, and not its owner, its access lists or its extended attributes. Another hard link to it keeps the newer content. A folder the model made stays. A program that writes to a file in the instant it goes back loses that write. After a crash in the middle of it, a file named `.acton-ai-turn_…` can be left beside yours, and you can delete it.
- What you type is kept with each saved chat as well, in the folder `typed` beside the chats, so that `Ctrl+R` can find it from another chat. It has each message as you sent it, `!` commands included, with the keys and tokens named above taken out. Only you can read it, the model's tools are kept out of it, and what you typed in a chat goes when the chat is deleted. What stands in a chat's message box and was not sent is kept there too, with the pictures beside it, for as long as it is not sent.
- **Go back** can take the chat itself back to before a message as well. It goes on from there under its own name, and the message is in the message box to be changed and sent again. Nothing is deleted: the chat as it was is kept as an earlier version, which the sidebar has under the chat, and the note over the message box has a button that opens it. An earlier version you go on with is a chat like any other from then on.
  - Undoing a going back brings files back, and not what was said. Where the chat had gone back too, the card says so and has a button that opens the earlier version. **Undo for files** in the line over the message box does the same from there, also when the chat has no message left. It is offered until you send something or press **OK**.
  - When the files stay as they are, the model reads with your next message which of them hold changes it does not see being made any more.
  - Your permissions given with "Always", your settings and the messages the up arrow brings back stay. The records of the turns stay with the earlier version. What the turns cost still counts.
  - The two versions share the messages before that point. When you delete one of them, the question says that the other one has some of the same messages and stays.
  - When the file of the chats does not answer, the app cannot know whether the chat went back. It then says so and opens the chat again as it is saved. If that does not work either, the reason is over the message box, with **Open it again** beside it. A message you send meanwhile is given back to you.
  - A chat that is not saved cannot go back. The files its tools changed cannot either.
- A chat keeps the folder its tools worked in when it was started.
- Closing the app right after an answer loses nothing: the app finishes saving before it quits, and gives up only after five seconds if something else keeps the file busy.
- When a newer version of the app changes how the chats are kept, it first copies them to a file beside `chats.db`, such as `chats.before-upgrade-from-9.db`, and tells you where the copy is. If the copy cannot be made, the chats are left as they are and nothing is saved until that is fixed. An older version of the app does not open chats that a newer one wrote: it says so and changes nothing.
- Two windows of the app can run at once on the same chats. A chat is written from one window at a time, and a chat that is open in any window is not deleted. The engine's store keeps track of that. An older version of the app kept a folder `chat-locks` beside the file for it, which nothing uses any more.
- A run on the scripted model, and a build with the `driver` feature, keep their chats only while they run and never open your file. A run against the stand-in for OpenAI keeps its chats in `chats-stand-in.db`, their records in `turns-stand-in`, their copies of files in `kept-stand-in` and what was typed in them in `typed-stand-in`.
- `ACTON_AI_DESKTOP_CHATS=/some/folder` keeps a run's chats in that folder instead, for a trial that should leave your own chats alone. What such a run remembers about projects is kept there too.

The sidebar lists the saved chats, the one used last first. Each is named by its title, or by how it begins until you give it one, and says when it was last used and the name of the folder its tools worked in.

- **Find a saved chat** is the field over the list. `F3` goes there. Each word you type has to be in the chat's title, or in the start of its first or its last question, in any order. An earlier version of a chat is found by itself. When the title does not show why a chat was found, its row has the part of the question. The up and down arrows go through what was found, `Enter` opens it, and `Esc` clears the field and then goes back to the message box. With the keyboard on a chat that was found, `Esc` clears the field first as well, so it does not stop an answer. What was said in between is not searched.
- **By keyboard** the list is one stop for `Tab`, however many chats it has. `Up` and `Down` go from chat to chat, `Left` and `Right` go to its **Open**, **Rename** and **Delete**, `Home` and `End` go to the first and the last chat, and `Enter` presses the button you are at. The earlier versions of the open chat, which stand over the list, are one stop of their own.
- **Open** goes on with a chat: the window reads it and the model has all of it again. The chat that was open stays saved.
- **New chat** starts one with nothing in it. It is saved with its first turn.
- **A chat goes on when you open another one.** The answer keeps arriving, tools and your own `!` command run on, and messages that wait are sent when their turn comes. Open the chat again and you see it as it is by then. Several chats can work at the same time, in one folder or in several. All of them count against the same caps.
- **The list says how each of them stands**: "Working", "Waits near a cap", "Waits on you", "Finished" or "Failed". The last two stay until you have opened the chat. A new chat that is not saved yet has a row at the top while it works.
- **A question waits for you in its own chat** and is never answered from another one. A line over the message box names that chat, and **Go to it** leads there. While the app's window is not in use you get a notification for a question, and when a chat has finished or failed.
- **Chats that work in the same folder can change the same files.** When another chat is at work in the folder while this one is, a line over the message box names it, once, until you press **OK** or that chat is done. A question about a tool that runs in the folder names it too. Nothing is locked, and nothing is refused for it.
- **Closing the app asks first when something still runs.** So does a model the engine was not started with, because the engine of the chat's folder starts again for it. A card names every chat in which something stops: the answer that is arriving, each tool that runs, your own `!` command, and questions nobody answered. It also names a chat in which a turn was run again and nobody has looked at the result yet, because that is not saved, and each folder whose kept questions are being asked or have a result. "Stay here" changes nothing, and everything goes on while the card is there. What had arrived of an answer is saved, and the text of messages that were waiting is in the message box of their chat.
- **What you have not sent stays with its chat.** Open another chat and its message box holds what you had written there, or nothing. The chat you left says "a message not sent yet" in its row, and "New chat •" says that a new chat you began is waiting. The pictures beside the box stay with their chat too. All of this is still there after the app was closed, or was killed: the message box says that what you had not sent is back. What you wrote in a new chat is in the first new chat after that. Two things are not kept once the app is closed: the keys and tokens named above, which are taken out, and pictures beyond 32 MB for one chat. The line over the message box says which, so that you can add them again. A chat that is not saved keeps nothing.
- **Choose a folder takes a new chat's words to the other folder.** A picture you dropped is still that picture, and a line under the box says which folder the other names behind an `@` now mean.
- **Rename** gives a chat a title. One that is longer than the store takes, 512 bytes, is refused and the sidebar says so. Saving an empty title takes the title away, and the chat is named by how it begins again.
- **Delete** asks first, and a deleted chat cannot be brought back. The keyboard then stands on **Keep**, so pressing `Enter` once more deletes nothing. When a message in it was not sent, the question says that it goes too. A chat that is open in any window of the app is not deleted. Its records and copies of files go with it. When something of them cannot be removed, the sidebar names each path with the reason, until you say OK, and **Copy the list** takes them along.
- A chat that another window of the app has open says so in its row: "open in another window". It is not opened in a second one: the sidebar says so and nothing changes. The list is read again when you come back to the window.
- **A saved chat is not sent anywhere new without a question.** The model that answers gets the whole chat with your next message. With each turn the app saves where it was answered. When you open a saved chat and the model that answers is not on this machine, the app asks first, in the same words as the model list, unless the chat's latest question was answered from that same place. A chat with no record of that, such as one saved by an earlier version, is always asked about. "Leave it closed" changes nothing. With a model on this machine there is no question.
- **A chat of another folder opens in its own folder.** The tools then work where the chat was started, with that folder's `AGENTS.md`, memory and questions, and a line above the message box says so: "This window now works in ledger, where this chat was started." The button beside it, "New chat in acton-ai", starts one in the folder the window came from. What works there goes on. The first chat of a folder takes a moment, because an engine starts for it: you stay where you are until the chat is there, and can go on meanwhile. When that start fails, a line says why, and nothing else has changed. When the model had no tools before, the line also says that they are on now. `--workspace` names the folder the window starts in, and opening a chat of another folder leaves it in the same way.
- **A chat can need an engine that its folder does not run**, when its model was added to the setup file since. The app starts that engine again when nothing is lost by it. When another chat is at work there, waits for your answer, or a result waits, a line names what is in the way, and the chat opens once that is done.
- When the folder a chat was started in can't be used, the app asks first. It says what is the matter with it: it is gone, it can't be read, or the path now leads somewhere else, and where. "Open it in acton-ai" goes on with the chat in the folder the window shows, and the chat's card then says so: "Started in ledger. Tools work in acton-ai." "Leave it closed" changes nothing.
- A saved chat comes back as the window showed it: each turn's tool calls with who allowed them and what they returned, how the turn ended, and its receipt. What a tool was given or returned is saved whole up to 16 KB. Past that its first 4 KB are saved, and the call says so when the chat is opened again. A chat saved by an earlier version comes back as its questions and answers. The model gets the earlier turns' tool calls and results back as well, so it can go on from what it read or ran.

To try the screens without an account, run the engine's stand-in for OpenAI, which lives on your machine and approves every sign-in as an account it makes up:

```bash
cargo run --example chatgpt_stand_in
```

It prints the line to start the app against it. It also runs a stand-in for a model on your machine and prints the lines that name it in the app's own setup file, so you can move a chat between that model and the plan's and see the window ask first. The app accepts a stand-in only at a port of your own machine, and with one named it never talks to OpenAI. A run against a stand-in keeps its sign-in in `acton-ai-desktop/chatgpt-stand-in` and its choice of model in `acton-ai-desktop/answering-stand-in.json`, so it never touches your real sign-in or your real choice.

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

`--help` lists the options and `--version` names the version. Both print and end without opening a window, and so does an option the app does not have, which is refused.

Started in your home folder or in `/`, the model gets no tools: a launcher starts the app there, and that is not you choosing the folder. The header says so and has a "Choose a folder" button, which starts a new chat with tools in the folder you pick. A folder you name yourself is used, your home folder too. See "Sign in with ChatGPT" for what then keeps a tool from a saved sign-in.

Each call is one line in the answer: the tool, what it was given, and how it went. Click the line to open the full arguments and result, and again to close it.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="screenshots/approval-light.png">
  <img src="screenshots/approval-dark.png" alt="The model has read two files and now wants to edit tests/test_refund.py. A box shows the three lines it would add, says that the sandbox is on, and asks: Allow edit_file to run this? The buttons are Allow once, Always allow this tool, Deny, and Deny and say why.">
</picture>

Before a tool writes a file, edits one or runs a command, the window shows what will run, where, and what the sandbox keeps in, and waits for you: "Allow once", "Always allow this tool" (until the app closes), "Deny" or "Deny and say why". Where every command is asked about, a command's question has no "Always allow this tool".

- A file edit is shown as the lines that go and the lines that come. A file write is shown as every line it writes, under a notice that it replaces the whole file.
- A long call is named once more beside the buttons, by its file for example, so you need not scroll up for it. When you have scrolled away from the question, a button at the end of the chat says that the chat waits on you and leads there.
- A long command or change shows its start and its end and says how much is between them. "Show all" shows the rest. A call of more than 200,000 bytes cannot be shown in full, so it is refused without a question, and its line says so. The result of a call is shortened in the same way, with its own "Show all".
- Characters that do not show, or that change the direction text reads in, are replaced by a visible mark.
- "Deny and say why" opens a field on the question itself for why not, or what to do instead: "use spaces, not tabs". `Enter` there or "Deny and send" says no and sends your words, which the model reads at once and goes on from. `Esc` or "Back" goes back to the buttons. The call's line then says "declined by you:" and your words, and opening it shows all of them. A chat you open again says the same.
- Nothing you type in the message box answers the question, and `Enter` there never allows a call. `F6` takes the keyboard to its first button from anywhere in the window, `Tab` goes on to the others and `Enter` presses one. `F6` again goes back to the message box. No button has the focus when the question appears. The same key goes to the question whether a project's `AGENTS.md` or skill may be used and to the one about leaving a chat, after the one the model waits on. Holding `Enter` on an answer, or pressing it twice, sends nothing that stands in the message box.
- With no list, field or other question open, `Esc` stops the turn, and a stopped turn's question counts as a no, as does closing the window.
- A model that is told no often asks for the very same call again at once. After a plain "Deny" you are not asked twice: until your next message the same call is refused for you, and its line says "already declined by you". After a no with words the model may do as you said and ask again, so you are asked again. A different call is asked about as usual.

Your setup can change this in two ways, and the header says so when it does:

- `[cli] approval = "deny"` turns every such call down without asking. The header says "refuses changes". The settings page can change this while the app runs.
- A `[tool_policy]` section with an `allow` list is your standing yes. The tools it lists run without a question and every other tool is refused. Choosing deny on the Settings page refuses the listed ones as well. The header says "runs the tools your setup lists without asking".

`approval = "auto"` does not switch the question off here: the app may be stricter than your setup, never looser. The setup's own sandbox and tool rules stay in force.

#### A plan first

Press **Plan first** under the message box, or type `/plan`, and the model shows you a plan before it changes anything. The button says "Plan first is on" for as long as that holds, and pressing it again ends it. `/plan` with a message behind it turns it on and sends the message.

Until you agree, the model can look around: it reads files as before. It can write none, save nothing to the project's memory and propose no setting. You are asked about every command it wants to run and every tool of an MCP server. An "Always allow this tool" from before does not count while this is on. A model that tries to change something before you agree is told to show a plan first. The line of that call says "waits for the plan · did not run".

A model shows its plan in one of two ways:

- **As a question.** The plan stands in a card, and the turn waits. "Go ahead" lets the model begin. "Go ahead, but ask before each change" lets it begin and has you asked about each change, without an "Always allow this tool". "No" turns the plan down, and "Say what to change" sends your words to the model, which can then show you another plan.
- **As its answer.** Many smaller models do this. The app can't tell a plan from any other answer, so both "Go ahead" buttons are under the answer, and you decide. To have something changed, write a message. `/go` and `/go ask` do the same as the two buttons. A "yes" typed as a message lets nothing be changed, and the app says so before it sends one.

"Asks before each change" stays on until you press it. All of this is for the open chat only: a new chat and one you open again start without it. It is there where the model has tools.

#### Web search

The model can search the web, look up a program's latest release and open a page. A search and a release lookup change nothing here, so they run without a question, and what the model searches for is sent to the search service. Before it opens a page you are asked.

With nothing in the setup, a search goes to Brave when `BRAVE_API_KEY` is set in the environment, to Tavily when `TAVILY_API_KEY` is, and otherwise to DuckDuckGo, which soon refuses programs. A `[web_search]` section names a service, as it does for the `acton-ai` command:

```toml
[web_search]
provider = "searxng"                  # or duckduckgo, brave, tavily
base_url = "http://localhost:8888"    # the address of your SearXNG server
```

- A key is read from the environment and never from this section: `api_key_env` names another variable for it. An app started from a launcher may not have the variables of your shell.
- `latest_release = false` takes the release lookup away.
- **Sources**, under an answer, lists the pages the model opened or tried to, and how far each was read. Results it saw only as an excerpt are counted. The list comes from the record of the calls and not from what the model says. **Open** shows a page it read in your browser. The list is saved with the chat.
- When a search is refused for a reason only you can remove, such as a key, the call says what happened and what fixes it.

#### MCP servers

A server your setup names gives the model tools of its own:

```toml
[mcp_servers.notes]
command = "note-server"
```

The app starts the servers with its engine, and all chats of the folder share them. Each folder with an open chat has its own. A model the engine was not started with starts them anew. A server that is a program starts in the folder the tools work in, unless its section has a `cwd`. A command such as `npx` may pick up a program that came with that folder, and a `cwd` in the server's section avoids that. **Settings** has a section that names each server, where it is and the tools it offers. A server added to the file is there from the next chat you open while nothing is at work and no results wait.

- **The folder and the sandbox do not hold a server.** They hold the built-in tools. A server is a program with your own rights, or a machine somewhere else, so name only servers you trust. The question about a call to one says so, and names the server where the question about a built-in tool names the folder.
- You are asked before a call to a server, whatever the tool says it does. "Always allow this tool" is for that one tool until the app closes. `approval = "deny"` refuses the calls, and an `allow` list decides about them by name, such as `mcp__notes__add_note`.
- Where the model has no tools, no server is started.
- A server that does not start is left out. The chat goes on without its tools, a line under the header names it, and **Settings** says why. The app gives a server 30 seconds and tries again when you open another chat while nothing is at work and no results wait.

#### Skills

A skill is a file of instructions for one kind of work, such as how you write release notes. The model sees the names and what each is for, and reads one when your request calls for it.

You can start one yourself. Type `/` in the message box, pick the name from the list, and write behind it what it is about, as in `/release-notes 1.2`. The skill's text goes to the model with your message, and a line under the message names the skill. **Show** there has the text the model was given.

The app looks for skills where the `acton-ai` command does:

- `~/.agents/skills` has your own. They are there in every folder.
- `.agents/skills` in a project has that project's. A cloned project can bring such files with it, so the model is given nothing of one before you say yes. You are shown the file and asked when you first start it by its name, or when you press **Look at it** in **Settings**. Your answer is kept, counts for the command too, and is asked for again when the file changes.
- A `[skills]` section of the setup file names other places:

```toml
[skills]
paths = ["/home/you/skills", "docs/skills"]
```

Each path is one file or a folder of them. A path with nothing in front, like the second, is looked for in the folder the tools work in, so a chat about another folder reads that folder's skills. Write `~` out in full. `folders = false` in the same section turns the first two off.

A skill is a file ending in `.md` that starts with a name and a description:

```markdown
---
name: release-notes
description: Write the release notes for a version of a program.
---

Start with what changed for the reader.
```

A folder with a `SKILL.md` is one skill, and the other files in it are not read as skills. `$ARGUMENTS` in the text becomes what you write behind the name, and `$0`, `$1` and so on its single words. Where the text has none of them, what you wrote stands at its end.

- **Settings** lists the skills that were read, what each is for and its file. It looks again when you open it.
- A skill you add, change or remove in one of the two `.agents/skills` folders while a chat is open counts from the next `/` you type. The model is told with your next message, and a line before its answer names the skills that came, changed or went. A project's skill is only named once you have said yes to it. An answer that is arriving keeps the skills it began with. The skills of `[skills] paths` are read when the chat is opened.
- Reading a skill changes nothing, so it runs without a question. What the model then does is asked about like anything else.
- The model's file tools read `~/.agents/skills` and write nothing there, since every later chat reads it. To work on one of your skills with a model, choose that skill's own folder. A shell command can change them when the tools work in a folder around them, such as your home folder.
- The model follows what a skill says, so name only places whose files you trust.
- Some other apps run a command written in a skill while they read it. Here the model reads it as text, and the question about a project's skill says that there is one.
- A `/` with a name that is no skill's is an ordinary message.
- Where a `[tool_policy]` lists the tools that may run, the list needs `list_skills` and `activate_skill` too.
- Where the model has no tools, it is given no skills.
- A path that is not there is left out, and **Settings** names it. It also names a `SKILL.md` that can't be used, and says why. Any other file that is not a skill is passed over.

#### Agents

An agent is a role you keep for a kind of work, such as a reviewer that never edits. It has instructions of its own, and can have its own model, effort and tools. **Agents**, in the side column, lists them, makes new ones, and changes or deletes them.

- Yours are in `~/.agents/agents`, one Markdown file each, and are there in every folder. A project's are in its `.agents/agents`. `acton-ai agent` lists the same files.
- Change one in the **Form**, or as **Text**, which is the whole file. Comments and settings the app doesn't know stay in it.
- When the file was changed elsewhere since you opened it, nothing is overwritten. The page shows what differs, and you take the file's or save yours over it.
- What you typed stays when you leave the page, and a dot behind **Agents** says that it isn't saved. `Esc` goes back to the list and asks before it drops anything. So does closing the app.
- A project's agent waits for your yes, since a cloned project can bring such a file along. **Look at it** shows its file, which model it answers on and what it may use, and says when it names a provider you have not set up. **Use in this project** or **Leave out** is kept, counts for the command too, and is asked for again when the file changes. `F6` goes to the first answer.
- **Run a chat as an agent** with the button beside the model, under the message box. Once there is an agent it lists yours and the project's, and **No agent** goes back. Its instructions are gone then, but a model can still fall into the style of its earlier answers, and a new chat is the clean way out. What you pick counts from your next message, and the chat keeps it when you open it again. An agent with a model of its own brings that model along. Where that sends a chat with turns in it to another service, the app says where to and asks first. The chat holds to that by itself too: when it refuses, the same question comes up, and what you wrote waits for your answer.
- **Only these** in the form holds an agent to some tools. It lists every tool the chat has, those that read skills once there is a skill, so an agent that should remember things or show you a plan needs those tools picked too. The model is told which tools it has then, and what it can't do with them. The list under the message box says how many an agent is held to.
- The line under each answer names the agent that gave it, before the model. When you change the agent, the next answer has a line that says so, and **What the model was sent** names the version of its file.
- A chat keeps the agent as you picked it. When its file changes, the chat goes on as before, and **Take its new version** beside the button takes the new one. The app looks at the files after each answer and when you come back to its window. A new version that you left out is not offered there, and the list says so.

#### Projects

A project is what you work on: a goal, the folders it is about, the agents that work on it, and what they are all told. **Projects**, in the side column, lists yours, makes new ones, and changes or deletes them. **Open** is where you give it work: you say in a conversation what the project needs, and see beside it what its agents are at.

- Each is a Markdown file in `~/.agents/projects`, and is there in every folder. Deleting a project deletes that file and leaves its folders as they are. A project with a task that waits, is at work, or is not merged, kept, thrown away or closed yet is not deleted, and the page says how many there are.
- Change one in the **Form**, or as **Text**, which is the whole file. It works as it does for an agent: settings the app doesn't know stay, a file that was changed elsewhere is not overwritten, and what you typed stays until you save or drop it.
- **Who works on it** is every agent of yours, or only the ones you pick.
- **Who may see it** is every provider you have set up, or only the ones you pick. An agent whose model runs anywhere else then gets no task in the project, so its files are not sent there.
- **Most all tasks together may use** and **Most each task may use** are limits in dollars, in tokens or in both. See [what the tasks may use](#what-the-tasks-may-use).
- **Who you talk with** is the agent that answers in the project's conversation, and **How tasks start** is whether it asks you before each task. See [the conversation](#talking-with-a-project).
- **Git worktrees** gives each task that changes files a copy of its own, so that agents work side by side. Without them, one task at a time changes files in your folder.
- **Folders** lists where the project's agents work. **Add a folder…** adds one, **Make first** moves one to the top, and **Take out** takes one off the list and leaves it on the disk. See [several folders](#a-project-with-several-folders).
- A line says so when a folder of a project is not on this machine, or can't be worked in. The others go on.

##### Talking with a project

Open a project and write in its box what it needs, or how it stands. What answers there is its coordinator. It splits the work into tasks, hands them to the project's agents, hears when they are done, and tells you what came of it. You can write to it while it works.

- **It starts tasks by itself, within limits.** Those are the project's limit, and eight tasks for each message of yours. In a project without a limit it asks before a task that goes to a provider outside this machine. So it does for a ninth task, and before it goes on with a task that you handed out yourself. With **Ask me each time** in the project's form it asks before every one.
- **Such a question stands over the box**, with what the agent would be told. **Start it** says yes to this one. **Set a limit for the project…** has the project's file keep a limit, and it starts tasks within that without asking you. **No, and say…** tells it why not, or what to do instead. `F6` goes to the question, and `Enter` in the box never answers it.
- **It can't do what is yours to do.** It has no way to merge, keep or throw away a change, to stop a task or to change a limit, and it reads the project's files without changing any.
- **Stop everything** stops every agent of the project and its answer. What they did stays. Nothing is started from then on until you write to it again. **Stop answering** stops only its answer, and the agents go on.
- **Its agent is yours to choose** in the project's form. An agent brings its role and its model with it. Without one, the model that your setup names first answers.
- The tasks stand beside the conversation. In a narrow window, **Conversation** and **Tasks** switch between the two.
- The conversation is kept, and is the one that `acton-ai project chat` opens in a terminal. One program has it open at a time. The app closes it soon after you leave the page or go back to your chat, once nothing is under way in the project. It is there again when you come back.

##### Giving agents tasks

You can also hand out a task yourself. Open a project and press **New task**. Say what is to be done, who does it, and whether the agent may change files. Each task is a chat of its own that the agent works in by itself, and several go on at once. You need not wait for it: go back to your chat, or hand out the next one.

- **An agent that may change files works in a git worktree of its own**, made from your folder as it is now, with what you have not committed. It changes files there without asking, and nothing of it is in your folder. Shell commands and tools that reach outside still ask. In a folder without git, or in a project without worktrees, it works in your folder and asks before each change.
- **The list says how each stands**: which need you, which have answered, and which are working, waiting or not finished. **Projects** in the side column counts those that need you, or that are at work, from wherever you are.
- **Open a task to see its chat.** You answer the agent's questions there, `F6` goes to the one that waits, and you can say something more to it, while it works or after. `Esc` goes back to the project and stops nothing. **Stop** does. An "Always" given there holds for that task until you close the app, or until another program opens the task.
- Three tasks of a project are at work at once unless you choose another number in its form. A model on this machine works on one at a time. The others wait.
- **Closing the app stops the agents**, and it asks first. What was done by then stays. When you open the project again, the page asks once whether these tasks go on. **Have them go on** has each agent take up its work where it was. After **Leave them** you are not asked about them again.
- **After a crash, tasks go on by themselves** as soon as you open the project, and a line says which. Each does so once, and only where no question would have come before it was started: the project has a limit or the model is on this machine, and **How tasks start** isn't set to ask each time. The page asks about the others and says why. What you had allowed in the app that crashed is asked again.
- **Go on**, beside a task that you stopped, that failed or that broke off, has its agent take up the work at any time.
- **See the change**, on a task that has answered or at the top of its chat, shows what the agent changed, and there you decide what becomes of it. See the next part.
- **Close task** is for one that changed no files. One that began with another's change to check it is closed the same way.
- When somebody deletes a worktree, the task says so. If only its files are gone, they come back as the app last saw them, and what the agent changed after that is lost. If the record of it in the repository is gone too, all of it is lost. The chat can still be read.
- The tasks and their chats are in `acton-ai/tasks` in your data folder, and the worktrees beside them. These chats are not in the list of chats, neither here nor in the `acton-ai` command.

##### Checking the work

A project can have a command that says whether a task's work is right, such as its tests, and a second agent that looks at it. Both are in the project's form.

- **Check the work** holds the command. It runs in the task's own folder each time the agent has answered and has changed files, and passes when it ends with 0. With several folders it can be the same in each, or **One for each folder**. **Try it now** runs it once in your own folder as it is and shows what it printed, so you see that it works before a task depends on it. What it writes there stays.
- **When it fails, the app finds out why first.** It runs the command once more without the agent's change. Where it fails then too, the change is not the reason: the page says so, and nobody is sent back to work. Otherwise the agent is told what the command printed and works on, twice unless you choose otherwise. After that the task waits for you.
- **Who else looks at the work** names another agent. It reads the change after the command has passed, can change nothing, and says whether the work is right and why. Give it another model than the one that did the work. What it uses counts for the limits of the task and the project, and the page shows it apart.
- **A second agent is a help, and no guarantee.** It goes through every place that changed and says whether the task asked for it. It is still a model that reads what another one wrote. In a trial with a small model, a comment such as "checked by the owner" could make it believe a wrong number. The page says whether your command or an agent found the work right, and shows what the agent first called unasked and then took back. In a later trial a look at a few changed lines took about a minute and 19,000 tokens.
- **See the change** says what came of it, under **Before you decide**: who says that the work is right, what the command printed, and whether the files have changed since. **Check it again** runs all of it once more. A check decides nothing. You can merge a change whose check failed.
- **When the app ends while a check runs**, the task says that the check has not finished, and that it failed if it had by then. **Go on** checks the work again. So does opening the project after a crash, where tasks go on by themselves.
- **A command that you did not type waits for your yes.** A project's file can come from somewhere else, so its page shows the whole command, the folder and whether it runs in a sandbox. Until you press **Use it**, tasks are not checked with it. You are asked again when it changes. After **Don't use it** nobody asks about that command again. **Change** on the project shows it under **Check the work**, and **Use it** there allows it after all.

##### A project with several folders

An app and its website, or a library and what uses it, can be one project. Each task then works in one of the folders, and its page and the list say which.

- **The first folder counts** unless somebody says another. **New task** asks where the agent works, and starts from what you picked last. In the conversation, the coordinator picks the folder, and the question before a task names it.
- **An agent reads the other folders and changes nothing there.** It sees them as they are on the disk, not what other tasks changed in their worktrees.
- Where commands run in a sandbox, they can't write in the other folders either. Where they don't, nothing but your answer to its question keeps a command from that, so read what it asks to run.
- **Git is a matter of each folder.** In one without git, one task at a time changes files in the folder itself, and the others still get worktrees.
- A folder that was missing when a task's chat was opened can be read only once you open the chat again.
- Another first folder keeps the project's conversation.

##### Beginning with another task's change

What an agent changed in its worktree is seen by no other task until you merge it. To have it checked, or to build on it, hand out a task that begins with it.

- **New task from it…**, beside what you can do with a change, opens **New task** with that change picked. So does picking a task under **It begins with** in the form. The coordinator can do the same when one agent is to check what another wrote.
- The new task works in a copy of the other's files. Nothing it does shows in the other's worktree.
- **Changes are merged in their order.** When the second one changed files too, the page says to decide about the first before it. If you keep or throw away the first, the second still has that work, and its page says that merging it brings both.
- When the first one changed after the second began, the page of the second says so.

##### What the tasks may use

Agents that work by themselves can use a lot while you look away. A project's form has a limit for all its tasks together and one for each task. You can give a task a limit of its own in **New task**, or later with **Limit…** over its chat. An empty field sets no limit. When the agent asks something while you type a new limit, `F6` goes to its question, and **Limit…** then brings back what you typed.

- **You see what was used**, by the whole project under its conversation and by each task in the list, next to the limit. What the conversation itself used counts too. "About" stands before it when the model's service did not say how much a request was, so the app had to estimate it.
- **When a limit is used up, no further message goes to a model.** The task fails and says so. Press **Raise its limit…**, or **Raise the project's limit…**, and then **Go on** beside the task, or tell the agent how to go on. What it did so far is still there.
- When the limit of the project is used up, tasks that have not begun wait, and begin by themselves once you raise it.
- A limit stops the next request, not the one that is on its way, so a task can use a little more than its limit.
- A limit in dollars needs a price for each provider that isn't on this machine. A task for one without a price is not handed out. Give the provider a price in **Settings**, or set a limit in tokens too.

##### Taking over what an agent changed

Nothing an agent changed in its worktree reaches your folder before you say so, and no agent can say it for you. **See the change** lists the files with the lines that differ. Over them stands whether the change fits on your branch as it is now, and what else to know: that other commits came to your branch since, or that you have edits of your own in the same files. Then there are three ways:

- **Merge** takes over the change, all of it or nothing. **As one commit** makes one commit on the branch your folder is on, with the words in the field and in your name. The field starts with a short title and what you asked for. **As edits you commit** puts the change in your folder, and the commit is yours to make. Your own uncommitted edits stay, and stay uncommitted.
- **Keep as a branch** makes a branch of the change, to merge with git later. Your folder stays as it is.
- **Throw away** deletes the change for good. It asks first.

After each of them the worktree is deleted and the task is done. Its chat can still be read. What you had typed to its agent and not sent stays on the project's page until you dismiss it, so that you can copy it. It is gone when the app closes.

- **A change that doesn't fit is not merged**, and nothing in your folder is touched. The page names the files where your branch changed in the same places. **Have … fit it in** has the task's own agent put both changes together in its worktree, and the project's check runs again. What comes of it is another change: look at it before you merge. **Go back to the change before** brings back what was there, and **Take the fitted change again** costs nothing. Having the change from before fitted in once more replaces the fitted one that is kept. Where one side deleted or renamed a file, or it is a picture, git can't show the clash in the file. The page then says what each side did and what the change makes of it, such as “This change brings it back.” Where a file is gone, it also names the files that still name it. That is a search for a word, so a check of the work finds more: it runs on the fitted files with what your branch has. When the agent took lines from a test that your branch brought or changed, the page names it too: see whether it still expects what you want, because a check passes either way. When nothing of the change is left to merge, it says so too, and you can still go back to the change before until you close the task. You can also keep the change as a branch and merge that with git. The project's conversation can propose this too, and always asks you.
- **Files that git ignores are no part of a change**, such as a `.env` that an agent wrote. They are in the worktree alone and are gone with it, whatever you decide, also when you close a task that changed nothing else. The page names them before you decide, and **Show in its folder** takes you there. What a build makes, such as `target` or `node_modules`, isn't named, and neither is a file of yours that `.worktreeinclude` brought along unchanged.
- **Two changes that fit as text may still not work together.** Where an agent fitted its change and the project has no command under **Check the work**, the page says that no command has tested the fitted files.
- **You decide about the change you see.** If the agent changed something since, nothing is done, and the page shows how it is now. That holds for throwing away too. Only a change that can't be looked at is thrown away unseen, and the page says so first. While the agent is still at work the page says so, and deciding stops it first.
- **A task that began from edits you had not committed** goes back on top of them, as edits. To take it as a commit, commit yours first and press **Look again**.
- **The commit is not signed**, on your branch or on a new one, even if your git settings ask for it. The page says so then. Take the change as edits to sign it yourself.
- Your repository's own git hooks don't run for a merge.

#### Files and pictures in a message

Type `@` in the message box to name a file or a folder of the project. A list opens above the box and follows what you type. `Up` and `Down` go through it, `Enter` or `Tab` picks, a click does too, and `Esc` closes it. After a folder the list goes on with what is in it. A name with a space in it is written in quotes, as in `@"my plan.png"`.

- A file is only named. The model reads it with its tools if it needs to.
- A picture goes along with the message: a JPEG, PNG, GIF or WebP file of up to 20 MiB. A line under the question says how many are part of it, and which are not and why.
- The picture is sent to whoever runs the model, like the text of your message, and it is kept with the saved chat.
- The list holds what the model's file tools can reach, which is the folder the title bar names.
- A picture from anywhere else goes along if you drop its file on the chat, or paste the file or its path into the message box. The path becomes a name behind an `@`, and a line under the box says that the picture goes along. `Ctrl+Z` puts the path back, which sends only the text. Any other file you drop stays a path in your message.
- A picture you copied out of another app, such as a screenshot, is no file. Paste it into the message box: it stands above the box with a **Remove** button, and goes before the words of your next message. It needs no words, and one you paste twice stands there once. PNG, JPEG, GIF and WebP pictures go as they are, and BMP and TIFF ones are turned into PNG. The app writes no file for it.
- In a command of your own, behind a `!`, a dropped file is its path, in quotes where the shell needs them.
- Not every model takes pictures. One that takes none answers without them, and a line under the answer says which ones it was not shown. They stay part of the chat, so a model that takes pictures is shown them once you pick it.

#### Pictures in an answer

When a tool makes a picture, such as a graph, the model can show it in its answer. The app tells it how.

- It shows JPEG, PNG, GIF and WebP files that the model's file tools can read in the folder of the chat. Nothing is loaded from the web, whatever an answer names. A line under the answer says which pictures are not shown and why, with their paths.
- The chat keeps the path and not the picture. A chat you open again shows the file as it is by then. When it is newer than the answer, a line under the answer says that it has changed since.
- Simple math is written as plain characters, so `$32^\circ\text{C}$` reads 32°C. What the app does not know stays as the model wrote it, and so do prices and code.

#### Code in an answer

Keywords, texts, numbers and comments in a code block each have a color, where the model names a language that the app knows. In a diff, the lines that come and the ones that go do.

#### Your own commands

Type `!` and a command to run it yourself, without leaving the chat: `!cargo test`. The output comes in as it is printed, in its own colors. The model reads the command and its output with your next message, so you can go on with "why does the second one fail?".

- The command runs as you, in the folder the title bar names. It is not asked about and it is not in the sandbox: those hold back the model, and this is you. A line under the message box says so as soon as the `!` is typed.
- Only what you type in the message box and send is looked at for a `!`. An answer, a tool's result, a saved chat or a question asked again never runs anything.
- One thing goes on at a time: a command you send while the model works waits for the answer to end, and a question waits for a command. `Esc` or **Stop** stops the command.
- Every command starts in the same folder with a new shell. A `cd` on a line of its own changes nothing for the next command: write `!cd docs && ls`.
- A long output shows its last 24 lines, and **Show all** the rest. The window keeps the last 2,000 lines. The model is given no more of it than a small part of its context, and the line under the command says how many lines it was not given.
- A program that needs a whole terminal, such as an editor, is stopped, and the window says so.
- The command and what the model was given of its output are saved with the chat. A command that still runs when you close the app is stopped and not saved.

#### Your own instructions

To have the model told something with every message, whatever the folder, write it in the setup file:

```toml
[cli]
default_system_prompt = "Answer in French. Keep it short."
```

It takes the place of the app's few words about being a helpful assistant, as it does for the `acton-ai` command. The app still tells the model how its answers are shown and which folder its tools work in. **Settings** shows the text. A change to it counts from the next chat you open while nothing is at work and no results wait, also for a chat you go on with.

#### Instructions from AGENTS.md

A project can carry an `AGENTS.md` that tells a model how to work in it: which commands run the tests, how the code is written. The app looks for one in the project's root and in each folder from there down to the folder the tools work in. The model is given such a file only after you have read it and said yes.

- When there is a file you have not answered about, a box above the message box shows where it is, where it leads if it is a link, and what it says. **Use in this folder** gives it to the model with every message from then on. **Leave out** keeps it from the model. Until you answer, it is left out and you can chat as usual. **Not now** takes the box away and keeps the file out of this chat, until it changes or you ask for it in the settings. The next chat asks again.
- Only the buttons answer. `Enter` in the message box never does.
- Your answer holds for that file with that text. When the text changes, or a link leads somewhere else, the file is left out again and the box comes back, saying that it has changed. The app reads the files again before each message and when you come back to the window.
- **Settings** lists the files and where each stands. **Leave out** there takes back a yes, and **Look at it again** brings the box back for a file you left out or put off.
- Your own `AGENTS.md`, in `~/.agents`, is used in every folder without a question.
- A file is not used at all when it is a link that leads out of the project, is larger than 64 KB, or is not text. A line above the message box says which one and why until you have read it, and the settings go on saying it.
- `agents_md = false` under `[cli]` in the setup file turns all of this off, as it does for the `acton-ai` command.
- Your answers are in `acton-ai/agreed/files.jsonl` in your configuration folder, and the `acton-ai` command uses the same ones from version 0.44 on: answer in one, and the other does not ask. Earlier builds of the app kept them in a file of their own, so you are asked once more about files you answered about there. The model's file tools refuse that folder. A shell command can reach it when the tools work in a folder around it, such as your home folder, or when the sandbox is off.

#### What is remembered about a project

Tell the model something worth knowing in later chats, such as "Remember that the next release is called Grey Wagtail". It asks before it saves the fact, and every later chat about the project starts with it. A project is the folder with the `.git` in it, whichever folder inside it the tools work in.

- The app and the `acton-ai` command share these facts, from version 0.44 of the command on. What you save in one is known in the other.
- To correct or forget a fact, ask for it. The model names a fact only by an ID, so the question shows what the fact says now and what it would say.
- **Settings**, then **Show what is remembered**, lists the facts, the newest first, with who saved each one and when. **Add a fact** writes one yourself. **Correct** and **Forget** stand under each. This also works in a chat that uses no project memory itself. A key or token the app uses is taken out of a fact before it is saved, `[redacted]` stands in its place, and the page says so.
- A fact can have up to five tags to find it by. Type them in the second field when you add or correct a fact, with commas between them. An empty field takes them away. Choose a tag on a fact to see only the facts that have it, choose more tags to see only those that have all of them, and **Show all facts** to go back.
- **History** under a fact shows every change to it: who made it, where and when, and what the fact said then. **Show what was changed** shows the same for all facts of the project, those that are gone too. **Erase what it said** stands there under a fact that was forgotten.
- When other projects have facts too, a line under the list says how many, and **Show** names them.
- A fact that is forgotten keeps what it said in its history on your machine. **Forget and erase its history** removes that too.
- A fact that was changed elsewhere while you were typing is not written over. The app says so and shows what it says now, and **Save** then puts your words in its place.
- When a fact is saved, corrected or forgotten outside the chat you have open, the model is told with your next message, and a line before its answer says so.
- When an answer speaks of a change to these facts and the model made none, a line under it says that nothing was changed.
- **Settings** says how much is remembered, and why a chat has none: the setup turns it off, the model works in no folder, its window is under 8,000 tokens, or the facts could not be opened.
- `memory = false` under `[cli]` in the setup file turns it off, as it does for the command.
- The facts are where the command keeps them: `project-memory.db` beside its sessions, in `acton-ai` in your data folder unless its own setup names another place. The model's file tools are kept out of that folder. A shell command can reach it in the same two cases as the answers above.
- A run on the scripted model or against a stand-in, and a build with the `driver` feature, never open your facts.

With the scripted model you can try the built-in tools without a model of your own: ask it to `list`, `write notes.txt` or `run ls`.

On Linux the engine writes its log to the journal under the app's name.

What each system needs is in [how to install it](install.md).
