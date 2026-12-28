# The command and the app, feature by feature

What a person can do in `acton-ai chat`, and whether this app can do it too. The aim is that something seen working in the terminal works here as well, shown in the way that suits a window.

A pull request that brings a feature over, or changes one, updates its line here.

The list was read from acton-ai's main branch at `c403e33b`, which becomes 0.44.0. An older `acton-ai` on your machine can lack some of it: `acton-ai --version` says which you have. What is remembered about a project is shared from 0.44 on. An older command keeps its facts elsewhere, or none, so the app does not know them.

## To try both on the same model

Both read `acton-ai/config.toml` in your configuration folder, `~/.config` on Linux. The app uses its own `acton-ai-desktop/config.toml` instead when there is one, so with such a file, give both the same provider. Then, in a folder of a project:

```bash
acton-ai chat
```

```bash
acton-ai-desktop
```

From a checkout of this repository the second is `cargo run -- --workspace /path/to/the/project`.

## In both

| What | In the command | In the app |
| --- | --- | --- |
| Set up a first model | `acton-ai chat` with no setup file. It looks for Ollama and for keys in the environment, asks, and writes the command's file | `acton-ai-desktop` with no setup file. The same choices are on one page, with **Use** beside each model, and the app's own file is written. Where the command has a file, the app starts with that. To see the page anyway, start the app with `XDG_CONFIG_HOME` set to an empty folder |
| Ask, and read the answer as it arrives | Type and press Enter | The same |
| More than one line | Alt+Enter or Ctrl+J | Shift+Enter |
| Stop an answer | Esc or Ctrl+C | Esc, or **Stop** |
| Go on after an answer that was stopped, that failed or that you left | Ask it to count slowly to fifty, press Esc, and ask "How far did you get?" The model is told what it had written and that it broke off, and goes on with it only when you ask | The same. The line under the answer says whether you stopped it, you left the chat or it failed |
| Say something while the model works | Type and press Enter during an answer that uses tools. The model reads it at its next step, or after the answer when there is no other step. Up in the empty box takes the last one back | The same, and each message that waits has **Take back** beside it. After an answer that failed they wait until you press Enter in the empty box, or **Send** |
| Earlier messages in the box | Up and Down go through what you typed in the chat that is open, also after a restart, and also what is not part of the chat any more: from before you went back, or never sent | The same |
| Find an earlier message | `Ctrl+R`, then some letters of it. It looks in this chat and in the others of the project and of none. Enter takes it into the box, Esc goes back | The same, in a field over the message box. A message from another chat says which one. A chat you last opened before the app kept what you type is searched once you have opened it again |
| Be called back to a chat you looked away from | Ask for something that needs a yes and go to another window. After three seconds you are told. Also when an answer or a command of ten seconds or more is over. The terminal's title shows how the chat stands | The same, with a notification of the system. The window's title and the chat's card show how it stands |
| Do something about an answer that failed | Under the failure, the command that may put it right: `/login`, `/settings`, `/model`, or `/clear` | A button for the same step under the turn: **Sign in with ChatGPT**, **Change the cap**, **Pick another model**, or **Start a new chat**. A new chat leaves this one among the saved chats |
| See what a turn had done when the program was killed | Ask it to run `echo half > half.txt; sleep 60`, close the terminal meanwhile, and open the chat again. It says that the answer was cut off, and of each tool call whether it ran, failed or may have partly run | The same, when the app is killed. The line under the turn and the line of each call say it |
| Keep an answer when the system ends the program | Ask for something long, and close the terminal in the middle of the answer. Open the chat again: the words you saw are there, with a line that says it was cut off | The same, when you log out, shut down, or end the app with `kill` |
| Try the last question again | `/retry` | **Try again** under a turn that was stopped, that failed, that you left or that was cut off, **Ask again** under one that was answered |
| Run a command of your own | `!git status`. The model reads it with your next message. Esc stops it | The same. The send button reads **Run**, and **Show all** has the output that does not fit |
| Name a file of the project | Type `@` and a few letters of its name, and pick it from the list with Enter | The same, or click it |
| Send a picture with a message | `acton-ai chat -m "What is this?" --image FILE` | Type `What is @` and pick the picture from the list. Those in the folder the tools work in are there. A line under the question says how many pictures are part of it, and which are not. A line under the answer says which ones the model was not shown, because it takes none |
| Send a picture from anywhere on the computer | Drop its file on the terminal, or paste its path. The path becomes a name behind an `@`, and Ctrl+Z puts it back | Drop the file on the chat, or paste its path or the copied file into the message box. The same happens, and a line under the box says that the picture goes along. For a picture that was copied out of another app and is no file, see the next line |
| Send a picture you copied out of another app, such as a screenshot | Ctrl+V, or `/paste`. It stands above the box, and Ctrl+Z takes it out. Over SSH only some terminals hand it over | Paste it into the message box. It stands above the box with **Remove** beside it, and goes with your next message, with words or without |
| See a picture a tool made, such as a graph | Not there: the answer names the file, and you open it yourself | Ask for a graph of something. The picture stands in the answer. It has to be a file in the folder the tools work in. A line under the answer says which ones are not shown, and why |
| Read simple math in an answer | As the model wrote it | Degrees, fractions, powers and the like are written as plain characters, so `$90\%$` reads 90% |
| Let the model read files | Ask "What is in this folder?" It answers without a question | The same. Click a call's line to see what it was given and what came back |
| Say yes or no to a change | Ask it to write `notes.txt`, then `y`, `a` or `n` | The same request, then **Allow once**, **Always allow this tool** or **Deny** |
| See a plan before anything is changed | Shift+Tab or `/plan`, then ask for a change. Answer the plan with `y`, `a` to be asked before each change, or Tab to say what should be different. `/go` agrees to a plan the model wrote as its answer | **Plan first** under the message box or `/plan`, then the same request. The plan has a button for each of these. Under an answer that may be a plan there are two of them, and `/go` works too. Shift+Tab moves between the buttons, as it does in any window |
| Say why with a no, or what to do instead | Ask it to write `notes.txt`, press Tab on the question, type `call it todo.txt` and press Enter | The same request, then **Deny and say why**, type the same and press Enter |
| Be asked, or refuse every change | `/settings approval deny --session` | **Settings**, **approval**, **Change**. `auto` is not offered: the window always asks |
| Use the tools of an MCP server | A `[mcp_servers.NAME]` section, then ask for something the server does, and answer the question | The same section and the same request. **Settings** lists the servers and their tools |
| Search the web, and see which pages an answer drew on | Ask about something recent. A `[web_search]` section names the service | The same request and the same section. **Sources** is under the answer |
| Follow your own written instructions for a kind of work | A skill in `~/.agents/skills`, `[skills] paths` or `--skill-dir DIR`, then ask what skills there are | The same folder or `[skills] paths`, and the same request. **Settings** lists the skills |
| Start a skill yourself | Type `/` and a few letters of its name, pick it with Enter, and write behind it what it is about. A line under the message names the skill and says how to see its text | The same, or click the name. The line under the message has **Show** |
| Use a skill that comes with a project | One in the project's `.agents/skills`. Start it by its name, read it, and answer | The same file, with **Use in this project**, **Leave out** and **Not now**. **Look at it** in **Settings** asks as well. An answer in one counts in the other |
| Add or change a skill while a chat is open | In one of the two `.agents/skills` folders. It counts from the next `/` you type, and a line in the chat says which skills changed when the model is told, with your next message | The same. **Settings** looks again when you open it |
| Give the model instructions of your own | `default_system_prompt` under `[cli]`, or `--system`. A session keeps the ones it was started with | The same key. **Settings** shows the text, and a chat you go on with gets what the file says now |
| Give the model a project's own instructions | `AGENTS.md` in the project, then `y`. `/agents` asks again. `agents_md = false` under `[cli]` turns it off. Before 0.44 it was used without a question | The same file and the same setting, with **Use in this folder**, **Leave out** and **Not now**. A file that cannot be used is named above the message box, once. **Settings** lists the files and where each stands, and **Look at it again** asks again. An answer in one counts in the other |
| Be told when a message went to the model without the project's rules, or when changed files are not kept | A line under the message, with the reason. It takes a fault to see one | The same, under the message |
| See all of a long output | Ctrl+O | Click the call, then **Show all** under the result. A long command or change has its own **Show all**, also while it waits for your answer |
| Change the model | `/model`, then `/model NAME` | The model's name under the message box, then **Use** |
| See every model a provider has, and use one the setup does not name | `/model`, then `/model PROVIDER/NAME` | The model's name under the message box, **Show** beside the provider, then **Use**. The field there finds a model on the list, and takes the name of one that isn't. A provider with no list has **Type a name** instead. The app writes the model you use to its own setup file only. It never writes the command's file: when that is your setup, the app remembers the last model you used and gets it ready again at each start and in each new chat |
| Have several models of one provider | `[providers.claude.models."NAME"]` in the setup file. `/model` lists each | The same table. The list of models shows each after the provider's main one, and **Settings** has a price and a temperature for each. A cap on the provider counts them all |
| See which provider answers when two have a model of the same name | The bottom row says "qwen3 from local" | The model's name under the message box says the same |
| Change the effort | `/settings effort high --session` | The same list, under **Reasoning effort** |
| Have the model remember something about the project | Ask "Remember that the next release is called Grey Wagtail", then say yes. Needs 0.44 or newer | The same request, then **Allow once**. The two share what is remembered: open a chat about the same project in the other one and ask for it. A command started with `--config FILE` is an exception: it keeps its facts beside that file, where the app does not look, unless `memory_path` under `[persistence]` names the shared file |
| Correct or forget a fact | Ask for it, then answer the question, which shows what the fact says now | The same |
| Go through what is remembered yourself | `acton-ai memory list`, with `add`, `edit` and `forget` beside it. `forget --erase` erases the history too | **Settings**, then **Show what is remembered**, with **Add a fact**, **Correct** and **Forget** |
| File what is remembered under tags, and find it by them | `acton-ai memory add "The demo is on Thursday" --tag demo`, then `acton-ai memory list --tag demo`. `edit ID --tag` sets other tags and `edit ID --no-tags` takes them away | On the same page: the field under the fact's words takes the tags, with commas between them, when you add or correct a fact. Choose a tag on a fact to see only the facts that have it |
| See what was ever done to what is remembered | `acton-ai memory log`, and `log ID` for one fact. `forget ID --erase` also erases what a fact that is gone already said | On the same page: **Show what was changed**, and **History** under one fact. **Erase what it said** stands under a fact that was forgotten |
| See which projects have something remembered | `acton-ai memory list --all` | A line under the facts says how many other projects have some, and **Show** names them |
| See the settings | `/settings` | **Settings**, or the setup file's name under the message box |
| Change a setting | `/settings temperature 0.4 --session`. Without `--session` it is saved to the setup file | **Settings**, **Change**. That covers temperature, price, window, summaries, tool rounds, the caps and approval, for now or saved, and the answer limit, today's date, turn records, file copies, notifications and latest releases, which are saved and count in the next chat you open. The sandbox, unpriced providers and what the app reads by itself are changed in the file |
| Take a changed setting back | `/settings temperature default` | **Settings**, **Back to what it was** for a change used for now, or **Back to the default** for one in the app's own file |
| Answer a model that proposes a setting | Ask "Propose a lower temperature for yourself", then answer the question | The same request, then **Use in this chat**, **Save to the app's file** or **Leave it as it is** |
| Come back to a chat with the model, the effort and the temperature it had | Pick them with `/model` and `/settings effort high --session`, start another chat with `/new`, then `/sessions NAME` | Pick them in the list under the message box, then **New chat**, then **Open** on the first one. A new chat starts with the model and the effort picked last, where the command's starts with those of the setup file. A temperature of its own comes from a proposal, and **Go by the settings again** in the list takes it away |
| Say why with a no to a setting | The same request, press Tab on the question, type `make your answers shorter instead` and press Enter | The same request, then **Leave it and say why**, type the same and press Enter |
| See what an answer took | `/receipt` | The line under each answer. Where another provider took over (`failover`), both price each request at the rates of the one that took it, from the turn's record. Both count what agents used for the turn, and the app's line names their part of it |
| See that the setup changed since the last turn | A line under the answer, with the parts that changed and the short codes of both setups | The same line, with the old and the new model, provider or version where that is what changed. Both need the chat's records. The line is not saved with the chat |
| See how full the chat is | The bottom row says "41% context": how much of the model's room the chat takes. For a model whose window is not known it says how many tokens the last answer used | The same words under the message box. They open **What the model was sent**. For a model whose window is not known there is no figure, and the line under each answer has its tokens |
| See what the model was sent, and what it no longer had | `/context`, `/context earlier` and `/context later` for another turn, and `/context summary` for the summary it read | **What the model was sent** under the last question. The page has the summary too, when there is one. A chat you go on with has it at once in both, from the last turn's record. **Earlier turn** and **Later turn** on the page go to the other turns that have a record |
| Have a record of each turn: what the model was sent, what its tools did and how it ended | On by default. `/receipt` says where the last one is. The records go with `acton-ai session delete`. `record_chat = false` under `[cli]` keeps none, and `record_chat_max_mb` says how much room they may take | The same, under the same two keys. **What the model was sent** says where the record of the turn it shows is, and copies the path or shows the file in its folder. They are in `turns` beside the app's chats, and go when the chat is deleted. When older ones had to make room, or one could not be kept, a line under the last turn says so |
| Have a copy kept of each file a tool changes, as it was | On by default. `keep_changes = false` under `[cli]` keeps none, and `keep_changes_max_mb` says how much room they may take. They go with `acton-ai session delete` | The same, under the same two keys. They are in `kept` beside the app's chats, and go when the chat is deleted |
| Put the files back as they were before a message | `/back`, or `Esc` twice on an empty box, then the message and what goes back. `/back` can also undo the last one | **Go back** at the message. It lists what goes back and what stays, and changes nothing until you press the button that puts them back. **Undo** brings the newer files back |
| Take the conversation back to before a message | The same `/back`: the conversation, or the conversation and the files together | **Go back** at the message, in a chat that is saved: **Only the chat**, or the chat and the files together. The message comes back to the message box. The chat as it was is kept as an earlier version, under the chat in the sidebar. Undoing brings only the files forward again in both, and says where the earlier version is |
| Set what a provider's tokens cost | `/settings price 3/15`, in dollars for a million tokens, input and output | **Settings**, **price** under **Model**, with a field for each of the two amounts. **Take the price away** is `none` |
| Keep to a spend cap | `[budget]` in the setup file, or `/settings spend cap 5 --session` in a running chat | The same section, or **Settings**, **Set a cap**: on everything, on one provider, or on the ChatGPT sign-in. **Take the cap away** is `none`, for a cap in the app's own file, and asks for a typed word as the command does. The count is in the list of models, on the page, and on each receipt. A message the cap refuses has **Change the cap** under it |
| Use a ChatGPT plan | `/login` and `/logout` | **Sign in with ChatGPT** and **Sign out** in the sidebar. The two sign in separately |
| Start from nothing | `/new` starts another chat and keeps this one. `/clear` empties the one that is open | **New chat**, which keeps this one. A chat is not emptied: delete it instead |
| Go on with an earlier chat | `acton-ai chat --session NAME`, with `--create` the first time, and `acton-ai session list`. In a running chat, `/sessions NAME` goes to that one | The sidebar, then **Open**. The app keeps its own chats, apart from the command's sessions |
| Choose among the earlier chats | `/sessions` lists those of the project, and those of none. Typing finds one by its title, by the start of its first or last question, or by its name | The sidebar lists the chats of every folder. The field over the list, or `F3`, finds one by the same rule, without the name: the app's chats have none that is shown. A chat says why it was found when its title does not |
| See that a chat is open somewhere else | `/sessions` says "open elsewhere" | The chat's row says "open in another window". Coming back to the window reads the list again |
| Leave a chat in which something still runs | `/sessions` and `/new` ask first, and name what stops | **Open**, **New chat** and **Choose a folder** ask first, in a card above the message box that names what stops. Messages that wait come along in the message box |
| Be asked before an earlier chat goes to a provider that has not had it | `/sessions` asks | **Open** asks, by the same rule |
| Go on with a chat of another folder | `/sessions NAME` does not go to one: start `acton-ai chat` there | **Open** goes on with it in its own folder, and a line in the chat says so, with a way back. When that folder can't be used, the app asks whether to open the chat in the folder the window shows |
| Keep a question as a test case, with what a right answer must have | `/case` proposes checks, and `/case keep` adds the question to `cases.jsonl` in the project. `acton-ai eval chat --dataset cases.jsonl` asks it again | **Check this answer** under the last question. You write the checks there or have the model propose some, see at once which ones the answer passes, and keep them in the same file. `suggestions = false` under `[cli]` has no model asked, in both |
| Run a turn several more times, to see how steady its answer is | `/again 3` | **Check this answer**, then **Run it again**. **See what it would do** starts nothing: the button under what it says does. The checks on that page are what the answers are held to, whether they were kept or not |
| Delete an earlier chat | `acton-ai session delete NAME`, which names everything of it that could not be removed | **Delete** on the chat's card. The sidebar names everything of it that could not be removed |
| Read back what was said | `/history` | Scroll up |
| Work in another folder | `--workspace DIR` | `--workspace DIR`, or **Choose a folder** |
| See what you can do, and the keys | `/help` | **Help** in the side column, or F1 |
| See the options, or the version | `acton-ai chat --help`, `acton-ai --version` | `acton-ai-desktop --help`, `acton-ai-desktop --version` |
| Leave | `/exit` or Ctrl+D | Close the window |

