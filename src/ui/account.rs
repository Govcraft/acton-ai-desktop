//! The sign-in panel: where the person signs in with ChatGPT and signs
//! out.
//!
//! The panel draws what the account actor publishes and sends back what
//! the person does. It decides nothing about the sign-in itself. In the
//! chat window the models of the plan are in the window's own list of
//! models. Where no chat is running the panel lists them itself, and
//! hands a pick to whoever holds it, because a model needs an engine and
//! the panel does not start engines.

use std::time::{Duration, Instant};

use acton_ai::chatgpt::CHATGPT_USAGE_URL;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{ClipboardItem, Context, Div, EventEmitter, SharedString, Task, Window, div};

use super::format;
use crate::account::service::NAME;
use crate::account::{
    AccountBridge, AccountIntent, AccountIntents, AccountView, Choice, Ended, Models, Notice,
    Phase, PlanModel, Who,
};
use crate::theme::{self, Palette, Type, Typeset as _, space};

/// How often the time spent waiting for the browser is drawn again.
const TICK: Duration = Duration::from_secs(1);

/// The person picked what answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked(pub Choice);

impl EventEmitter<Picked> for AccountPanel {}

/// What the panel lists besides the sign-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lists {
    /// The models of the plan, to start a chat with: no chat is running.
    #[default]
    Models,
    /// Nothing more: the chat window lists every model in one place. There
    /// the panel is one line until it is needed or opened.
    SignInOnly,
}

/// How the sign-in stands, on the one line the panel is beside a chat.
pub fn in_short(phase: &Phase) -> &'static str {
    match phase {
        Phase::Reading => "ChatGPT plan",
        Phase::Unavailable(_) => "ChatGPT plan: cannot be used",
        Phase::SignedOut { .. } => "ChatGPT plan: not signed in",
        Phase::Preparing { .. } | Phase::InBrowser { .. } => "ChatGPT plan: signing in",
        Phase::SignedIn { who, .. } if !who.plan => "ChatGPT plan: not allowed",
        Phase::SignedIn { .. } => "ChatGPT plan: signed in",
        Phase::SigningOut { .. } => "ChatGPT plan: signing out",
    }
}

/// Whether the panel has something the person has to see or do, and so
/// opens by itself.
pub fn needs_the_person(view: &AccountView) -> bool {
    let phase = match &view.phase {
        Phase::Preparing { .. } | Phase::InBrowser { .. } => true,
        Phase::SignedIn { who, .. } => !who.plan || who.untold,
        Phase::Reading
        | Phase::Unavailable(_)
        | Phase::SignedOut { .. }
        | Phase::SigningOut { .. } => false,
    };
    phase || view.notice.is_some()
}

/// Whether what the person opened or closed was about something else than
/// what is there now.
fn moved_on(before: &AccountView, now: &AccountView) -> bool {
    std::mem::discriminant(&before.phase) != std::mem::discriminant(&now.phase)
        || before.notice != now.notice
}

/// What the panel says about how the sign-in got where it is.
pub fn notice(notice: &Notice) -> String {
    match notice {
        Notice::NotSignedIn(Ended::Cancelled) => "The sign-in was cancelled.".to_owned(),
        Notice::NotSignedIn(Ended::Declined) => {
            "You declined in the browser, so nobody was signed in.".to_owned()
        }
        Notice::NotSignedIn(Ended::TookTooLong) => {
            "Nobody finished the sign-in in the browser in time. Nothing was signed in.".to_owned()
        }
        Notice::NotSignedIn(Ended::OtherAccount) => {
            "A different account signed in than the one being signed in again. Nothing was \
             changed. To switch, use another account."
                .to_owned()
        }
        Notice::NotSignedIn(Ended::Failed(why)) => format!("The sign-in did not work: {why}"),
        Notice::SessionOver(why) => format!("Your ChatGPT sign-in has ended: {why}"),
        Notice::SignedOutHereOnly => "Signed out on this machine. OpenAI did not confirm that \
             the session is over on its side. You can disconnect the app in your ChatGPT \
             settings."
            .to_owned(),
        Notice::StillSignedIn(why) => format!("Signing out did not work: {why}"),
    }
}

