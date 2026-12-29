//! The sections of the settings page, and what a search on it finds.
//!
//! The page shows one section at a time: one for each of the engine's
//! headings, in the engine's order, and the app's own after them. A search
//! looks through the settings of every heading at once.
//!
//! A provider's settings come once for each provider and model, with the
//! same name and the same sentence. They are put together here as one
//! family, so that the page says the sentence once and gives each provider
//! a row of its own.

use std::sync::Arc;

use crate::settings::{Entry, Keep, grouped};

/// A section of the settings page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// The settings under one of the engine's headings, named as the
    /// engine names it.
    Engine(Arc<str>),
    /// The MCP servers and the skills.
    Tools,
    /// The person's own instructions and the folder's `AGENTS.md` files.
    Instructions,
    /// The project's memory.
    Memory,
    /// The setup file and the changes made since the engine started.
    File,
}

impl Section {
    /// The app's own sections, after the engine's.
    pub const OWN: [Self; 4] = [Self::Tools, Self::Instructions, Self::Memory, Self::File];

    /// What its tab says.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::Engine(heading) => heading,
            Self::Tools => "Tools",
            Self::Instructions => "Instructions",
            Self::Memory => "Memory",
            Self::File => "Setup file",
        }
    }

    /// What a search finds the section by, besides its title.
    #[must_use]
    pub const fn words(&self) -> &'static str {
        match self {
            Self::Engine(_) => "",
            Self::Tools => "mcp servers skills tools",
            Self::Instructions => "agents.md instructions own",
            Self::Memory => "memory facts remembered project",
            Self::File => "setup file config.toml changes record run",
        }
    }

    /// The section the page shows `entry` in.
    #[must_use]
    pub fn of(entry: &Entry) -> Self {
        Self::Engine(Arc::clone(&entry.group))
    }
}

/// The sections of the page: the engine's headings, in the order the engine
/// first names each, then the app's own.
#[must_use]
pub fn sections(entries: &[Entry]) -> Vec<Section> {
    grouped(entries)
        .iter()
        .map(|group| Section::Engine(Arc::from(group.heading)))
        .chain(Section::OWN)
        .collect()
}

/// The section that is open: the one the person `picked`, while the page
/// still has it, and else the first.
#[must_use]
pub fn chosen(picked: Option<&Section>, all: &[Section]) -> Section {
    picked
        .filter(|picked| all.contains(picked))
        .or_else(|| all.first())
        .cloned()
        .unwrap_or(Section::File)
}

/// What a person typed to find a setting: the words of it, in lower case.
/// There is always at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query(Vec<String>);

impl Query {
    /// The words of `typed`. `None` when there are none, and the page shows
    /// its sections as always.
    #[must_use]
    pub fn new(typed: &str) -> Option<Self> {
        let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
        (!words.is_empty()).then_some(Self(words))
    }

    /// Whether every word is in `text`, whatever its case.
    fn in_text(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.0.iter().all(|word| text.contains(word.as_str()))
    }

    /// Whether `entry` has every word somewhere: in its name, its
    /// provider, its heading, its sentence, its key or its value.
    #[must_use]
    pub fn matches(&self, entry: &Entry) -> bool {
        let text = [
            &*entry.name,
            entry.provider.as_deref().unwrap_or_default(),
            &*entry.group,
            &*entry.about,
            &*entry.key,
            &*entry.shown,
        ]
        .join("\n");
        self.in_text(&text)
    }

    /// Whether one of the app's own sections is what was asked for. An
    /// engine heading is found through its settings.
    #[must_use]
    pub fn finds(&self, section: &Section) -> bool {
        !matches!(section, Section::Engine(_))
            && self.in_text(&format!("{} {}", section.title(), section.words()))
    }
}

impl std::fmt::Display for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join(" "))
    }
}

/// What of the settings page is on the screen: the open section, or what a
/// search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InView {
    /// One section, and nothing of the others.
    Section(Section),
    /// The settings a search found. The app's own sections are named there
    /// and not shown.
    Found(Query),
}

