//! The ChatGPT sign-in through the real account actor, the engine's real
//! sign-in service and the real engine, without OpenAI.
//!
//! Every test names a stand-in on this machine, so nothing here can reach
//! OpenAI whatever it does. Most use the engine's own stand-in for OpenAI's
//! sign-in service and API, and play the person by opening the sign-in page
//! the app asked a browser for. A few name a port nothing listens on, for
//! what the app does before and without a server.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use acton_ai::prelude::Remedy;
use acton_ai::session::note::TokenCap;
use acton_ai_desktop::account::choice::{self, Choice};
use acton_ai_desktop::account::{
    self, AccountBridge, AccountFeed, AccountIntent, AccountView, Browser, Closing, Ended, Models,
    Notice, Phase, service,
};
use acton_ai_desktop::bridge::Feed;
use acton_ai_desktop::chat::Ending;
use acton_ai_desktop::chat::{ChatView, Intent};
use acton_ai_desktop::engine;
use acton_ai_desktop::models::{self, Blocked, Place, PlanNote, Standing};
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem, Via};
use acton_ai_desktop::trust::{NoFolder, Tools};
use acton_ai_testkit::chatgpt::{Person, StandIn, browse};
use acton_ai_testkit::{MockServer, Round};
use tokio::sync::mpsc;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// A port on this machine that nothing answers on.
const NOBODY_HOME: &str = "http://127.0.0.1:1";

/// How long a test waits for the actors before it fails.
const PATIENCE: Duration = Duration::from_secs(60);

/// A sign-in in a folder of the test's own.
struct Rig {
    account: AccountBridge,
    closing: Closing,
    /// How often a browser was asked for.
    browsers: Arc<AtomicUsize>,
    /// The pages a browser was asked for, oldest first.
    pages: mpsc::UnboundedReceiver<String>,
    folder: tempfile::TempDir,
}

impl Rig {
    fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with(Some(NOBODY_HOME))
    }

    /// A sign-in that goes to `stand_in` in OpenAI's place.
    fn at(stand_in: &StandIn) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with(Some(&stand_in.base))
    }

    fn start_with(stand_in: Option<&str>) -> Result<Self, Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let browsers = Arc::new(AtomicUsize::new(0));
        let asked = Arc::clone(&browsers);
        let (asked_for, pages) = mpsc::unbounded_channel();
        let setup = account::Setup {
            app: service::app(Some(folder.path().join("chatgpt")), stand_in),
            // No test opens a real browser: the page it would show is
            // handed to the test, which plays the person.
            browser: Browser::new(move |url| {
                asked.fetch_add(1, Ordering::SeqCst);
                asked_for.send(url.to_owned()).is_ok()
            }),
            remembered: Some(remembered(folder.path())),
            apart: Some(folder.path().join("no-tools")),
        };
        let (account, closing) = account::begin(setup, &tokio::runtime::Handle::current());
        Ok(Self {
            account,
            closing,
            browsers,
            pages,
            folder,
        })
    }

    async fn until(
        &self,
        what: &str,
        seen: impl Fn(&AccountView) -> bool,
    ) -> Result<AccountView, Box<dyn std::error::Error>> {
        until(self.account.feed.clone(), what, seen).await
    }

    /// The page the app asked a browser for.
    async fn page(&mut self) -> Result<String, Box<dyn std::error::Error>> {
        tokio::time::timeout(PATIENCE, self.pages.recv())
            .await
            .map_err(|_| "no browser was asked for")?
            .ok_or_else(|| "the sign-in stopped before it asked for a browser".into())
    }

    /// Asks to sign in and does what the stand-in's person does on the
    /// page. Returns what the browser showed in the end.
    async fn sign_in(&mut self) -> Result<String, Box<dyn std::error::Error>> {
        self.until("read", signed_out).await?;
        self.account
            .intents
            .send(AccountIntent::SignIn { another: false });
        let page = self.page().await?;
        Ok(browse(&page).await)
    }
}

fn remembered(folder: &Path) -> std::path::PathBuf {
    folder.join("data").join("answering.json")
}

/// Waits until the sign-in looks the way `seen` says.
async fn until(
    mut feed: AccountFeed,
    what: &str,
    seen: impl Fn(&AccountView) -> bool,
) -> Result<AccountView, Box<dyn std::error::Error>> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    })
    .await;
    match waited {
        Ok(Some(view)) => Ok(view),
        Ok(None) => Err(format!("the sign-in stopped before it was {what}").into()),
        Err(_) => Err(format!("the sign-in was never {what}").into()),
    }
}

