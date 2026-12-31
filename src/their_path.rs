//! The folders commands are found in when the app was not started from a
//! terminal.
//!
//! From the Finder, the Dock or a menu the app gets the desktop's `PATH`, and
//! what a person installed for themselves is often not in it: `cargo`, `npx`
//! or anything from Homebrew. So the app asks their shell, once, before it
//! starts anything. Without an answer it goes on with the `PATH` it has, and
//! keeps the reason for whoever wonders why a command is not found.

use std::sync::OnceLock;

use acton_ai::login_shell;

/// Why this process has no more than the desktop's `PATH`.
static NO_ANSWER: OnceLock<String> = OnceLock::new();

/// Gives this process the `PATH` of the person's terminal, when it was not
/// started from one. It waits for their shell for as long as
/// [`login_shell::WITHIN`].
///
/// # Safety
///
/// No other thread may run: another could be reading the environment while
/// this changes it.
pub unsafe fn take_over() {
    if !login_shell::is_wanted() {
        return;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let asked = match runtime {
        Ok(runtime) => runtime
            .block_on(login_shell::path(login_shell::WITHIN))
            .map_err(|why| why.to_string()),
        Err(why) => Err(why.to_string()),
    };
    match asked {
        // SAFETY: the runtime above ran on this thread and is gone, and the
        // caller has no other thread.
        Ok(path) => unsafe { std::env::set_var("PATH", path) },
        Err(why) => {
            let _first = NO_ANSWER.set(words(&why, &std::env::var("PATH").unwrap_or_default()));
        }
    }
}

/// What to tell a person whose command is not found. `None` when this
/// process has the `PATH` it should.
#[must_use]
pub fn no_answer() -> Option<&'static str> {
    NO_ANSWER.get().map(String::as_str)
}

fn words(why: &str, path: &str) -> String {
    format!(
        "The app was not started from a terminal, so it asked your shell where your commands are. \
         It got no answer: {why}. Commands are looked for only in {path}. To use the ones from \
         your terminal, start the app there."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_is_told_why_and_where_commands_are_looked_for() {
        let said = words("the shell ended", "/usr/bin:/bin");
        assert!(said.contains("no answer: the shell ended. "), "{said}");
        assert!(said.contains("only in /usr/bin:/bin. "), "{said}");
    }
}
