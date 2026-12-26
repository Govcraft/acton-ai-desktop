//! The engine's ChatGPT sign-in, as this app uses it.
//!
//! The engine does the signing in: `acton_ai::chatgpt` registers the app
//! with the person's account, keeps the tokens and renews them. This module
//! says under which name and in which folder, turns what the engine reports
//! into what the sign-in's state machine understands, and holds the two
//! things the engine leaves to an app: opening the browser, and giving a
//! sign-in up while it waits.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use acton_ai::chatgpt::{
    AccountStatus, ChatGptApp, ChatGptError, ChatGptErrorKind, Endpoints, SessionStatus, SignIn,
    SignedOut,
};
use acton_reactive::prelude::runtime::sync::oneshot;
use futures::future::{self, Either};

use super::state::{Ended, PlanModel, Saved, Who};
use crate::setup::APP;

/// The name the app registers under. The person sees it on OpenAI's page
/// when they approve the sign-in, so it is the same on every machine.
pub const NAME: &str = "Acton AI Desktop";

/// The folder of the sign-in inside the app's configuration folder. It is
/// the app's own: the `acton-ai` command signs in separately, in its own.
const FOLDER: &str = "chatgpt";

/// Names a stand-in for OpenAI on this machine, for tests. Only an address
/// on this machine is taken.
pub const STAND_IN: &str = "ACTON_AI_DESKTOP_CHATGPT_STAND_IN";

/// The folder a sign-in with a stand-in is kept in, inside the app's
/// folder. A stand-in must never write over the person's real sign-in.
const STAND_IN_FOLDER: &str = "chatgpt-stand-in";

/// The `acton-ai` command's name for its own configuration folder, where
/// it keeps its own sign-in.
const COMMAND: &str = "acton-ai";

/// Where the sign-in is kept, if the system has a place for the app's
/// configuration. A sign-in with a stand-in has a folder of its own.
#[must_use]
pub fn credentials(config_dir: Option<&Path>, stand_in: bool) -> Option<PathBuf> {
    let folder = if stand_in { STAND_IN_FOLDER } else { FOLDER };
    config_dir.map(|dir| dir.join(APP).join(folder))
}

/// Every folder a ChatGPT sign-in can be kept in on a machine with this
/// configuration folder: the app's, the app's for a stand-in, and the
/// `acton-ai` command's. A model's tools get none of them.
#[must_use]
pub fn sign_ins(config_dir: Option<&Path>) -> Vec<PathBuf> {
    credentials(config_dir, false)
        .into_iter()
        .chain(credentials(config_dir, true))
        .chain(config_dir.map(|dir| dir.join(COMMAND).join(FOLDER)))
        .collect()
}

/// Every folder a ChatGPT sign-in can be kept in on this machine.
#[must_use]
pub fn sign_ins_here() -> Vec<PathBuf> {
    sign_ins(dirs::config_dir().as_deref())
}

/// The stand-in this run of the app was told to use in OpenAI's place.
#[must_use]
pub fn stand_in_here() -> Option<String> {
    std::env::var(STAND_IN).ok()
}

/// Why a stand-in address was not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotThisMachine(pub String);

/// Checks the address of a stand-in: plain http to a numbered port on this
/// machine, and nothing after it.
///
/// A sign-in sends the person's token to whoever answers. A stand-in is
/// for tests on this machine, so an address anywhere else is refused
/// rather than used, and the app never falls back to it quietly.
///
/// # Errors
///
/// When the address is anything else.
pub fn stand_in(address: &str) -> Result<&str, NotThisMachine> {
    let refuse = || NotThisMachine(address.to_owned());
    let address = address.trim();
    let authority = address
        .strip_prefix("http://")
        .ok_or_else(refuse)?
        .trim_end_matches('/');
    let here = authority.parse::<SocketAddr>().map_or_else(
        |_| {
            authority
                .strip_prefix("localhost:")
                .is_some_and(|port| port.parse::<u16>().is_ok())
        },
        |socket| socket.ip().is_loopback(),
    );
    here.then_some(address.trim_end_matches('/'))
        .ok_or_else(refuse)
}

/// The app as it signs in: its name, its folder, and OpenAI unless a
/// stand-in on this machine is named.
///
/// # Errors
///
/// Says why the sign-in cannot be used: the system has no folder for it,
/// or the stand-in named is not on this machine.
pub fn app(
    credentials: Option<PathBuf>,
    stand_in_named: Option<&str>,
) -> Result<ChatGptApp, String> {
    let credentials = credentials
        .ok_or_else(|| "the system has no folder for the app's configuration".to_owned())?;
    let app = ChatGptApp::new(NAME, credentials);
    match stand_in_named {
        None => Ok(app),
        Some(named) => match stand_in(named) {
            Ok(base) => Ok(app.with_endpoints(Endpoints::stand_in(base))),
            Err(NotThisMachine(address)) => Err(format!(
                "{STAND_IN} names `{address}`, which is not a port on this machine. A stand-in \
                 is for tests here, and a sign-in is never sent anywhere else in OpenAI's place"
            )),
        },
    }
}

