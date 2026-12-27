//! The MCP servers of a setup, and which of the model's tools are theirs.
//!
//! The engine starts the servers a setup names, supervises them and gives
//! the model their tools. What is here says which server a tool belongs to
//! and where that server is, so that a front end can say who a call is
//! really given to.
//!
//! That matters for the question about a call. The built-in tools work in
//! one folder and, where there is a sandbox, inside it. A server is a
//! program of its own, or a machine somewhere else. Neither the folder nor
//! the sandbox holds it, and a question must not say that they do.

use std::path::Path;
use std::sync::Arc;

use acton_ai::config::{ActonAIConfig, McpServerConfig};
use acton_ai::mcp::prefixed_tool_name;
use acton_ai::prelude::ActonAI;

/// Where a server is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whereabouts {
    /// A program on this computer, by the command that starts it. Its
    /// arguments are left out: a setup may have a key among them.
    Program(Arc<str>),
    /// A server that was running already, by its host. The rest of its
    /// address is left out for the same reason.
    Host(Arc<str>),
}

/// A server a setup names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// Its name in the setup.
    pub name: Arc<str>,
    /// Where it is.
    pub whereabouts: Whereabouts,
}

/// A server the engine is connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Its name in the setup.
    pub name: Arc<str>,
    /// Where it is.
    pub whereabouts: Whereabouts,
    /// The tools it offers the model, by the names the model calls them.
    pub tools: Arc<[Arc<str>]>,
    /// What the engine said about it when it started it, a sentence each.
    pub notices: Arc<[Arc<str>]>,
}

impl Server {
    /// The names of its tools as the server itself has them: without what
    /// the engine puts in front to tell the servers' tools apart.
    pub fn own_names(&self) -> impl Iterator<Item = &str> {
        let front = front(&self.name);
        self.tools
            .iter()
            .map(move |tool| tool.strip_prefix(&*front).unwrap_or(tool))
    }
}

/// What the engine puts in front of the name of a server's tool.
fn front(server: &str) -> String {
    prefixed_tool_name(server, "")
}

/// The host of an address, without a name or password in front of it.
pub(crate) fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

/// Where the setup says a server is.
fn whereabouts(server: &McpServerConfig) -> Whereabouts {
    match (&server.command, &server.url) {
        (Some(command), _) => Whereabouts::Program(Arc::from(command.trim())),
        (None, url) => {
            Whereabouts::Host(Arc::from(host(url.as_deref().unwrap_or_default().trim())))
        }
    }
}

/// The servers a setup names, sorted by name.
#[must_use]
pub fn named(config: &ActonAIConfig) -> Vec<Named> {
    let mut named: Vec<Named> = config
        .mcp_servers
        .iter()
        .map(|(name, server)| Named {
            name: Arc::from(name.as_str()),
            whereabouts: whereabouts(server),
        })
        .collect();
    named.sort_by(|a, b| a.name.cmp(&b.name));
    named
}

/// Has each server that is a program start in `folder`, unless the setup
/// says where it starts.
///
/// The `acton-ai` command starts a server in the folder the command itself
/// was started in, which is the folder the chat is about. A window is often
/// started from somewhere else and given its folder afterwards.
#[must_use]
pub fn started_in(mut config: ActonAIConfig, folder: &Path) -> ActonAIConfig {
    for server in config.mcp_servers.values_mut() {
        if server.command.is_some() && server.cwd.is_none() {
            server.cwd = Some(folder.to_owned());
        }
    }
    config
}

/// The place in `servers` of the one that `tool` belongs to, by the name
/// the model calls it. `None` for a tool that is no server's.
///
/// One server's name can be the start of another's, so the longest that
/// fits is the one.
fn owner(servers: &[Named], tool: &str) -> Option<usize> {
    servers
        .iter()
        .enumerate()
        .map(|(at, server)| (at, front(&server.name)))
        .filter(|(_, front)| tool.starts_with(front))
        .max_by_key(|(_, front)| front.len())
        .map(|(at, _)| at)
}

/// The servers of `named` with the tools that are theirs.
fn with_tools<'a>(
    named: &[Named],
    tools: impl Iterator<Item = &'a str>,
    notices: impl Fn(&str) -> Vec<String>,
) -> Arc<[Server]> {
    let mut theirs: Vec<Vec<Arc<str>>> = vec![Vec::new(); named.len()];
    for tool in tools {
        if let Some(at) = owner(named, tool) {
            theirs[at].push(Arc::from(tool));
        }
    }
    named
        .iter()
        .zip(theirs)
        .map(|(server, tools)| Server {
            name: Arc::clone(&server.name),
            whereabouts: server.whereabouts.clone(),
            tools: tools.into(),
            notices: notices(&server.name).into_iter().map(Arc::from).collect(),
        })
        .collect()
}