impl InView {
    /// What is shown with this section open and this looked for. A search
    /// stands in the place of the section.
    #[must_use]
    pub fn new(open: Section, query: Option<Query>) -> Self {
        query.map_or(Self::Section(open), Self::Found)
    }

    /// Whether `entry` is shown, with whatever is open under it.
    #[must_use]
    pub fn has(&self, entry: &Entry) -> bool {
        match self {
            Self::Section(open) => *open == Section::of(entry),
            Self::Found(query) => query.matches(entry),
        }
    }

    /// Whether the project's memory is shown, with its facts.
    #[must_use]
    pub fn has_memory(&self) -> bool {
        *self == Self::Section(Section::Memory)
    }
}

/// Something begun on the settings page that `Esc` closes before the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begun {
    /// The field for the word of a change the engine holds.
    Word,
    /// The field for a setting's new value, or its choices.
    Value,
    /// The field or the question about a remembered fact.
    Fact,
}

/// What is begun on the settings page, wherever on it that is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Open<'a> {
    /// The setting whose change waits for the person's word.
    pub word: Option<&'a Entry>,
    /// The setting with an open field or open choices.
    pub value: Option<&'a Entry>,
    /// Whether a fact has a field or a question open.
    pub fact: bool,
}

impl Open<'_> {
    /// What `Esc` closes first of what is on the screen. What was begun
    /// where the person does not see it is left alone: a key press does not
    /// throw away what they typed in another section.
    #[must_use]
    pub fn topmost(&self, shown: &InView) -> Option<Begun> {
        let sees = |entry: Option<&Entry>| entry.is_some_and(|entry| shown.has(entry));
        if sees(self.word) {
            Some(Begun::Word)
        } else if sees(self.value) {
            Some(Begun::Value)
        } else if self.fact && shown.has_memory() {
            Some(Begun::Fact)
        } else {
            None
        }
    }
}

/// Settings that are said together: one setting on its own, or the same
/// setting of several providers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family<'a> {
    /// What the engine calls them.
    pub name: &'a str,
    /// The engine's sentence on what they do.
    pub about: &'a str,
    /// The settings, in the engine's order.
    pub members: Vec<&'a Entry>,
    /// Whether each is a provider's, and has a row of its own under the
    /// name and the sentence.
    pub of_providers: bool,
}

/// `entries` as families, in the order the engine first names each. A
/// provider's settings with the same name and sentence are one family; a
/// setting of no provider is a family of its own.
#[must_use]
pub fn families<'a>(entries: &[&'a Entry]) -> Vec<Family<'a>> {
    let mut families: Vec<Family<'a>> = Vec::new();
    for entry in entries {
        let of_providers = entry.provider.is_some();
        let same = families.iter_mut().find(|family| {
            of_providers
                && family.of_providers
                && family.name == &*entry.name
                && family.about == &*entry.about
        });
        match same {
            Some(family) => family.members.push(entry),
            None => families.push(Family {
                name: &entry.name,
                about: &entry.about,
                members: vec![entry],
                of_providers,
            }),
        }
    }
    families
}