/// Who is signed in, as the panel names them.
pub fn signed_in_as(who: &Who) -> String {
    who.email
        .as_deref()
        .map_or_else(|| "an account without an address".to_owned(), str::to_owned)
}

/// Who signed in here last, for the offer to sign in again.
pub fn last_signed_in(email: &str) -> String {
    format!("Last signed in as {email}")
}

/// What OpenAI asks an app to say once, before the first request on a
/// person's plan.
pub fn plan_notice() -> String {
    format!("{NAME} uses your ChatGPT plan. What you ask here counts against your plan's limits.")
}

/// The sign-in panel.
pub struct AccountPanel {
    intents: AccountIntents,
    view: AccountView,
    lists: Lists,
    /// Whether the person opened or closed the panel, while what it says
    /// has not moved on. Counts only where it can be one line.
    by_hand: Option<bool>,
    _feed: Task<()>,
    /// Draws the waiting time again every second, while there is one.
    clock: Option<Task<()>>,
}

impl AccountPanel {
    /// Builds the panel on the window's ends of the sign-in.
    pub fn new(account: &AccountBridge, lists: Lists, cx: &mut Context<Self>) -> Self {
        let mut feed = account.feed.clone();
        let view = feed.latest();
        let listening = cx.spawn(async move |this, cx| {
            while feed.changed().await {
                let view = feed.latest();
                if this.update(cx, |this, cx| this.show(view, cx)).is_err() {
                    break;
                }
            }
        });
        let mut panel = Self {
            intents: account.intents.clone(),
            view: AccountView::default(),
            lists,
            by_hand: None,
            _feed: listening,
            clock: None,
        };
        panel.show(view, cx);
        panel
    }

