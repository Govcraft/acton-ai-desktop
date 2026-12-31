//! What a person can do in the app, on one page.
//!
//! The page is made for the chat that is open: what cannot be asked for in
//! it, because its model has no tools or no memory of the project, is not
//! suggested. What it says is plain data, so another front end's own list
//! can be told from this one by reading it.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString, div};

use super::back::GoesBack;
use super::{agents, check, kept, projects};
use crate::memory::MemoryView;
use crate::theme::{Palette, Type, Typeset as _, size, space};
use crate::trust::{Changes, Tools};

/// One thing a person can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The key, the button or the words to use.
    pub with: &'static str,
    /// What it does.
    pub does: &'static str,
}

/// Things that belong together, under a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// What they have in common.
    pub name: &'static str,
    /// The things.
    pub entries: Vec<Entry>,
}

const fn entry(with: &'static str, does: &'static str) -> Entry {
    Entry { with, does }
}

/// The page for a chat with these tools and this memory, in which this can
/// go back to an earlier message. `asks_kept` says whether it can ask the
/// project's kept questions, and `no_commands` why commands may not be found.
#[must_use]
pub fn sections(
    tools: &Tools,
    memory: &MemoryView,
    goes_back: GoesBack,
    asks_kept: bool,
    no_commands: Option<&'static str>,
) -> Vec<Section> {
    let asking = asking(tools, memory);
    [
        Some(Section {
            name: "IN THE MESSAGE BOX",
            entries: in_the_box(tools),
        }),
        Some(Section {
            name: "WHILE THE MODEL WORKS",
            entries: vec![
                entry(
                    "Enter",
                    "Queues the next message. The model reads it at its next step, or when the \
                     answer has ended. A command with ! in front waits for the end.",
                ),
                entry(
                    "Up in the empty box",
                    "Takes back the last message that waits.",
                ),
                entry(
                    "Esc",
                    "Closes what is open: a list, a question, a field or a page. With nothing open \
                     it stops the answer, or your command. Stop does that at once.",
                ),
                entry(
                    "F6",
                    "Goes to the question that waits for you, from anywhere. Tab goes through its \
                     answers and Enter gives one. F6 again goes back to the message box.",
                ),
            ],
        }),
        (!asking.is_empty()).then_some(Section {
            name: "THINGS TO ASK FOR",
            entries: asking,
        }),
        Some(Section {
            name: "IN THE CHAT",
            entries: in_the_chat(tools, goes_back),
        }),
        Some(Section {
            name: "AROUND THE CHAT",
            entries: around_the_chat(asks_kept),
        }),
        no_commands.map(|why| Section {
            name: "WHEN A COMMAND IS NOT FOUND",
            entries: vec![entry("Your PATH", why)],
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What there is beside the chat.
fn around_the_chat(asks_kept: bool) -> Vec<Entry> {
    [
        Some(entry(
            "The model's name",
            "Under the message box: another model, or how much it reasons. Ctrl M opens the \
             list from anywhere, and Tab goes through it.",
        )),
        Some(entry(
            "The side column",
            "Starts a new chat and opens, renames or deletes an earlier one. A chat you leave goes \
             on with its work, and its line says how it stands: working, waiting on you, finished \
             or failed. The earlier versions of a chat are under it.",
        )),
        Some(entry(
            "Arrows in the saved chats",
            "Tab stops once at the list. Up and Down go from chat to chat, Left and Right to its \
             Open, Rename and Delete, Home and End to the first and the last one. Enter presses \
             the button you are at.",
        )),
        asks_kept.then_some(entry(
            kept::NAME,
            "In the side column: asks the questions you kept again, to see whether the answers \
             are still right after a change. Compare models has several models answer them.",
        )),
        Some(entry(
            agents::NAME,
            "In the side column: the roles you keep, each with its own instructions, and with a \
             model and tools of its own where you give it some. Change one in a form or as text.",
        )),
        Some(entry(
            projects::NAME,
            "In the side column: what you work on. Each has a goal, a folder and instructions, and \
             says which agents work on it and which providers may see it. Open one to give its \
             agents tasks, to answer what they ask, and to see what they changed and merge it.",
        )),
        Some(entry(
            "Settings",
            "What the setup decides: when you are asked, the servers, the skills, the \
             instructions and what is remembered.",
        )),
        Some(entry(
            "Ctrl N",
            "Starts a new chat. What runs in the one that is open goes on.",
        )),
        Some(entry("Ctrl ,", "Opens Settings, and closes them.")),
        Some(entry(
            "Page Up, Page Down",
            "Go through what is open: a page, the list of models, or the file a question is about.",
        )),
        Some(entry(
            "F3",
            "Goes to the field over the saved chats, which finds one by its title or by its first \
             or last question.",
        )),
        Some(entry("F1", "Opens this page, and closes it.")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What the message box of a chat with these tools takes.
fn in_the_box(tools: &Tools) -> Vec<Entry> {
    // The files are the ones the model's tools reach.
    let files = matches!(tools, Tools::On { .. });
    [
        Some(entry("Enter", "Sends the message.")),
        Some(entry("Shift Enter", "Starts a new line.")),
        Some(entry(
            "Up, Down",
            "Bring back what you sent earlier in this chat, and go the other way.",
        )),
        Some(entry(
            "Ctrl R",
            "Finds a message you sent earlier by some letters of it, in this chat and in the other \
             saved ones.",
        )),
        files.then_some(entry(
            "@",
            "Names a file or a folder of the project, from a list that follows what you type. A \
             picture goes along with the message.",
        )),
        files.then_some(entry(
            "/plan",
            "Has the model show you a plan before it changes anything. You can write the message \
             behind it. The same again turns it off, and so does the switch under the message box.",
        )),
        files.then_some(entry(
            "/name",
            "Starts the skill of that name, with what you write behind it. A list of the names \
             follows what you type.",
        )),
        Some(entry(
            "Paste",
            "Takes a picture you copied, too. It goes along with the message.",
        )),
        Some(entry(
            "!git status",
            "Runs a command of your own, as you. The model reads it and its output with your \
             next message.",
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What the lines and the buttons of a chat with these tools do.
fn in_the_chat(tools: &Tools, goes_back: GoesBack) -> Vec<Entry> {
    let files = matches!(tools, Tools::On { .. });
    let asks = matches!(
        tools,
        Tools::On {
            changes: Changes::Ask,
            ..
        }
    );
    [
        Some(entry(
            "A line that names a tool",
            "Click it to see what the model asked for and what came back.",
        )),
        files.then_some(entry(
            "Go ahead",
            "On a plan, or under an answer that may be one: the model begins. You can have it ask \
             before each change. /go and /go ask do the same.",
        )),
        asks.then_some(entry(
            "Deny and say why",
            "Under a call that waits for your answer: says no, and tells the model why or \
             what to do instead.",
        )),
        Some(entry(
            "Try again, Ask again",
            "Under the last question: goes on after a stop or a failure, or asks once \
             more. You can pick another model first.",
        )),
        Some(entry(
            "What the model was sent",
            "Under the last question: what the request carried, and what of the chat the \
             model no longer had. It says where the turn's record is. Earlier turns are \
             there too when they are on record.",
        )),
        Some(entry(
            check::NAME,
            "Under the last question, when it is on record: write down what a right answer must \
             have and see whether this one has it. You can keep that with the question in \
             cases.jsonl, for acton-ai eval to ask again. Earlier turns are there too.",
        )),
        going_back(goes_back).map(|does| entry("Go back", does)),
        Some(entry(
            "Sources",
            "Under an answer that searched the web: the pages it drew on.",
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What going back to an earlier message does. `None` where nothing can.
const fn going_back(goes_back: GoesBack) -> Option<&'static str> {
    match (goes_back.chat, goes_back.files) {
        (false, false) => None,
        (true, true) => Some(
            "At a message: takes the chat back to before it, puts back the files the model \
             changed from there on, or both, as you pick. What the chat held is kept as an \
             earlier version. What a command changed is not put back.",
        ),
        (true, false) => Some(
            "At a message: takes the chat back to before it. What the chat held is kept as an \
             earlier version. Files stay as they are.",
        ),
        (false, true) => Some(
            "At a message: shows the files the model changed from there on, and puts them back \
             when you say so. That can be undone. What a command changed is not put back.",
        ),
    }
}

/// What to ask the model for in a chat with these tools and this memory.
fn asking(tools: &Tools, memory: &MemoryView) -> Vec<Entry> {
    let Tools::On { changes, .. } = tools else {
        return Vec::new();
    };
    let write = match changes {
        Changes::Ask => "You are asked before a file is written or a command is run.",
        Changes::Refuse => {
            "Refused in this chat, like every change. Settings, approval changes that."
        }
        Changes::AsListed => {
            "Done without a question where your setup lists the tool, and refused where it does \
             not."
        }
    };
    let remembers = matches!(memory, MemoryView::On(_)) && *changes == Changes::Ask;
    [
        Some(entry(
            "What is in this folder?",
            "The model may read the folder without asking.",
        )),
        Some(entry("Write that to notes.txt", write)),
        remembers.then_some(entry(
            "Remember that the next release is called Grey Wagtail",
            "After your yes, every later chat about this project knows it.",
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The page's name.
pub const NAME: &str = "What you can do here";

/// What the page shows under its name.
pub(super) fn body(sections: &[Section], palette: Palette) -> Div {
    v_flex()
        .gap(space::S6)
        .children(sections.iter().map(|section| drawn(section, palette)))
}

/// One section: its name, and a row for each thing.
fn drawn(section: &Section, palette: Palette) -> Div {
    v_flex()
        .gap(space::S3)
        .child(
            div()
                .typeset(Type::LABEL)
                .text_color(palette.mute)
                .child(section.name),
        )
        .children(section.entries.iter().map(|entry| {
            h_flex()
                .items_start()
                .gap(space::S5)
                .child(
                    div()
                        .w(size::HELP_WITH)
                        .flex_none()
                        .typeset(Type::META)
                        .child(SharedString::from(entry.with)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typeset(Type::UI)
                        .text_color(palette.mute)
                        .child(SharedString::from(entry.does)),
                )
        }))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::memory::{Given, Off};
    use crate::missing::Missing;
    use crate::trust::{Confinement, NoFolder, Safeguards};

    const ALL: GoesBack = GoesBack {
        chat: true,
        files: true,
    };

    fn on(changes: Changes) -> Tools {
        Tools::On {
            folder: PathBuf::from("/home/dana/work"),
            confinement: Confinement::System,
            changes,
            safeguards: Safeguards::default(),
            servers: [].into(),
            missing: Missing::default(),
        }
    }

    fn remembering() -> MemoryView {
        MemoryView::On(Given {
            project: PathBuf::from("/home/dana/work"),
            saved: 0,
            left_out: 0,
        })
    }

    /// What the page suggests to ask for.
    fn suggested(tools: &Tools, memory: &MemoryView) -> Vec<Entry> {
        sections(tools, memory, ALL, true, None)
            .into_iter()
            .find(|section| section.name == "THINGS TO ASK FOR")
            .map(|section| section.entries)
            .unwrap_or_default()
    }

    #[test]
    fn a_model_without_tools_is_not_said_to_have_them() {
        assert!(suggested(&Tools::Off(NoFolder::Home), &remembering()).is_empty());
        // The keys and the buttons are there all the same.
        assert_eq!(
            sections(&Tools::Off(NoFolder::Home), &remembering(), ALL, true, None).len(),
            sections(&on(Changes::Ask), &remembering(), ALL, true, None).len() - 1
        );
    }

    #[test]
    fn a_shell_that_gave_no_answer_is_named_last_and_only_then() {
        let last = |why| {
            let tools = on(Changes::Ask);
            let mut all = sections(&tools, &remembering(), ALL, true, why);
            all.pop().expect("there are sections")
        };

        assert_eq!(
            last(Some("it took too long")).entries[0].does,
            "it took too long"
        );
        assert_eq!(last(None).name, "AROUND THE CHAT");
    }

    #[test]
    fn naming_a_file_is_offered_only_where_there_are_files() {
        let named = |tools| {
            sections(&tools, &remembering(), ALL, true, None)
                .iter()
                .flat_map(|section| &section.entries)
                .any(|entry| entry.with == "@")
        };

        assert!(named(on(Changes::Ask)));
        assert!(!named(Tools::Off(NoFolder::Home)));
    }

    #[test]
    fn a_no_with_words_is_named_only_where_the_person_is_asked() {
        let named = |changes| {
            sections(&on(changes), &remembering(), ALL, true, None)
                .iter()
                .flat_map(|section| &section.entries)
                .any(|entry| entry.with == "Deny and say why")
        };

        assert!(named(Changes::Ask));
        assert!(!named(Changes::Refuse));
        assert!(!named(Changes::AsListed));
    }

    #[test]
    fn going_back_is_said_to_reach_only_what_it_does() {
        let says = |chat, files| {
            sections(
                &on(Changes::Ask),
                &remembering(),
                GoesBack { chat, files },
                true,
                None,
            )
            .into_iter()
            .flat_map(|section| section.entries)
            .find(|entry| entry.with == "Go back")
            .map(|entry| entry.does)
        };

        assert_eq!(says(false, false), None);
        let chat_alone = says(true, false).expect("the chat can");
        assert!(chat_alone.contains("Files stay as they are"));
        let files_alone = says(false, true).expect("the files can");
        assert!(!files_alone.contains("earlier version"));
        assert!(says(true, true).is_some_and(|does| does.contains("or both")));
    }

    #[test]
    fn a_fact_is_suggested_only_where_it_can_be_saved() {
        let fact = |tools, memory| {
            suggested(&tools, &memory)
                .iter()
                .any(|entry| entry.with.starts_with("Remember"))
        };

        assert!(fact(on(Changes::Ask), remembering()));
        assert!(!fact(on(Changes::Ask), MemoryView::Off(Off::ThisRun)));
        assert!(!fact(on(Changes::Refuse), remembering()));
    }

    #[test]
    fn the_page_says_what_happens_to_a_change() {
        let write = |changes| {
            suggested(&on(changes), &remembering())
                .into_iter()
                .find(|entry| entry.with.contains("notes.txt"))
                .map(|entry| entry.does)
        };

        assert!(write(Changes::Ask).is_some_and(|does| does.contains("You are asked")));
        assert!(write(Changes::Refuse).is_some_and(|does| does.contains("Refused")));
        assert!(write(Changes::AsListed).is_some_and(|does| does.contains("without a question")));
    }
}