/// How Enter in a setting's field keeps the new value: saved, where the app
/// has a file of its own to save to, since a setting is expected to stay.
/// For now where it has none, as long as something that runs takes the
/// change; a setting that is read when a chat opens counts only saved.
#[must_use]
pub const fn keeps_on_enter(entry: &Entry, saves: bool) -> Keep {
    if saves || !entry.at_once {
        Keep::Saved
    } else {
        Keep::ThisRun
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(name: &str, group: &str, provider: Option<&str>) -> Entry {
        Entry {
            key: Arc::from(format!("{group}.{name}.{}", provider.unwrap_or("-"))),
            name: Arc::from(name),
            group: Arc::from(group),
            about: Arc::from(format!("What {name} does.")),
            provider: provider.map(Arc::from),
            ..Entry::default()
        }
    }

    #[test]
    fn the_engines_headings_come_first_in_its_order_then_the_apps() {
        let entries = [
            setting("provider", "Model", None),
            setting("approval", "Safety", None),
            setting("model", "Model", Some("demo")),
            setting("window", "Context", Some("demo")),
        ];
        let titles: Vec<String> = sections(&entries)
            .iter()
            .map(|section| section.title().to_owned())
            .collect();
        assert_eq!(
            titles,
            [
                "Model",
                "Safety",
                "Context",
                "Tools",
                "Instructions",
                "Memory",
                "Setup file"
            ]
        );
        // Before the engine has listed anything, the app's own are there.
        assert_eq!(sections(&[]), Section::OWN);
    }

    #[test]
    fn the_open_section_is_the_one_picked_while_the_page_has_it() {
        let all = sections(&[setting("approval", "Safety", None)]);
        assert_eq!(chosen(None, &all), Section::Engine(Arc::from("Safety")));
        assert_eq!(chosen(Some(&Section::Memory), &all), Section::Memory);
        // A heading the engine no longer lists gives way to the first.
        let gone = Section::Engine(Arc::from("Chat"));
        assert_eq!(
            chosen(Some(&gone), &all),
            Section::Engine(Arc::from("Safety"))
        );
        assert_eq!(chosen(None, &[]), Section::File);
    }

    #[test]
    fn a_setting_is_shown_in_the_section_of_its_heading() {
        let entry = setting("approval", "Safety", None);
        assert_eq!(Section::of(&entry), Section::Engine(Arc::from("Safety")));
    }

    #[test]
    fn nothing_typed_is_no_search() {
        assert_eq!(Query::new(""), None);
        assert_eq!(Query::new("   \t "), None);
        assert_eq!(
            Query::new(" Token   CAP ").map(|query| query.to_string()),
            Some("token cap".to_owned())
        );
    }

    #[test]
    fn a_search_finds_a_setting_by_every_word_whatever_the_case() {
        let cap = Entry {
            shown: Arc::from("500,000 tokens"),
            ..setting("token cap", "Safety", Some("demo"))
        };
        let found = |typed: &str| Query::new(typed).is_some_and(|query| query.matches(&cap));
        assert!(found("cap"));
        assert!(found("TOKEN Cap"));
        // By its provider, its heading, its sentence and its value.
        assert!(found("cap demo"));
        assert!(found("safety"));
        assert!(found("does"));
        assert!(found("500,000"));
        // Every word has to be there.
        assert!(!found("cap other"));
        assert!(!found("temperature"));
    }

    #[test]
    fn a_search_finds_the_apps_sections_by_their_names() {
        let finds = |typed: &str, section: &Section| {
            Query::new(typed).is_some_and(|query| query.finds(section))
        };
        assert!(finds("mcp", &Section::Tools));
        assert!(finds("skills", &Section::Tools));
        assert!(finds("agents.md", &Section::Instructions));
        assert!(finds("memory", &Section::Memory));
        assert!(finds("config", &Section::File));
        assert!(!finds("mcp", &Section::Memory));
        // An engine heading is found through its settings, not its name.
        assert!(!finds("safety", &Section::Engine(Arc::from("Safety"))));
    }

    #[test]
    fn escape_closes_only_what_is_on_the_screen() {
        let cap = setting("spend cap", "Safety", None);
        let effort = setting("effort", "Model", Some("demo"));
        let safety = InView::new(Section::of(&cap), None);
        let model = InView::new(Section::of(&effort), None);
        let memory = InView::new(Section::Memory, None);

        // A value typed in one section stays while another is in front.
        let typed = Open {
            value: Some(&cap),
            ..Open::default()
        };
        assert_eq!(typed.topmost(&safety), Some(Begun::Value));
        assert_eq!(typed.topmost(&model), None);
        assert_eq!(typed.topmost(&memory), None);

        // So does a change that waits for a word.
        let held = Open {
            word: Some(&cap),
            ..Open::default()
        };
        assert_eq!(held.topmost(&safety), Some(Begun::Word));
        assert_eq!(held.topmost(&memory), None);

        // And a fact's field.
        let fact = Open {
            fact: true,
            ..Open::default()
        };
        assert_eq!(fact.topmost(&memory), Some(Begun::Fact));
        assert_eq!(fact.topmost(&safety), None);
        assert_eq!(Open::default().topmost(&safety), None);
    }

    #[test]
    fn escape_takes_what_is_seen_before_what_is_not() {
        let cap = setting("spend cap", "Safety", None);
        let effort = setting("effort", "Model", Some("demo"));
        let all = Open {
            word: Some(&cap),
            value: Some(&effort),
            fact: true,
        };
        let shows = |section: Section| InView::new(section, None);
        assert_eq!(all.topmost(&shows(Section::of(&cap))), Some(Begun::Word));
        assert_eq!(
            all.topmost(&shows(Section::of(&effort))),
            Some(Begun::Value)
        );
        assert_eq!(all.topmost(&shows(Section::Memory)), Some(Begun::Fact));
        assert_eq!(all.topmost(&shows(Section::File)), None);
    }

    #[test]
    fn a_search_shows_what_it_found_and_not_the_section_behind_it() {
        let cap = setting("spend cap", "Safety", None);
        let open = Open {
            value: Some(&cap),
            fact: true,
            ..Open::default()
        };
        let found = |typed: &str| InView::new(Section::Memory, Query::new(typed));
        assert_eq!(open.topmost(&found("cap")), Some(Begun::Value));
        assert_eq!(open.topmost(&found("temperature")), None);
        // The memory is named by a search and not shown.
        assert_eq!(open.topmost(&found("memory")), None);
        // With nothing looked for, the section is there again.
        assert_eq!(open.topmost(&found("  ")), Some(Begun::Fact));
    }

    #[test]
    fn the_same_setting_of_several_providers_is_said_once() {
        let entries = [
            setting("model", "Model", Some("demo")),
            setting("temperature", "Model", Some("demo")),
            setting("provider", "Model", None),
            setting("model", "Model", Some("other")),
            setting("temperature", "Model", Some("other")),
        ];
        let entries: Vec<&Entry> = entries.iter().collect();
        let found = families(&entries);
        let said: Vec<(&str, Vec<Option<&str>>, bool)> = found
            .iter()
            .map(|family| {
                (
                    family.name,
                    family
                        .members
                        .iter()
                        .map(|member| member.provider.as_deref())
                        .collect(),
                    family.of_providers,
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                ("model", vec![Some("demo"), Some("other")], true),
                ("temperature", vec![Some("demo"), Some("other")], true),
                ("provider", vec![None], false),
            ]
        );
    }

    #[test]
    fn settings_of_no_provider_or_of_another_sentence_stay_apart() {
        let alone = [
            setting("approval", "Safety", None),
            setting("approval", "Safety", None),
        ];
        let alone: Vec<&Entry> = alone.iter().collect();
        assert_eq!(families(&alone).len(), 2);

        let other = Entry {
            about: Arc::from("Something else."),
            ..setting("cap", "Safety", Some("other"))
        };
        let apart = [setting("cap", "Safety", Some("demo")), other];
        let apart: Vec<&Entry> = apart.iter().collect();
        assert_eq!(families(&apart).len(), 2);
    }

    #[test]
    fn enter_saves_where_there_is_a_file_to_save_to() {
        let at_once = Entry {
            at_once: true,
            ..Entry::default()
        };
        let at_a_start = Entry::default();
        assert_eq!(keeps_on_enter(&at_once, true), Keep::Saved);
        assert_eq!(keeps_on_enter(&at_a_start, true), Keep::Saved);
        // With no file of the app's own, for now is the one way that
        // counts.
        assert_eq!(keeps_on_enter(&at_once, false), Keep::ThisRun);
        assert_eq!(keeps_on_enter(&at_a_start, false), Keep::Saved);
    }
}
