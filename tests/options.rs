//! The program itself, started with options that must end it before it
//! opens a window or any of the person's files.

use std::process::{Command, Output};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// Runs the app with one option and a home folder of its own, and says
/// whether it left anything there. It has no screen to open a window on.
fn run(option: &str) -> Fallible<(Output, bool)> {
    let home = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_acton-ai-desktop"))
        .arg(option)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()?;
    let untouched = std::fs::read_dir(home.path())?.next().is_none();
    Ok((output, untouched))
}

#[test]
fn help_and_the_version_are_printed_and_the_app_ends() -> Fallible<()> {
    for (option, says) in [
        ("--help", "--workspace <DIR>"),
        ("--version", env!("CARGO_PKG_VERSION")),
    ] {
        let (output, untouched) = run(option)?;

        assert!(output.status.success(), "{option}: {output:?}");
        assert!(String::from_utf8(output.stdout)?.contains(says), "{option}");
        assert!(untouched, "{option} left something behind");
    }
    Ok(())
}

#[test]
fn an_unknown_option_is_refused_and_nothing_is_opened() -> Fallible<()> {
    let (output, untouched) = run("--workspaces")?;

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr)?.contains("--workspaces"));
    assert!(untouched);
    Ok(())
}