    /// Draws what the account actor published.
    fn show(&mut self, view: AccountView, cx: &mut Context<Self>) {
        let waiting = matches!(view.phase, Phase::InBrowser { .. });
        if moved_on(&self.view, &view) {
            self.by_hand = None;
        }
        self.view = view;
        if !waiting {
            self.clock = None;
        } else if self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// Whether all of the panel is shown.
    fn is_open(&self) -> bool {
        self.lists == Lists::Models || self.by_hand.unwrap_or_else(|| needs_the_person(&self.view))
    }

    /// The one line, which opens and closes the rest.
    fn heading(&self, open: bool, palette: Palette, cx: &Context<Self>) -> Div {
        if self.lists == Lists::Models {
            return div()
                .typeset(Type::LABEL)
                .text_color(palette.mute)
                .child("CHATGPT PLAN");
        }
        h_flex().child(
            Button::new("account")
                .label(in_short(&self.view.phase))
                .tooltip(if open {
                    "Close this"
                } else {
                    "Sign in and out, and see your usage"
                })
                .selected(open)
                .ghost()
                .small()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.by_hand = Some(!open);
                    cx.notify();
                })),
        )
    }

    fn send(&self, intent: AccountIntent) {
        self.intents.send(intent);
    }

    /// Picks a model of the plan. Whoever holds the panel starts it.
    fn pick(&mut self, model: &PlanModel, cx: &mut Context<Self>) {
        // The notice about the plan stands above the models, so somebody
        // who picks one has been shown it.
        self.send(AccountIntent::Told);
        cx.emit(Picked(Choice::Plan {
            model: model.slug.to_string(),
        }));
    }

    fn button(
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
        intent: impl Fn() -> AccountIntent + 'static,
    ) -> Button {
        Button::new(id)
            .label(label)
            .small()
            .on_click(cx.listener(move |this, _, _, _| this.send(intent())))
    }

    fn line(text: impl Into<SharedString>, palette: Palette) -> Div {
        div()
            .typeset(Type::SMALL)
            .text_color(palette.mute)
            .child(text.into())
    }

    fn busy(text: &'static str, palette: Palette) -> Div {
        h_flex()
            .gap(space::S3)
            .child(Spinner::new().small().color(palette.brand))
            .child(div().typeset(Type::UI).child(text))
    }

    fn signed_out(&self, last: Option<&str>, palette: Palette, cx: &Context<Self>) -> Div {
        let (was, sign_in) = match last {
            Some(email) => (
                Some(
                    div()
                        .min_w_0()
                        .truncate()
                        .typeset(Type::SMALL)
                        .child(last_signed_in(email)),
                ),
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Self::button("account-sign-in", "Sign in again", cx, || {
                            AccountIntent::SignIn { another: false }
                        })
                        .primary(),
                    )
                    .child(
                        Self::button("account-sign-in-another", "Use another account", cx, || {
                            AccountIntent::SignIn { another: true }
                        })
                        .outline(),
                    ),
            ),
            None => (
                None,
                h_flex().child(
                    Self::button("account-sign-in", "Sign in with ChatGPT", cx, || {
                        AccountIntent::SignIn { another: false }
                    })
                    .primary(),
                ),
            ),
        };
        v_flex()
            .gap(space::S3)
            .child(Self::line(
                "Answer with the models of your ChatGPT Plus or Pro plan. You sign in on \
                 OpenAI's page in your browser, and no key is needed.",
                palette,
            ))
            .children(was)
            .child(sign_in)
    }

    fn in_browser(
        url: &str,
        since: Instant,
        opened: Option<bool>,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let address = SharedString::from(url.to_owned());
        // Whether a browser really showed the page is not known here: the
        // system's opener only says that it started. So the window never
        // says the page is open, and the way without it stays in view.
        let told = match opened {
            Some(false) => {
                "No browser could be started. Copy the address and open it in your browser. \
                 This window goes on when you have approved the sign-in there."
            }
            _ => {
                "The sign-in page should open in your browser. If it does not, copy the \
                 address and open it there. This window goes on when you have approved the \
                 sign-in."
            }
        };
        v_flex()
            .gap(space::S3)
            .child(Self::busy("Finish in your browser", palette))
            .child(Self::line(told, palette))
            .child(
                div()
                    .typeset(Type::META)
                    .text_color(palette.mute)
                    .child(format!("waiting {}", format::clock(since.elapsed()))),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(space::S3)
                    .child(
                        Self::button("account-open-page", "Open the page again", cx, || {
                            AccountIntent::OpenPage
                        })
                        .outline(),
                    )
                    // The address names the attempt, and when somebody
                    // signs in again while a sign-in is still saved it
                    // also carries their email address as a hint of who
                    // they are. It goes to the clipboard only when asked for.
                    .child(
                        Button::new("account-copy-address")
                            .label("Copy the address")
                            .outline()
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    address.to_string(),
                                ));
                            }),
                    )
                    .child(
                        Self::button("account-cancel", "Cancel", cx, || AccountIntent::Cancel)
                            .ghost(),
                    ),
            )
    }

    fn models(&self, models: &Models, palette: Palette, cx: &Context<Self>) -> Div {
        match models {
            Models::NotAsked => div(),
            Models::Asking => Self::busy("Asking for your plan's models", palette),
            Models::Unlisted(why) => v_flex()
                .gap(space::S3)
                .child(
                    div()
                        .typeset(Type::SMALL)
                        .text_color(palette.warn)
                        .child(format!("Your plan's models could not be listed: {why}")),
                )
                .child(
                    h_flex().child(
                        Self::button("account-models-again", "Try again", cx, || {
                            AccountIntent::ListModels
                        })
                        .outline(),
                    ),
                ),
            Models::Listed(models) if models.is_empty() => {
                Self::line("Your plan offers this app no models.", palette)
            }
            Models::Listed(models) => v_flex()
                .gap(space::S2)
                .children(models.iter().map(|model| Self::model(model, cx))),
        }
    }

    fn model(model: &PlanModel, cx: &Context<Self>) -> Div {
        let picked = model.clone();
        let action = div().flex_none().child(
            Button::new(SharedString::from(format!("account-use-{}", model.slug)))
                .label("Use")
                .accessibility_label(format!("Use {}", model.name))
                .tooltip("Starts a chat with this model")
                .outline()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| this.pick(&picked, cx))),
        );
        h_flex()
            .min_w_0()
            .gap(space::S3)
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::UI)
                    .child(SharedString::from(model.name.to_string())),
            )
            .child(action)
    }

    fn signed_in(&self, who: &Who, models: &Models, palette: Palette, cx: &Context<Self>) -> Div {
        // The address gets a line of its own: the panel is narrow in the
        // chat window, and who is signed in is the thing to be able to read.
        let account = v_flex()
            .min_w_0()
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::S3)
                    .justify_between()
                    .child(Self::line("Signed in with ChatGPT", palette))
                    .child(
                        div().flex_none().child(
                            Self::button("account-sign-out", "Sign out", cx, || {
                                AccountIntent::SignOut
                            })
                            .ghost(),
                        ),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .typeset(Type::UI_STRONG)
                    .child(SharedString::from(signed_in_as(who))),
            );
        if !who.plan {
            return v_flex()
                .gap(space::S3)
                .child(account)
                .child(div().typeset(Type::SMALL).text_color(palette.warn).child(
                    "This sign-in does not include permission to use your plan, so \
                             nothing is asked with it. Sign in again and allow plan usage.",
                ))
                .child(
                    h_flex().child(
                        Self::button("account-sign-in", "Sign in again", cx, || {
                            AccountIntent::SignIn { another: false }
                        })
                        .primary(),
                    ),
                );
        }
        // OpenAI asks an app to say this before the first request on a
        // plan. It stays until the person has picked a model under it.
        let notice = who.untold.then(|| Self::line(plan_notice(), palette));
        let listed = matches!(models, Models::Listed(listed) if !listed.is_empty());
        let (pick, models) = match self.lists {
            Lists::Models => (
                listed.then(|| Self::line("Pick a model to answer with:", palette)),
                Some(self.models(models, palette, cx)),
            ),
            // The chat window lists them with every other model.
            Lists::SignInOnly => (
                listed.then(|| {
                    Self::line(
                        "Your plan's models are in the list of models under the message box.",
                        palette,
                    )
                }),
                None,
            ),
        };
        v_flex()
            .gap(space::S3)
            .child(account)
            .children(notice)
            .child(
                h_flex().child(
                    Button::new("account-usage")
                        .label("See your usage")
                        .tooltip(CHATGPT_USAGE_URL)
                        .link()
                        .small()
                        .on_click(|_, _, cx| cx.open_url(CHATGPT_USAGE_URL)),
                ),
            )
            .children(pick)
            .children(models)
    }

    fn body(&self, palette: Palette, cx: &Context<Self>) -> Div {
        match &self.view.phase {
            Phase::Reading => Self::line("Reading the saved sign-in", palette),
            Phase::Unavailable(why) => {
                div()
                    .typeset(Type::SMALL)
                    .text_color(palette.warn)
                    .child(format!(
                        "Signing in with ChatGPT cannot be used here: {why}"
                    ))
            }
            Phase::SignedOut { last } => self.signed_out(last.as_deref(), palette, cx),
            Phase::Preparing { .. } => v_flex()
                .gap(space::S3)
                .child(Self::busy("Opening the sign-in page", palette))
                .child(h_flex().child(
                    Self::button("account-cancel", "Cancel", cx, || AccountIntent::Cancel).ghost(),
                )),
            Phase::InBrowser {
                url, since, opened, ..
            } => Self::in_browser(url, *since, *opened, palette, cx),
            Phase::SignedIn { who, models } => self.signed_in(who, models, palette, cx),
            Phase::SigningOut { .. } => Self::busy("Signing out", palette),
        }
    }
}