/// Waits until the conversation looks the way `seen` says.
async fn said(
    feed: &mut Feed,
    what: &str,
    seen: impl Fn(&ChatView) -> bool,
) -> Result<ChatView, Box<dyn std::error::Error>> {
    let waited = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = feed.latest();
            if seen(&view) {
                return Some(view);
            }
            if !feed.changed().await {
                return None;
            }
        }
    })
    .await;
    match waited {
        Ok(Some(view)) => Ok(view),
        Ok(None) => Err(format!("the chat stopped before {what}").into()),
        Err(_) => Err(format!("the chat never showed {what}").into()),
    }
}

fn signed_out(view: &AccountView) -> bool {
    matches!(view.phase, Phase::SignedOut { .. })
}

fn signed_in(view: &AccountView) -> bool {
    matches!(view.phase, Phase::SignedIn { .. })
}

fn listed(view: &AccountView) -> bool {
    matches!(
        &view.phase,
        Phase::SignedIn {
            models: Models::Listed(_),
            ..
        }
    )
}

fn plan(model: &str) -> Choice {
    Choice::Plan {
        model: model.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_shows_who_and_the_models_of_their_plan() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;

    rig.sign_in().await?;

    let view = rig.until("signed in with models", listed).await?;
    let Phase::SignedIn { who, models } = view.phase else {
        unreachable!("the wait above saw it");
    };
    assert_eq!(who.email.as_deref(), Some("user-1@example.com"));
    assert!(who.plan);
    // The person has not been told yet that requests count against their
    // plan: the window says so until they pick a model.
    assert!(who.untold);
    let Models::Listed(models) = models else {
        unreachable!("the wait above saw it");
    };
    // The plan's hidden models are not offered.
    let slugs: Vec<_> = models.iter().map(|model| &*model.slug).collect();
    assert_eq!(slugs, ["gpt-stand-in"]);
    // The app registered under its own name, apart from the command's.
    let hint = stand_in.with(|service| service.authorize_queries[0]["agent_name_hint"].clone());
    assert_eq!(hint, "Acton AI Desktop");
    assert_eq!(rig.browsers.load(Ordering::SeqCst), 1);
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_of_the_plan_answers_through_the_engine() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;

    // No setup file at all, and no folder for tools: the plan alone.
    let opened = engine::open_signed(
        None,
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    assert_eq!(opened.using.model, "gpt-stand-in");
    assert_eq!(opened.using.via, Via::Plan);
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(&*view.settled[1].text, "Hello from the plan.");
    // The request went out with the token of the app's own sign-in.
    let (bearers, current) =
        stand_in.with(|service| (service.bearers.clone(), service.access_token.clone()));
    assert_eq!(bearers.last(), current.as_ref());
    assert!(current.is_some());

    opened.engine.shutdown().await?;
    // Stopping the engine leaves the sign-in alone.
    assert!(signed_in(&rig.account.feed.clone().latest()));
    rig.closing.close().await;
    Ok(())
}

/// The app's own setup file with `text` in it, as the app reads it.
fn setup_file(folder: &Path, text: &str) -> Result<setup::Setup, Box<dyn std::error::Error>> {
    let file = folder.join("own.toml");
    std::fs::write(&file, text)?;
    setup::read(&[Candidate {
        origin: Origin::Own,
        file,
    }])
    .map_err(|problem| format!("{problem:?}").into())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_provider_in_the_setup_file_uses_the_apps_sign_in() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    let setup = setup_file(
        rig.folder.path(),
        r#"
default_provider = "plan"

[providers.plan]
type = "chatgpt"
model = "gpt-stand-in"
"#,
    )?;

    // Nothing was picked in the window: the file names the plan itself.
    let opened = engine::open_signed(
        Some(setup),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    assert_eq!(opened.using.model, "gpt-stand-in");
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(&*view.settled[1].text, "Hello from the plan.");
    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

/// A setup with one model on this machine. Nothing is sent to it: the
/// engine only talks to a provider when a question is asked.
const LOCAL: &str = r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:9"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn tools_around_the_sign_in_ask_about_every_command_and_none_work_inside_it() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    // The tokens are on disk now, under the folder the test will name.
    let home = rig.folder.path().canonicalize()?;
    assert!(home.join("chatgpt").join("accounts").is_dir());
    let project = home.join("project");
    std::fs::create_dir_all(&project)?;
    // The sandbox is off in every setup here: it runs each call in a copy
    // of the program that started it, and a test program cannot be one.
    // So nothing but the person keeps a command from a file.
    let unsandboxed = format!("{LOCAL}\n[sandbox]\nenabled = false\n");
    let asked_each_time = |tools: &Tools| match tools {
        Tools::On {
            folder, safeguards, ..
        } => Some((folder.clone(), safeguards.shell_each_time)),
        Tools::Off(_) => None,
    };

    // A model that is not on the plan, so the engine is given no sign-in
    // service: the app names the sign-in's folder to it. Around the
    // sign-in the tools work, and every command is asked about.
    let opened = engine::open_signed(
        Some(setup_file(&project, &unsandboxed)?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Ok(home.clone()),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(
        asked_each_time(&opened.tools),
        Some((home.clone(), true)),
        "{:?}",
        opened.tools
    );
    assert!(
        opened
            .tools
            .notices()
            .iter()
            .any(|notice| notice.contains("every shell command will be asked about")),
        "{:?}",
        opened.tools
    );
    opened.engine.shutdown().await?;

    // In the sign-in's own folder there are none.
    let opened = engine::open_signed(
        Some(setup_file(&project, &unsandboxed)?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Ok(home.join("chatgpt")),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(opened.tools, Tools::Off(NoFolder::HoldsSignIn));
    opened.engine.shutdown().await?;

    // Nor around it, when the setup lists tools that run without a
    // question: nobody would read a command before it runs.
    let listed = format!("{unsandboxed}\n[tool_policy]\nallow = [\"bash\"]\n");
    let opened = engine::open_signed(
        Some(setup_file(&project, &listed)?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Ok(home.clone()),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(opened.tools, Tools::Off(NoFolder::SignInUnasked));
    opened.engine.shutdown().await?;

    // A model of the plan is held to the same rule: the engine knows the
    // sign-in it was given, and says the same.
    let opened = engine::open_signed(
        Some(setup_file(&project, &unsandboxed)?),
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Ok(home.clone()),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(opened.using.model, "gpt-stand-in");
    assert_eq!(
        asked_each_time(&opened.tools),
        Some((home, true)),
        "{:?}",
        opened.tools
    );
    opened.engine.shutdown().await?;

    // Beside the sign-in the tools are on, and the shell is as anywhere.
    let opened = engine::open_signed(
        Some(setup_file(&project, &unsandboxed)?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Ok(project.clone()),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert_eq!(
        asked_each_time(&opened.tools),
        Some((project, false)),
        "{:?}",
        opened.tools
    );
    // With the sandbox off, the question is all that stands between a
    // command and the sign-in beside the project, and the engine says so.
    let notices = opened.tools.notices();
    assert_eq!(notices.len(), 1, "{:?}", opened.tools);
    assert!(
        notices[0].starts_with("The sandbox is off"),
        "{:?}",
        opened.tools
    );
    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spend_cap_is_left_alone_and_the_refusal_names_its_file() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    let setup = setup_file(
        rig.folder.path(),
        r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:9"

[providers.local.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0

[budget]
total_usd = 5.0
"#,
    )?;
    let file = setup.source.file.clone();

    let problem = engine::open_signed(
        Some(setup),
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map(|opened| opened.using)
    .expect_err("a cap in dollars cannot be kept over a plan");

    let Problem::Plan {
        model,
        reason,
        capped_in,
    } = problem
    else {
        return Err(format!("{problem:?}").into());
    };
    assert_eq!(model, "gpt-stand-in");
    assert_eq!(capped_in, Some(file));
    assert!(reason.contains("pric"), "{reason}");
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_started_before_the_sign_in_is_refused_until_there_is_one() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;

    let nobody = engine::open_signed(
        None,
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map(|opened| opened.using)
    .expect_err("nobody is signed in");
    assert_eq!(
        nobody,
        Problem::SignIn {
            model: "gpt-stand-in".to_owned()
        }
    );

    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    let opened = engine::open_signed(
        None,
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saying_no_on_the_page_goes_back_and_says_so() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    stand_in.with(|service| service.person = Person::Declines);
    let mut rig = Rig::at(&stand_in)?;

    rig.sign_in().await?;

    let view = rig
        .until("back with a reason", |view| {
            signed_out(view) && view.notice.is_some()
        })
        .await?;
    assert_eq!(view.notice, Some(Notice::NotSignedIn(Ended::Declined)));
    assert_eq!(stand_in.with(|service| service.access_token.clone()), None);
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_without_plan_usage_is_signed_in_and_cannot_answer() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    stand_in.with(|service| service.person = Person::ApprovesWithoutPlan);
    let mut rig = Rig::at(&stand_in)?;

    rig.sign_in().await?;

    let view = rig.until("signed in", signed_in).await?;
    assert!(view.on_plan().is_none());
    assert!(matches!(&view.phase, Phase::SignedIn { who, .. } if !who.plan));
    let problem = engine::open_signed(
        None,
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map(|opened| opened.using)
    .expect_err("the account may not use a plan");
    assert_eq!(
        problem,
        Problem::SignIn {
            model: "gpt-stand-in".to_owned()
        }
    );
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_in_the_browser_goes_back_and_a_new_sign_in_works() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.until("read", signed_out).await?;

    rig.account
        .intents
        .send(AccountIntent::SignIn { another: false });
    let abandoned = rig.page().await?;
    rig.until("waiting in the browser", |view| {
        matches!(view.phase, Phase::InBrowser { .. })
    })
    .await?;
    rig.account.intents.send(AccountIntent::Cancel);

    // Back at once, and without a complaint: the person asked for it.
    let view = rig.until("back", signed_out).await?;
    assert_eq!(view.notice, None);
    assert_eq!(stand_in.with(|service| service.issued), 0);

    // The attempt that was given up holds nothing a new one needs.
    rig.account
        .intents
        .send(AccountIntent::SignIn { another: false });
    let page = rig.page().await?;
    assert_ne!(page, abandoned);
    browse(&page).await;
    rig.until("signed in", signed_in).await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_revokes_the_sign_in_and_forgets_the_plan_model() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    rig.account
        .intents
        .send(AccountIntent::Choose(plan("gpt-stand-in")));
    let issued = stand_in.with(|service| service.refresh_token.clone());
    assert!(issued.is_some());

    rig.account.intents.send(AccountIntent::SignOut);

    let view = rig.until("signed out", signed_out).await?;
    assert_eq!(view.notice, None);
    let (revoked, still_good) =
        stand_in.with(|service| (service.revoked.clone(), service.refresh_token.clone()));
    assert_eq!(revoked.last(), issued.as_ref());
    assert_eq!(still_good, None);
    // Closing waits for what the account actor still writes.
    let file = remembered(rig.folder.path());
    rig.closing.close().await;
    assert_eq!(choice::read(&file), Choice::Setup.into());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn of_many_choices_in_a_row_the_last_one_is_remembered() -> Outcome {
    let rig = Rig::start()?;
    let provider = |nth: usize| Choice::Provider {
        name: format!("model-{nth}"),
        further: None,
    };
    // Each is written to the disk, and the app waits three seconds for that
    // when it closes. A slow disk takes a good part of a second for two.
    let last = 7;
    for nth in 0..=last {
        let choice = AccountIntent::Choose(provider(nth));
        rig.account.intents.send(choice);
    }
    let file = remembered(rig.folder.path());
    rig.closing.close().await;
    assert_eq!(choice::read(&file).choice, provider(last));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_start_of_the_app_finds_the_person_signed_in() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in", signed_in).await?;
    rig.closing.close().await;

    // The app again, on the folder the first run left.
    let setup = account::Setup {
        app: service::app(
            Some(rig.folder.path().join("chatgpt")),
            Some(&stand_in.base),
        ),
        browser: Browser::new(|_| false),
        remembered: Some(remembered(rig.folder.path())),
        apart: None,
    };
    let (again, closing) = account::begin(setup, &tokio::runtime::Handle::current());

    let view = until(again.feed.clone(), "signed in from the folder", signed_in).await?;
    assert!(view.on_plan().is_some());
    closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_nobody_signed_in_from_says_so() -> Outcome {
    let rig = Rig::start()?;

    let view = rig.until("read", signed_out).await?;

    assert_eq!(view.phase, Phase::SignedOut { last: None });
    assert_eq!(view.notice, None);
    assert_eq!(view.on_plan(), None);
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stand_in_that_is_not_on_this_machine_is_never_signed_in_to() -> Outcome {
    let rig = Rig::start_with(Some("http://sign-in.example.com:4000"))?;

    let view = rig
        .until("refused", |view| {
            matches!(view.phase, Phase::Unavailable(_))
        })
        .await?;
    let Phase::Unavailable(why) = view.phase else {
        unreachable!("the wait above saw it");
    };
    assert!(why.contains("sign-in.example.com"), "{why}");

    // Asking to sign in changes nothing: there is no service to ask, and
    // no page is opened.
    rig.account
        .intents
        .send(AccountIntent::SignIn { another: false });
    let refused = rig
        .account
        .plan
        .service()
        .await
        .map(|granted| granted.on_plan)
        .expect_err("there is no sign-in service");
    assert!(refused.contains("sign-in.example.com"), "{refused}");
    assert_eq!(rig.browsers.load(Ordering::SeqCst), 0);
    // Nothing was written for a sign-in that was refused.
    assert!(!rig.folder.path().join("chatgpt").exists());
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_is_handed_the_service_and_told_nobody_is_signed_in() -> Outcome {
    let rig = Rig::start()?;

    // Asked at once, before the saved sign-in can have been read: the
    // answer comes when it has been.
    let granted = rig.account.plan.service().await?;

    assert!(!granted.on_plan);
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plan_does_not_answer_while_nobody_is_signed_in() -> Outcome {
    let rig = Rig::start()?;
    let picked = plan("gpt-stand-in");

    let problem = engine::open_signed(
        None,
        &picked.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map(|opened| opened.using)
    .expect_err("nobody is signed in");

    assert_eq!(
        problem,
        Problem::SignIn {
            model: "gpt-stand-in".to_owned()
        }
    );
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_without_the_sign_in_cannot_answer_with_the_plan() -> Outcome {
    let picked = plan("gpt-stand-in");

    let problem = engine::open_signed(None, &picked.into(), None, Err(NoFolder::Home), None)
        .await
        .map(|opened| opened.using)
        .expect_err("there is no sign-in to use");

    assert!(
        matches!(&problem, Problem::Plan { model, capped_in: None, .. } if model == "gpt-stand-in"),
        "{problem:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_picks_is_remembered_for_the_next_start() -> Outcome {
    let rig = Rig::start()?;
    rig.until("read", signed_out).await?;
    let file = remembered(rig.folder.path());
    let picked = plan("gpt-stand-in");

    rig.account
        .intents
        .send(AccountIntent::Choose(picked.clone()));

    // Closing waits for the write the account actor tracks.
    rig.closing.close().await;
    assert_eq!(choice::read(&file), picked.into());
    Ok(())
}

/// A setup with one model on this machine that answers: a server of the
/// test's own.
fn with_local(server: &MockServer) -> String {
    format!(
        "default_provider = \"local\"\n\n{}",
        server.provider_toml("local", "a-local-model")
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn before_signing_in_the_setups_models_are_listed_and_the_plans_are_promised() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    let nobody = rig.until("read", signed_out).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;

    let opened = engine::open_signed(
        Some(setup_file(rig.folder.path(), &with_local(&local))?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    // Nobody is signed in: the setup's model is there to see and answers,
    // and the list says what signing in would add.
    let menu = models::menu(&opened.running, Some(&nobody), "local", false);
    assert_eq!(menu.plan, PlanNote::SignedOut);
    assert_eq!(menu.lines.len(), 1);
    assert_eq!(menu.lines[0].offer.model, "a-local-model");
    assert_eq!(menu.lines[0].offer.place, Place::Here);
    assert_eq!(menu.lines[0].standing, Standing::Answering);

    // Signing in lists the plan's models. This engine was started without
    // them, so picking one starts an engine that has it.
    rig.sign_in().await?;
    let somebody = rig.until("signed in with models", listed).await?;
    let menu = models::menu(&opened.running, Some(&somebody), "local", false);
    assert_eq!(menu.plan, PlanNote::Listed);
    let line = menu
        .line(&models::plan_provider("gpt-stand-in"))
        .ok_or("the plan's model is not in the list")?;
    assert_eq!(line.standing, Standing::Restart);
    // And not while an answer is arriving.
    let busy = models::menu(&opened.running, Some(&somebody), "local", true);
    assert_eq!(
        busy.line(&models::plan_provider("gpt-stand-in"))
            .map(|line| &line.standing),
        Some(&Standing::Blocked(Blocked::Busy))
    );

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_on_this_machine_moves_to_a_model_of_the_plan_and_keeps_its_turns() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    let somebody = rig.until("signed in with models", listed).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;
    let on_plan = models::plan_provider("gpt-stand-in");

    // The plan's models were listed before the engine started, so they are
    // in it beside the setup's.
    let opened = engine::open_signed(
        Some(setup_file(rig.folder.path(), &with_local(&local))?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    assert!(opened.running.providers.contains(&on_plan));
    let menu = models::menu(&opened.running, Some(&somebody), "local", false);
    let from = menu.answering().ok_or("nothing answers")?;
    let to = menu
        .line(&on_plan)
        .ok_or("the plan's model is not listed")?;
    assert_eq!(to.standing, Standing::Ready);
    // The window asks before the chat leaves this machine.
    assert!(models::is_new_place(
        Some(&from.offer.place),
        &to.offer.place
    ));
    assert!(!models::is_new_place(
        Some(&to.offer.place),
        &from.offer.place
    ));

    let agreed = opened.running.sends_to(&to.offer);
    assert!(agreed.is_some(), "the place a yes agrees to is known");

    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(&*view.settled[1].text, "From this machine.");
    // Nothing went to the plan while the model on this machine answered.
    assert!(stand_in.with(|service| service.bearers.is_empty()));

    intents.send(Intent::AnswerWith {
        provider: on_plan.clone(),
        agreed,
    });
    intents.send(Intent::Submit {
        text: "And you?".to_owned(),
    });
    let view = said(&mut feed, "the plan's answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    assert_eq!(&*view.settled[3].text, "Hello from the plan.");
    assert_eq!(&*view.settled[1].text, "From this machine.");
    assert_eq!(&*view.answers.provider, &*on_plan);
    assert_eq!(&*view.answers.model, "gpt-stand-in");
    assert_eq!(local.request_count(), 1);

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spend_cap_keeps_the_plans_models_out_and_the_setups_model_still_starts() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    let somebody = rig.until("signed in with models", listed).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;
    let capped = format!(
        "{}\n[providers.local.pricing]\ninput_per_mtok = 3.0\noutput_per_mtok = 15.0\n\n\
         [budget]\ntotal_usd = 5.0\n",
        with_local(&local)
    );
    let setup = setup_file(rig.folder.path(), &capped)?;
    let file = setup.source.file.clone();

    let opened = engine::open_signed(
        Some(setup),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    // The cap is kept: the plan's models are shown, and cannot be picked.
    let on_plan = models::plan_provider("gpt-stand-in");
    assert!(!opened.running.providers.contains(&on_plan));
    let capped = file;
    assert_eq!(opened.running.capped_in.as_ref(), Some(&capped));
    let menu = models::menu(&opened.running, Some(&somebody), "local", false);
    assert_eq!(
        menu.line(&on_plan).map(|line| &line.standing),
        Some(&Standing::Blocked(Blocked::Capped(capped)))
    );

    // A pick that got past the window all the same changes nothing, and
    // what was meant for that model waits until the person sends it. As in
    // the window, what is sent for a model that is still to come is kept:
    // else it would go to the one that answers whenever the refusal is
    // quicker than the message.
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::Pause);
    intents.send(Intent::AnswerWith {
        provider: on_plan,
        agreed: None,
    });
    intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    said(&mut feed, "the refusal", |view| {
        view.not_taken.is_some() && !view.queue.is_empty()
    })
    .await?;
    intents.send(Intent::Hold);
    said(&mut feed, "the message that waits", |view| {
        view.queue.is_held() && !view.queue.is_empty()
    })
    .await?;
    assert_eq!(local.request_count(), 0);
    intents.send(Intent::SendNext);
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(&*view.settled[1].text, "From this machine.");
    assert!(stand_in.with(|service| service.bearers.is_empty()));

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

/// A setup that caps its ChatGPT provider at ten tokens. The stand-in
/// reports seven for each answer: three in and four out.
const CAPPED_IN_TOKENS: &str = r#"
default_provider = "plan"

[providers.plan]
type = "chatgpt"
model = "gpt-stand-in"

[budget]
allow_unpriced = true

[budget.provider_tokens]
plan = 10
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_capped_providers_tokens_are_counted_on_the_receipt_and_in_the_picker() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    let somebody = rig.until("signed in with models", listed).await?;
    let setup = setup_file(rig.folder.path(), CAPPED_IN_TOKENS)?;

    let opened = engine::open_signed(
        Some(setup),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    let stands = |used| TokenCap::exact(used, 10);
    // The setup names no file for the count, so this engine keeps it.
    assert_eq!(opened.running.ledger, None);
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;

    // Before anything is asked, the cap is there and nothing is used.
    assert_eq!(feed.latest().caps.get("plan"), Some(&stands(0)));

    let ask = |text: &str| {
        intents.send(Intent::Submit {
            text: text.to_owned(),
        });
    };
    ask("Hello?");
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    // The receipt says where the count stood after its turn, and the count
    // is the engine's: what went in and what came out.
    let receipt = view.settled[1].receipt.as_ref().ok_or("no receipt")?;
    assert_eq!(receipt.input_tokens + receipt.output_tokens, 7);
    assert_eq!(receipt.cap, Some(stands(7)));
    assert_eq!(view.caps.get("plan"), Some(&stands(7)));

    // The picker shows the same on the provider's line. The cap is on that
    // provider alone, as in the `acton-ai` command: the models of the
    // plan's list can be picked, and the list says that nothing caps them.
    let menu = models::menu(&opened.running, Some(&somebody), "plan", false).held_to(&view.caps);
    let line = menu.line("plan").ok_or("the setup's provider is listed")?;
    assert_eq!(line.standing, Standing::Answering);
    assert_eq!(line.cap, Some(stands(7)));
    let listed = menu
        .line(&models::plan_provider("gpt-stand-in"))
        .ok_or("the plan's model is listed")?;
    assert_eq!(listed.standing, Standing::Ready);
    assert_eq!(listed.cap, None);
    assert_eq!(menu.capped_alone(), Some("plan"));

    // Seven of ten leaves room for a request, and that one passes the cap.
    ask("And again?");
    let view = said(&mut feed, "a second answer", |view| {
        view.live.is_none() && view.settled.len() == 4
    })
    .await?;
    let receipt = view.settled[3].receipt.as_ref().ok_or("no receipt")?;
    assert_eq!(receipt.cap, Some(stands(14)));
    assert!(stands(14).reached());
    // The first receipt still says what was true when its turn ended.
    assert_eq!(
        view.settled[1]
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.cap),
        Some(stands(7))
    );

    // The engine refuses the next one, and nothing more is counted or sent.
    let sent = stand_in.with(|service| service.bearers.len());
    ask("Once more?");
    let view = said(&mut feed, "a refusal", |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    let Ending::Failed(why) = &view.settled[5].ending else {
        return Err(format!("{:?}", view.settled[5].ending).into());
    };
    assert!(why.contains("token"), "{why}");
    assert_eq!(view.caps.get("plan"), Some(&stands(14)));
    assert_eq!(stand_in.with(|service| service.bearers.len()), sent);

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

/// A cap in dollars that has no price for the plan, and one in tokens on
/// everything that uses the sign-in. Ten tokens are one answer and a bit.
const CAPPED_SIGN_IN: &str = r#"
[providers.local.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0

[budget]
total_usd = 5.0
chatgpt_tokens = 10
"#;

#[tokio::test(flavor = "multi_thread")]
async fn one_cap_on_the_sign_in_holds_every_model_of_the_plan() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    let somebody = rig.until("signed in with models", listed).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;
    let setup = setup_file(
        rig.folder.path(),
        &format!(
            "{}\n[providers.plan]\ntype = \"chatgpt\"\nmodel = \"gpt-stand-in\"\n{CAPPED_SIGN_IN}",
            with_local(&local)
        ),
    )?;

    let opened = engine::open_signed(
        Some(setup),
        &plan("gpt-stand-in").into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    // The cap in dollars doesn't keep the plan out: the other one holds it.
    assert_eq!(opened.running.capped_in, None);
    let from_the_list = models::plan_provider("gpt-stand-in");
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;

    let ask = |text: &str| {
        intents.send(Intent::Submit {
            text: text.to_owned(),
        });
    };
    ask("Hello?");
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    let stands = |used| TokenCap::exact(used, 10).of_the_whole_sign_in();
    assert_eq!(view.caps.sign_in, Some(stands(7)));

    // What the model of the list used counts for the setup's provider too.
    let menu =
        models::menu(&opened.running, Some(&somebody), &from_the_list, false).held_to(&view.caps);
    for provider in ["plan", &from_the_list] {
        assert_eq!(
            menu.line(provider).and_then(|line| line.cap),
            Some(stands(7)),
            "{provider}"
        );
    }
    assert_eq!(menu.line("local").and_then(|line| line.cap), None);
    assert_eq!(menu.capped_alone(), None);

    // The second answer passes the cap, through the other provider.
    intents.send(Intent::AnswerWith {
        provider: "plan".to_owned(),
        agreed: None,
    });
    ask("And again?");
    said(&mut feed, "a second answer", |view| {
        view.live.is_none()
            && view.settled.len() == 4
            && view.caps.sign_in.is_some_and(|cap| cap.used == 14)
    })
    .await?;

    // Neither is asked again. What isn't on the plan still answers.
    let sent = stand_in.with(|service| service.bearers.len());
    intents.send(Intent::AnswerWith {
        provider: from_the_list,
        agreed: None,
    });
    ask("Once more?");
    let view = said(&mut feed, "a refusal", |view| {
        view.live.is_none() && view.settled.len() == 6
    })
    .await?;
    assert!(
        matches!(&view.settled[5].ending, Ending::Failed(why) if why.contains("token")),
        "{:?}",
        view.settled[5].ending
    );
    assert_eq!(view.remedies[..], [raise("budget.chatgpt_tokens")]);
    assert_eq!(stand_in.with(|service| service.bearers.len()), sent);

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_on_the_sign_in_is_no_reason_not_to_start_signed_out() -> Outcome {
    let stand_in = StandIn::start(service::NAME).await;
    let rig = Rig::at(&stand_in)?;
    rig.until("read", signed_out).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;
    let setup = setup_file(
        rig.folder.path(),
        &format!("{}\n{CAPPED_SIGN_IN}", with_local(&local)),
    )?;

    let opened = engine::open_signed(
        Some(setup),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        None,
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    // Nothing uses the sign-in, so there is nothing for its cap to count,
    // and the page can say so.
    assert!(feed.latest().caps.waits);
    intents.send(Intent::Submit {
        text: "Hello?".to_owned(),
    });
    let view = said(&mut feed, "an answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;
    assert_eq!(&*view.settled[1].text, "From this machine.");
    // The cap in dollars stays in force.
    assert!(view.spend.is_some_and(|spend| spend.cap == Some(5_000_000)));

    opened.engine.shutdown().await?;
    rig.closing.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_of_the_sign_in_never_reaches_a_saved_chat() -> Outcome {
    use acton_ai_desktop::library::{self, Place as Kept};

    let stand_in = StandIn::start(service::NAME).await;
    let mut rig = Rig::at(&stand_in)?;
    rig.sign_in().await?;
    rig.until("signed in with models", listed).await?;
    let local = MockServer::start_looping(vec![Round::text("From this machine.")]).await;
    let workers = tokio::runtime::Handle::current();
    let (chats, chats_closing) = library::begin(
        Kept::File(rig.folder.path().join("data").join("chats.db")),
        &workers,
    );
    let chat = chats.shelf.new_chat(None);

    let opened = engine::open_signed(
        Some(setup_file(rig.folder.path(), &with_local(&local))?),
        &Choice::Setup.into(),
        Some(&rig.account.plan),
        Err(NoFolder::Home),
        Some(engine::Carried {
            saved: Some(chat),
            ..engine::Carried::default()
        }),
    )
    .await
    .map_err(|problem| format!("{problem:?}"))?;

    // The made-up account's tokens, as the sign-in holds them now. The
    // person pastes one into a question.
    let tokens = rig
        .account
        .plan
        .service()
        .await?
        .service
        .tokens_to_scrub()
        .await;
    let token = tokens.first().ok_or("the sign-in holds no token")?;
    let acton_ai_desktop::bridge::Bridge { intents, mut feed } = opened.bridge;
    intents.send(Intent::Submit {
        text: format!("is {token} still good?"),
    });
    said(&mut feed, "the answer", |view| {
        view.live.is_none() && view.settled.len() == 2
    })
    .await?;

    // The turn was handed over before the window heard of its end.
    let mut list = chats.feed.clone();
    let view = tokio::time::timeout(PATIENCE, async {
        loop {
            let view = list.latest();
            if !view.chats.is_empty() || !list.changed().await {
                return view;
            }
        }
    })
    .await?;
    let conversation = view
        .chats
        .first()
        .ok_or("the chat was not saved")?
        .conversation
        .clone();
    let saved = chats.shelf.saved(&conversation).await?;
    let [asked, answered] = saved.as_slice() else {
        return Err(format!("a question and an answer were saved, not {}", saved.len()).into());
    };
    assert!(!asked.text().contains(token.as_str()));
    assert!(asked.text().starts_with("is [") && asked.text().ends_with("] still good?"));
    assert_eq!(answered.text(), "From this machine.");

    opened.engine.shutdown().await?;
    chats_closing.close().await;
    rig.closing.close().await;
    Ok(())
}

/// The step for a message that the cap under `key` refused.
fn raise(key: &str) -> Remedy {
    Remedy::RaiseCap {
        setting: key.split('.').map(str::to_owned).collect(),
    }
}