/// The app as it signs in on this machine.
///
/// # Errors
///
/// As [`app`].
pub fn app_here() -> Result<ChatGptApp, String> {
    let stand_in = stand_in_here();
    app(
        credentials(dirs::config_dir().as_deref(), stand_in.is_some()),
        stand_in.as_deref(),
    )
}

/// The account an engine status names.
#[must_use]
pub fn who(account: AccountStatus) -> Who {
    Who {
        email: account.email.map(Arc::from),
        plan: account.plan_enabled,
        untold: account.first_time,
    }
}

/// The saved sign-in an engine status describes.
#[must_use]
pub fn saved(status: SessionStatus) -> Option<Saved> {
    status.account.map(|account| Saved {
        email: account.email.map(Arc::from),
        signed_in: account.signed_in,
        plan: account.plan_enabled,
        untold: account.first_time,
    })
}

/// Why an attempt ended with nobody signed in.
#[must_use]
pub fn ended(error: &ChatGptError) -> Ended {
    match &error.kind {
        ChatGptErrorKind::Cancelled => Ended::Cancelled,
        ChatGptErrorKind::Declined => Ended::Declined,
        ChatGptErrorKind::TimedOut => Ended::TookTooLong,
        ChatGptErrorKind::AccountMismatch => Ended::OtherAccount,
        _ => Ended::Failed(Arc::from(error.to_string())),
    }
}

/// The name a model is shown by: its own, or the one it is asked for with
/// when it has none.
#[must_use]
pub fn shown_as<'a>(slug: &'a str, display_name: &'a str) -> &'a str {
    if display_name.trim().is_empty() {
        slug
    } else {
        display_name
    }
}

/// The plan's models, for showing.
#[must_use]
pub fn models(listed: Vec<acton_ai::chatgpt::PlanModel>) -> Arc<[PlanModel]> {
    listed
        .into_iter()
        .map(|model| PlanModel {
            name: Arc::from(shown_as(&model.slug, &model.display_name)),
            slug: Arc::from(model.slug),
        })
        .collect()
}

/// Whether a sign-out is over at OpenAI too: it confirmed it, or nobody
/// was signed in and there was nothing to confirm.
#[must_use]
pub const fn confirmed(was_signed_in: bool, revoked: bool) -> bool {
    revoked || !was_signed_in
}

/// Whether OpenAI confirmed a sign-out.
#[must_use]
pub const fn sign_out_confirmed(signed_out: &SignedOut) -> bool {
    confirmed(signed_out.was_signed_in, signed_out.revoked)
}

/// Waits for a sign-in to end, and gives it up when asked to.
///
/// `give_up` fires when the person cancels, and also when its sender is
/// dropped because the actor that held it is gone. The sign-in is then
/// cancelled, which closes the local address the browser returns to, and
/// its own end is still waited for: the person can finish in the browser
/// in the moment they cancel, and a sign-in that got through is reported
/// as one.
pub async fn concluded(sign_in: SignIn, give_up: oneshot::Receiver<()>) -> Result<Who, Ended> {
    let canceller = sign_in.canceller();
    let finished = Box::pin(sign_in.finished());
    let outcome = match future::select(finished, give_up).await {
        Either::Left((outcome, _)) => outcome,
        Either::Right((_, finished)) => {
            canceller.cancel().await;
            finished.await
        }
    };
    outcome.map(who).map_err(|error| ended(&error))
}

/// Opens a page in the person's browser.
#[derive(Clone)]
pub struct Browser(Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").finish_non_exhaustive()
    }
}

impl Browser {
    /// A browser that is opened by calling `open`, which says whether one
    /// was started. Tests give one that plays the person.
    pub fn new(open: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(open))
    }

    /// The system's own way of opening a page.
    ///
    /// The address is never logged. It names the attempt, and when
    /// somebody signs in again while a sign-in is still saved (to allow
    /// plan usage, say) the engine adds their ID token to it as a hint of
    /// who they are. That token says who the person is and is no key to
    /// their plan, but it is theirs. The address goes to the opener as an
    /// argument, where other programs of the same user can see it while
    /// the opener runs, and to the clipboard when the person asks for it.
    /// Whether the hint can be left out is the engine's to decide.
    ///
    /// The answer says only that the opener started, not that a browser
    /// showed the page.
    #[must_use]
    pub fn system() -> Self {
        Self::new(|url| {
            let mut command = opener(url);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match command.spawn() {
                Ok(mut child) => {
                    // The opener is a short-lived helper on most systems.
                    // Its end is collected off the workers, when it comes.
                    std::thread::spawn(move || drop(child.wait()));
                    true
                }
                Err(error) => {
                    tracing::warn!(%error, "no browser could be started for the sign-in page");
                    false
                }
            }
        })
    }

    /// Opens `url`. Returns whether a browser was started.
    #[must_use]
    pub fn open(&self, url: &str) -> bool {
        (self.0)(url)
    }
}