These sections of the setup file count in both: `providers` and `default_provider`, `[context]`, `[budget]`, `[sandbox]`, `[tool_policy]`, `[mcp_servers]`, `[web_search]`, `[skills]`, and `max_tool_rounds`, `max_repeated_rounds`, `tool_timeout_secs` and `date_in_prompt` under `[defaults]`. `agents_md`, `memory`, `default_system_prompt`, `notify`, `record_chat`, `record_chat_max_mb`, `keep_changes`, `keep_changes_max_mb` and `suggestions` under `[cli]` do too, and so does `approval`, except that the app asks where the file says `auto`.

The app follows edits to the setup file it was started from while it runs, its own or the command's, and **Settings** says what counts at once, what waits and what was not taken.

## Not in the app yet

- **A word before a move to a model with a smaller context** than the one that answers now. The command says that a longer chat will be summarized or cut to fit, and waits for a word. In the app the list of models says how much each reads at once, and nothing is asked.
- **Colours in the code of an answer.**
- **Saving what is remembered about a project to a file.** `acton-ai memory export` is only in the command.

## Different on purpose

- **`notify = false`.** The command then shows nothing in the terminal's title either. The app sends no notification, and goes on marking the chat's card and the window's title: a mark calls nobody.
- **A folder's `acton-ai.toml`.** The command reads one after asking whether you trust the folder. The app leaves it unread and says so: what comes with a folder must not decide where a chat is sent.
- **`approval = "auto"`.** The window asks all the same.
- **A `/` and a name that is no skill.** The command says that it knows no such command. The app has buttons where the command has commands, so it sends the line to the model as it stands.
- **Options for one run**, such as `--seed`, `--top-p`, `--extra-body` or `--set`. A window is not started once for each question. What is worth changing belongs on the settings page.
- **Output for scripts**, such as `--json`, `-m`, `--no-stream` and `--render`.
- **`[persistence]`, `[audit]`, `[telemetry]`, `[introspection]` and `[checkpoint]`.** They name files, sockets and services that are the command's. The app does not write to them. `[jobs]` is for `acton-ai run-job`.
