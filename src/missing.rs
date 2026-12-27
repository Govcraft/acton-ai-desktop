//! What the setup names and a chat goes without, because it did not work
//! when the engine started.
//!
//! A server that is down, or a folder of skills that has moved, is no
//! reason to have no chat at all. The engine starts without it and says so
//! ([`LaunchEvent`]). What is here keeps that as data, so that a front end
//! can say what is missing. It is tried again when the next engine starts,
//! which is with the next chat.

use std::path::Path;
use std::sync::Arc;

use acton_ai::launch::LaunchEvent;

use crate::servers;

/// An MCP server that did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Its name in the setup.
    pub name: Arc<str>,
    /// Why, in the engine's words.
    pub why: Arc<str>,
}

/// A path for skills that could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skills {
    /// The path, as it was looked for.
    pub path: Arc<Path>,
    /// Why, in the engine's words.
    pub why: Arc<str>,
}

/// Everything an engine started without.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// The servers whose tools the model does not have.
    pub servers: Arc<[Server]>,
    /// The paths whose skills the model does not have.
    pub skills: Arc<[Skills]>,
}

impl Missing {
    /// What `events` say was left out. `clean` takes the keys the engine
    /// knows out of a text, and gives nothing where there are none.
    #[must_use]
    pub fn told_by(events: &[LaunchEvent], clean: impl Fn(&str) -> Option<String>) -> Self {
        let why = |reason: &str| {
            let reason = without_paths(reason);
            Arc::from(clean(&reason).unwrap_or(reason))
        };
        Self {
            servers: events
                .iter()
                .filter_map(|event| match event {
                    LaunchEvent::McpServerFailed { server, reason, .. } => Some(Server {
                        name: Arc::from(server.as_str()),
                        why: why(reason),
                    }),
                    _ => None,
                })
                .collect(),
            skills: events
                .iter()
                .filter_map(|event| match event {
                    LaunchEvent::SkillPathFailed { path, reason, .. } => Some(Skills {
                        path: Arc::from(path.as_path()),
                        why: why(reason),
                    }),
                    _ => None,
                })
                .collect(),
        }
    }
}

/// `text` with every address in it cut down to its host. A setup may have a
/// key in the rest of a server's address, and an error about a connection
/// that failed names all of it.
fn without_paths(text: &str) -> String {
    const MARK: &str = "://";
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        let (before, address) = rest.split_at(at + MARK.len());
        let ends = |character: char| character.is_whitespace() || "()<>\"'`".contains(character);
        let (address, after) = address.split_at(address.find(ends).unwrap_or(address.len()));
        kept.push_str(before);
        kept.push_str(servers::host(address));
        rest = after;
    }
    kept.push_str(rest);
    kept
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn failed(server: &str, reason: &str) -> LaunchEvent {
        LaunchEvent::McpServerFailed {
            server: server.to_owned(),
            reason: reason.to_owned(),
            text: format!("Left out: {reason}"),
        }
    }

    #[test]
    fn what_was_left_out_is_kept_apart_from_what_else_was_said() {
        let events = [
            LaunchEvent::Safeguard {
                text: "Commands cannot list this folder.".to_owned(),
            },
            failed("notes", "it is not there"),
            LaunchEvent::SkillPathFailed {
                path: PathBuf::from("/srv/skills"),
                reason: "nothing is there".to_owned(),
                text: String::new(),
            },
        ];

        let missing = Missing::told_by(&events, |_| None);

        assert_eq!(
            missing.servers[..],
            [Server {
                name: Arc::from("notes"),
                why: Arc::from("it is not there"),
            }]
        );
        assert_eq!(
            missing.skills[..],
            [Skills {
                path: Arc::from(Path::new("/srv/skills")),
                why: Arc::from("nothing is there"),
            }]
        );
        assert_eq!(Missing::told_by(&events[..1], |_| None), Missing::default());
    }

    #[test]
    fn a_reason_holds_no_key() {
        let reason = "no route for url (https://dana:pw@mcp.example.com:8443/sse?token=abc) \
                      nor http://localhost/x, and sk-known";
        let clean = |text: &str| Some(text.replace("sk-known", "[key]"));

        let missing = Missing::told_by(&[failed("docs", reason)], clean);

        assert_eq!(
            &*missing.servers[0].why,
            "no route for url (https://mcp.example.com:8443) nor http://localhost and [key]"
        );
    }

    #[test]
    fn a_reason_without_an_address_stays_as_it_is() {
        for reason in ["", "No such file or directory (os error 2)", "a: b/c"] {
            assert_eq!(without_paths(reason), reason);
        }
    }
}