#[cfg(target_os = "macos")]
fn opener(url: &str) -> Command {
    let mut command = Command::new("open");
    command.arg(url);
    command
}

#[cfg(target_os = "windows")]
fn opener(url: &str) -> Command {
    let mut command = Command::new("rundll32");
    command.args(["url.dll,FileProtocolHandler", url]);
    command
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn opener(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_is_kept_in_the_apps_own_folder() {
        let config = Some(Path::new("/home/dana/.config"));
        assert_eq!(
            credentials(config, false),
            Some(PathBuf::from("/home/dana/.config/acton-ai-desktop/chatgpt"))
        );
        assert_eq!(credentials(None, false), None);
    }

    #[test]
    fn a_stand_in_never_shares_the_real_sign_ins_folder() {
        let config = Some(Path::new("/home/dana/.config"));
        assert_eq!(
            credentials(config, true),
            Some(PathBuf::from(
                "/home/dana/.config/acton-ai-desktop/chatgpt-stand-in"
            ))
        );
        assert_ne!(credentials(config, true), credentials(config, false));
    }

    #[test]
    fn every_sign_in_on_the_machine_is_kept_from_the_tools() {
        assert_eq!(
            sign_ins(Some(Path::new("/home/dana/.config"))),
            [
                "/home/dana/.config/acton-ai-desktop/chatgpt",
                "/home/dana/.config/acton-ai-desktop/chatgpt-stand-in",
                "/home/dana/.config/acton-ai/chatgpt",
            ]
            .map(PathBuf::from)
        );
        assert!(sign_ins(None).is_empty());
    }

    #[test]
    fn a_stand_in_on_this_machine_is_taken() {
        for address in [
            "http://127.0.0.1:4000",
            "http://127.0.0.1:4000/",
            "http://localhost:4000",
            "http://[::1]:4000",
            " http://127.0.0.9:1 ",
        ] {
            assert!(stand_in(address).is_ok(), "{address}");
        }
        assert_eq!(
            stand_in("http://127.0.0.1:4000/"),
            Ok("http://127.0.0.1:4000")
        );
    }

    #[test]
    fn a_stand_in_anywhere_else_is_refused() {
        for address in [
            "",
            "127.0.0.1:4000",
            "https://127.0.0.1:4000",
            "http://127.0.0.1",
            "http://localhost",
            "http://192.168.1.20:4000",
            "http://example.com:4000",
            "http://auth.openai.com:80",
            "https://auth.openai.com",
            "http://localhost.example.com:4000",
            "http://localhost:4000@example.com:80",
            "http://dana@127.0.0.1:4000",
            "http://127.0.0.1:4000/elsewhere",
            "http://127.0.0.1:4000?to=example.com",
            "http://localhost:port",
        ] {
            assert_eq!(
                stand_in(address),
                Err(NotThisMachine(address.to_owned())),
                "{address}"
            );
        }
    }

    #[test]
    fn the_app_signs_in_under_its_own_name_or_says_why_it_cannot() {
        let folder = Some(PathBuf::from("/home/dana/.config/acton-ai-desktop/chatgpt"));
        assert!(app(folder.clone(), None).is_ok());
        assert!(app(folder.clone(), Some("http://127.0.0.1:4000")).is_ok());

        let refused = app(folder, Some("http://example.com:4000")).expect_err("not this machine");
        assert!(refused.contains("example.com"), "{refused}");
        assert!(refused.contains(STAND_IN), "{refused}");

        let nowhere = app(None, None).expect_err("no folder");
        assert!(nowhere.contains("no folder"), "{nowhere}");
    }

    #[test]
    fn an_attempt_ends_for_a_reason_the_window_can_say() {
        let ended_of = |kind: ChatGptErrorKind| ended(&ChatGptError::new(kind));
        assert_eq!(ended_of(ChatGptErrorKind::Cancelled), Ended::Cancelled);
        assert_eq!(ended_of(ChatGptErrorKind::Declined), Ended::Declined);
        assert_eq!(ended_of(ChatGptErrorKind::TimedOut), Ended::TookTooLong);
        assert_eq!(
            ended_of(ChatGptErrorKind::AccountMismatch),
            Ended::OtherAccount
        );
        let Ended::Failed(why) = ended_of(ChatGptErrorKind::Network {
            message: "no route".to_owned(),
        }) else {
            panic!("a network failure is a failure");
        };
        assert!(why.contains("no route"), "{why}");
    }

    #[test]
    fn a_model_with_no_name_to_show_goes_by_the_name_it_is_asked_for_with() {
        assert_eq!(shown_as("gpt-stand-in", "Stand-in"), "Stand-in");
        assert_eq!(shown_as("gpt-bare", " "), "gpt-bare");
        assert_eq!(shown_as("gpt-bare", ""), "gpt-bare");
    }

    #[test]
    fn a_sign_out_with_nobody_signed_in_has_nothing_to_confirm() {
        assert!(confirmed(true, true));
        assert!(confirmed(false, false));
        assert!(!confirmed(true, false));
    }
}