impl Render for AccountPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let open = self.is_open();
        let rest = open.then(|| {
            v_flex()
                .gap(space::S3)
                // Beside a chat the text stands under the name of the line.
                .when(self.lists == Lists::SignInOnly, |rest| {
                    rest.px(space::S3).pb(space::S3)
                })
                .children(self.view.notice.as_ref().map(|said| {
                    div()
                        .typeset(Type::SMALL)
                        .text_color(palette.warn)
                        .child(notice(said))
                }))
                .child(self.body(palette, cx))
        });
        v_flex()
            .gap(space::S3)
            .child(self.heading(open, palette, cx))
            .children(rest)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn every_way_a_sign_in_ends_is_said_in_words() {
        let said = |ended| notice(&Notice::NotSignedIn(ended));
        assert!(said(Ended::Declined).contains("declined"));
        assert!(said(Ended::TookTooLong).contains("in time"));
        assert!(said(Ended::OtherAccount).contains("another account"));
        assert_eq!(
            said(Ended::Failed(Arc::from("could not reach OpenAI: no route"))),
            "The sign-in did not work: could not reach OpenAI: no route"
        );
    }

    #[test]
    fn a_sign_out_that_openai_did_not_confirm_says_what_to_do() {
        assert!(notice(&Notice::SignedOutHereOnly).contains("ChatGPT settings"));
        assert_eq!(
            notice(&Notice::StillSignedIn(Arc::from("the file is locked"))),
            "Signing out did not work: the file is locked"
        );
        assert!(notice(&Notice::SessionOver(Arc::from("it was revoked"))).contains("revoked"));
    }

    #[test]
    fn an_account_goes_by_its_email_when_it_has_one() {
        let who = |email: Option<&str>| Who {
            email: email.map(Arc::from),
            plan: true,
            untold: false,
        };
        assert_eq!(
            signed_in_as(&who(Some("dana@example.com"))),
            "dana@example.com"
        );
        assert_eq!(signed_in_as(&who(None)), "an account without an address");
        assert_eq!(
            last_signed_in("dana@example.com"),
            "Last signed in as dana@example.com"
        );
    }

    #[test]
    fn the_notice_about_the_plan_names_the_app_and_the_limits() {
        let notice = plan_notice();
        assert!(notice.starts_with("Acton AI Desktop uses your ChatGPT plan."));
        assert!(notice.contains("limits"));
    }

    fn view(phase: Phase) -> AccountView {
        AccountView {
            phase,
            ..AccountView::default()
        }
    }

    fn signed_in(plan: bool, untold: bool) -> Phase {
        Phase::SignedIn {
            who: Who {
                email: None,
                plan,
                untold,
            },
            models: Models::NotAsked,
        }
    }

    #[test]
    fn beside_a_chat_the_panel_opens_only_for_what_needs_the_person() {
        let quiet = [Phase::SignedOut { last: None }, signed_in(true, false)];
        for phase in quiet {
            assert!(!needs_the_person(&view(phase.clone())), "{phase:?}");
        }
        // What OpenAI asks an app to say once, and a sign-in that is of no
        // use as it is.
        assert!(needs_the_person(&view(signed_in(true, true))));
        assert!(needs_the_person(&view(signed_in(false, false))));
        let ended = AccountView {
            notice: Some(Notice::NotSignedIn(Ended::Declined)),
            ..view(Phase::SignedOut { last: None })
        };
        assert!(needs_the_person(&ended));
    }

    #[test]
    fn what_the_person_closed_opens_again_once_something_else_is_said() {
        let out = view(Phase::SignedOut { last: None });
        let ended = AccountView {
            notice: Some(Notice::NotSignedIn(Ended::Declined)),
            ..out.clone()
        };
        assert!(moved_on(&out, &ended));
        assert!(moved_on(&out, &view(signed_in(true, false))));
        assert!(!moved_on(&ended, &ended.clone()));
        assert!(!moved_on(
            &view(signed_in(true, true)),
            &view(signed_in(true, false))
        ));
    }

    #[test]
    fn the_one_line_says_how_the_sign_in_stands() {
        assert_eq!(
            in_short(&Phase::SignedOut { last: None }),
            "ChatGPT plan: not signed in"
        );
        assert_eq!(in_short(&signed_in(true, false)), "ChatGPT plan: signed in");
        assert_eq!(
            in_short(&signed_in(false, false)),
            "ChatGPT plan: not allowed"
        );
    }
}