/// The servers the engine is connected to, with the tools each offers.
#[must_use]
pub fn connected(ai: &ActonAI, named: &[Named]) -> Arc<[Server]> {
    let Some(mcp) = ai.mcp() else {
        return Arc::default();
    };
    let up: Vec<Named> = named
        .iter()
        .filter(|server| mcp.server(&server.name).is_some())
        .cloned()
        .collect();
    with_tools(
        &up,
        mcp.configs().map(|(name, _)| name.as_str()),
        |server| ai.mcp_launch_notices(server),
    )
}

/// The server that `tool` belongs to, by the name the model calls it.
/// `None` for a tool of the engine's own.
#[must_use]
pub fn behind<'a>(servers: &'a [Server], tool: &str) -> Option<&'a Server> {
    servers
        .iter()
        .find(|server| server.tools.iter().any(|theirs| &**theirs == tool))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(text: &str) -> ActonAIConfig {
        acton_ai::config::from_str(text).expect("the test's setup parses")
    }

    const TWO: &str = r#"
[mcp_servers.notes]
command = "note-server"
args = ["--key", "not-to-be-shown"]

[mcp_servers.docs]
url = "https://dana:secret@mcp.example.com:8443/sse?token=not-to-be-shown"
"#;

    #[test]
    fn a_server_is_named_by_where_it_is_and_by_nothing_that_could_be_a_key() {
        let named = named(&setup(TWO));

        assert_eq!(
            named,
            [
                Named {
                    name: Arc::from("docs"),
                    whereabouts: Whereabouts::Host(Arc::from("mcp.example.com:8443")),
                },
                Named {
                    name: Arc::from("notes"),
                    whereabouts: Whereabouts::Program(Arc::from("note-server")),
                },
            ]
        );
    }

    #[test]
    fn a_host_is_read_from_any_address() {
        assert_eq!(host("http://127.0.0.1:8123/mcp"), "127.0.0.1:8123");
        assert_eq!(host("https://mcp.example.com"), "mcp.example.com");
        assert_eq!(host("https://mcp.example.com?key=a@b"), "mcp.example.com");
        assert_eq!(host("mcp.example.com/sse"), "mcp.example.com");
        assert_eq!(host(""), "");
    }

    #[test]
    fn a_program_starts_in_the_folder_unless_the_setup_says_where() {
        let config = setup(&format!(
            "{TWO}\n[mcp_servers.placed]\ncommand = \"other\"\ncwd = \"/srv\"\n"
        ));

        let started = started_in(config, Path::new("/home/dana/work"));

        let cwd = |name: &str| started.mcp_servers[name].cwd.as_deref();
        assert_eq!(cwd("notes"), Some(Path::new("/home/dana/work")));
        assert_eq!(cwd("placed"), Some(Path::new("/srv")));
        // One that is reached over the network has no folder.
        assert_eq!(cwd("docs"), None);
    }

    #[test]
    fn a_tool_belongs_to_the_server_it_is_named_after() {
        let named: Vec<Named> = ["my", "my.docs", "my__docs__old"]
            .into_iter()
            .map(|name| Named {
                name: Arc::from(name),
                whereabouts: Whereabouts::Program(Arc::from("server")),
            })
            .collect();
        let tools = [
            "mcp__my__read",
            "mcp__my_docs__find",
            "mcp__my__docs__old__find",
            "bash",
        ];

        let servers = with_tools(&named, tools.into_iter(), |server| {
            if server == "my" {
                vec!["Started without a key.".to_owned()]
            } else {
                Vec::new()
            }
        });

        let name = |tool: &str| behind(&servers, tool).map(|server| &*server.name);
        assert_eq!(name("mcp__my__read"), Some("my"));
        assert_eq!(name("mcp__my_docs__find"), Some("my.docs"));
        assert_eq!(name("mcp__my__docs__old__find"), Some("my__docs__old"));
        assert_eq!(name("bash"), None);
        assert_eq!(name("mcp__gone__read"), None);
        assert_eq!(servers[0].own_names().collect::<Vec<_>>(), ["read"]);
        assert_eq!(servers[1].own_names().collect::<Vec<_>>(), ["find"]);
        assert_eq!(servers[0].notices.len(), 1);
        assert!(servers[1].notices.is_empty());
    }
}
