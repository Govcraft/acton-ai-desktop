//! What the command line asked for.
//!
//! Reading it changes nothing and starts nothing, so `--help`, `--version`
//! and a mistyped option are settled before any file is opened.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// The option that starts the app on its built-in scripted model.
const SCRIPTED: &str = "--scripted";

/// The option that names the folder the model's tools work in.
const WORKSPACE: &str = "--workspace";

/// What `--help` prints.
pub const HELP: &str = "\
A desktop app for acton-ai: chat with a model that works in a folder of yours

Usage: acton-ai-desktop [OPTIONS]

Options:
      --workspace <DIR>  Let the model's tools work in this folder instead of
                         the one the app is started in
      --scripted         Look around with four built-in answers and no model.
                         Reads no setup file and saves no chat
  -h, --help             Print this help
  -V, --version          Print the version";

/// What `--version` prints: the whole version, so that a candidate says which
/// one it is.
pub const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("APP_VERSION"));

/// What to do about the command line.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    /// Open the window.
    Open(Options),
    /// Print this and end.
    Print(&'static str),
}

/// How to open the window.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The built-in scripted model instead of the setup files.
    pub scripted: bool,
    /// The folder for the model's tools.
    pub workspace: Option<PathBuf>,
}

/// Why the app does not open.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The app has no such option, or takes no such word.
    Unknown(OsString),
    /// `--workspace` came without a folder.
    NoFolder,
}

impl std::error::Error for Refused {}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // As Rust writes a string: what was typed can hold anything.
            Self::Unknown(what) => write!(f, "{what:?} is not an option of this app")?,
            Self::NoFolder => write!(f, "{WORKSPACE} needs a folder")?,
        }
        write!(f, ". See acton-ai-desktop --help")
    }
}

/// Reads the arguments after the program's name. The first one that asks
/// to print something, or that the app does not know, decides.
///
/// # Errors
///
/// Says what is wrong with the command line. Nothing is ignored: a word
/// the app passed over would leave the person believing it was followed.
pub fn read(arguments: impl IntoIterator<Item = OsString>) -> Result<Asked, Refused> {
    let mut arguments = arguments.into_iter();
    let mut options = Options::default();
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("-h" | "--help") => return Ok(Asked::Print(HELP)),
            Some("-V" | "--version") => return Ok(Asked::Print(VERSION)),
            Some(SCRIPTED) => options.scripted = true,
            Some(WORKSPACE) => {
                // What starts with a dash is the next option. A folder with
                // such a name can be written `./--name` or after `=`.
                let folder = arguments
                    .next()
                    .filter(|next| !next.as_encoded_bytes().starts_with(b"-"));
                options.workspace = Some(folder_in(folder.as_deref())?);
            }
            _ => match after_equals(&argument) {
                Some(folder) => options.workspace = Some(folder_in(Some(&folder))?),
                None => return Err(Refused::Unknown(argument)),
            },
        }
    }
    Ok(Asked::Open(options))
}

fn folder_in(named: Option<&OsStr>) -> Result<PathBuf, Refused> {
    named
        .filter(|named| !named.is_empty())
        .map(PathBuf::from)
        .ok_or(Refused::NoFolder)
}

/// The folder in `--workspace=DIR`. Its name need not be Unicode, so on
/// Unix it is taken from the bytes.
#[cfg(unix)]
fn after_equals(argument: &OsStr) -> Option<OsString> {
    use std::os::unix::ffi::OsStrExt as _;

    let folder = argument
        .as_bytes()
        .strip_prefix(WORKSPACE.as_bytes())?
        .strip_prefix(b"=")?;
    Some(OsStr::from_bytes(folder).to_owned())
}

/// The folder in `--workspace=DIR`.
#[cfg(not(unix))]
fn after_equals(argument: &OsStr) -> Option<OsString> {
    let folder = argument
        .to_str()?
        .strip_prefix(WORKSPACE)?
        .strip_prefix('=')?;
    Some(OsString::from(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(arguments: &[&str]) -> Result<Asked, Refused> {
        read(arguments.iter().map(OsString::from))
    }

    fn opens(scripted: bool, workspace: Option<&str>) -> Result<Asked, Refused> {
        Ok(Asked::Open(Options {
            scripted,
            workspace: workspace.map(PathBuf::from),
        }))
    }

    #[test]
    fn nothing_asked_means_the_setup_files_and_the_folder_the_app_started_in() {
        assert_eq!(line(&[]), opens(false, None));
    }

    #[test]
    fn the_folder_can_be_named_either_way() {
        let named = opens(false, Some("/work/project"));

        assert_eq!(line(&["--workspace", "/work/project"]), named);
        assert_eq!(line(&["--workspace=/work/project"]), named);
        assert_eq!(line(&["--workspace=-odd"]), opens(false, Some("-odd")));
    }

    #[test]
    fn the_scripted_model_and_a_folder_go_together() {
        assert_eq!(
            line(&["--workspace", "/work", "--scripted"]),
            opens(true, Some("/work"))
        );
    }

    #[test]
    fn a_folder_option_with_no_folder_is_refused() {
        for arguments in [
            &["--workspace"][..],
            &["--workspace="],
            &["--workspace", ""],
            &["--workspace", "--scripted"],
        ] {
            assert_eq!(line(arguments), Err(Refused::NoFolder), "{arguments:?}");
        }
    }

    #[test]
    fn help_and_the_version_are_printed_and_open_nothing() {
        for help in ["-h", "--help"] {
            assert_eq!(line(&["--scripted", help]), Ok(Asked::Print(HELP)));
        }
        for version in ["-V", "--version"] {
            assert_eq!(line(&[version]), Ok(Asked::Print(VERSION)));
        }
        assert!(VERSION.starts_with("acton-ai-desktop "));
    }

    #[test]
    fn the_help_names_every_option() {
        for option in [SCRIPTED, WORKSPACE, "--help", "--version"] {
            assert!(HELP.contains(option), "{option}");
        }
    }

    #[test]
    fn what_the_app_does_not_know_is_refused_and_named() {
        for unknown in ["--workspaces", "--session", "/work", "-x", ""] {
            assert_eq!(
                line(&["--scripted", unknown]),
                Err(Refused::Unknown(OsString::from(unknown)))
            );
        }
        let says = Refused::Unknown(OsString::from("--a\u{1b}[2J")).to_string();
        assert!(!says.contains('\u{1b}'), "{says}");
        assert!(says.contains("--help"), "{says}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_whose_name_is_not_unicode_can_be_named() {
        use std::os::unix::ffi::OsStringExt as _;

        let folder = OsString::from_vec(b"/work/\xff".to_vec());
        let joined = OsString::from_vec(b"--workspace=/work/\xff".to_vec());
        let named = Ok(Asked::Open(Options {
            scripted: false,
            workspace: Some(PathBuf::from(&folder)),
        }));

        assert_eq!(read([OsString::from(WORKSPACE), folder]), named);
        assert_eq!(read([joined]), named);
    }
}
