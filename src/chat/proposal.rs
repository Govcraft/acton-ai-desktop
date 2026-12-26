//! A model's proposal to change one of its own settings.
//!
//! The engine gives the model a tool to look up its settings and to ask
//! for another reasoning effort or temperature. Nothing changes unless the
//! person says yes. The engine holds the rules for what may be asked and
//! how often, and makes the change where the setting is one it keeps. The
//! session holds the question while the person reads it, as it does for a
//! question about a tool call.
//!
//! What is here says nothing about how the question looks. A front end
//! gets a [`Proposal`] with the turn in flight and sends back a
//! [`Verdict`].

use std::sync::Arc;

use acton_ai::config::KeepSetting;
use acton_ai::config::tool::{
    ConversationOn, Proposable, ProposalAnswer, ProposalAnswered, ProposalStillOpen,
    ProposalWithdrawn, ProposeSetting,
};
use acton_ai::llm::ReasoningEffort;
use acton_ai::types::ProposalId;
use acton_reactive::prelude::*;

use super::state::Answers;

/// What a proposal is about, and so who carries out a yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// How much the model reasons. A yes becomes the chat's own pick, as
    /// if the person had picked it, so the session makes the change.
    Effort(ReasoningEffort),
    /// How varied the model's wording is. The engine keeps it with the
    /// provider's settings and makes the change.
    Temperature,
}

/// A change the model proposed, waiting for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// Names it in the answer.
    pub id: ProposalId,
    /// The setting, and for an effort the one that was proposed.
    pub about: About,
    /// The engine's name for the provider whose setting it is.
    pub provider: Option<Arc<str>>,
    /// The value in force, as the engine words it.
    pub now: Arc<str>,
    /// The value proposed, as the engine words it.
    pub to: Arc<str>,
    /// Why, in the model's words: one line, which the engine has cut
    /// short and made printable. Never to be shown as part of the
    /// question.
    pub reason: Arc<str>,
    /// Whether a yes can also be written to the app's own file.
    pub can_save: bool,
    /// Whether an answer is taken yet. A question that has only just
    /// appeared takes none.
    pub open: bool,
}

impl Proposal {
    /// The engine's question as the session holds it. `None` for one this
    /// app has no way to carry out, which is never put to the person.
    #[must_use]
    pub fn of(asked: &ProposeSetting) -> Option<Self> {
        let about = match asked.setting {
            Proposable::Effort => About::Effort(asked.value.clone().try_into().ok()?),
            // The chat never holds a temperature of its own. If it ever
            // did, the engine would refuse to change it.
            Proposable::Temperature if !asked.conversations_own => About::Temperature,
            _ => return None,
        };
        Some(Self {
            id: asked.id.clone(),
            about,
            provider: asked.provider.as_deref().map(Arc::from),
            now: Arc::from(asked.shown_now.as_str()),
            to: Arc::from(asked.shown.as_str()),
            reason: Arc::from(asked.reason.as_str()),
            // An effort is picked for a chat, and never saved from one.
            can_save: asked.can_save && about == About::Temperature,
            open: false,
        })
    }

    /// What the engine is told when the person says `verdict`.
    #[must_use]
    pub const fn answer(&self, verdict: Verdict) -> ProposalAnswer {
        match (verdict, self.about) {
            (Verdict::No, _) => ProposalAnswer::Declined,
            (Verdict::ForNow | Verdict::Save, About::Effort(_)) => {
                ProposalAnswer::Done { saved: false }
            }
            (Verdict::Save, About::Temperature) if self.can_save => {
                ProposalAnswer::Keep(KeepSetting::Saved)
            }
            (Verdict::ForNow | Verdict::Save, About::Temperature) => {
                ProposalAnswer::Keep(KeepSetting::ThisRun)
            }
        }
    }
}

/// What the person says to a proposal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Leave the setting as it is.
    No,
    /// Change it, and write nothing to a file.
    ForNow,
    /// Change it and write it to the app's own file. For a proposal that
    /// cannot be saved this is a yes for now.
    Save,
}

/// Which provider the chat is on and the effort it asks for itself, for
/// the engine's rules about proposals. The chat has no temperature of its
/// own, so none is named.
#[must_use]
pub fn chat_on(answers: &Answers) -> ConversationOn {
    let effort = answers.effort.map(|effort| effort.to_string());
    ConversationOn::provider(&*answers.provider).effort(effort.as_deref())
}

/// Tells the asker which session puts questions to the person.
#[acton_message]
pub(crate) struct Staffed {
    /// The session, across its restarts.
    pub(crate) session: SupervisedChild,
}

/// The address the engine sends proposals to.
///
/// The engine wants one address that lasts as long as it does, from before
/// there is a session, and a session's own address changes when its
/// supervisor starts it again. The asker holds no question: it hands each
/// message to the session that runs now, in order, and says that nobody
/// was asked when there is none.
#[acton_actor]
pub struct Asker {
    session: Option<SupervisedChild>,
}

impl Asker {
    /// The session that runs now.
    fn session(&self) -> Option<ActorHandle> {
        self.session.as_ref().and_then(SupervisedChild::current)
    }
}

/// Sets up the asker's handlers. They hand on in the order things came:
/// a withdrawal never passes the question it is about.
pub fn configure_asker(asker: &mut ManagedActor<Idle, Asker>) {
    asker
        .mutate_on_sync::<Staffed>(|actor, ctx| {
            actor.model.session = Some(ctx.message().session.clone());
        })
        .mutate_on::<ProposeSetting>(|actor, ctx| {
            let asked = ctx.message().clone();
            let id = asked.id.clone();
            let session = actor.model.session();
            let to = session.map(|session| ctx.new_envelope(&session.reply_address()));
            Reply::pending(hand_on(to, asked, id, ctx.reply_envelope()))
        })
        .mutate_on::<ProposalWithdrawn>(|actor, ctx| {
            let withdrawn = ctx.message().clone();
            let session = actor.model.session();
            Reply::pending(async move {
                // A session that is gone took its question with it.
                if let Some(session) = session {
                    session.send(withdrawn).await;
                }
            })
        })
        // The engine asks now and then whether an open question is still
        // there. The asker is, always, so the session has to say: one that
        // was started again since has no question any more.
        .mutate_on::<ProposalStillOpen>(|actor, ctx| {
            let open = ctx.message().clone();
            let id = open.id.clone();
            let session = actor.model.session();
            let to = session.map(|session| ctx.new_envelope(&session.reply_address()));
            Reply::pending(hand_on(to, open, id, ctx.reply_envelope()))
        });
}

/// Hands a message about the proposal `id` on to the session. Where there
/// is no session to take it, the engine is told that nobody was asked, so
/// the model never waits for an answer that cannot come.
async fn hand_on<M: ActonMessage + 'static>(
    to: Option<OutboundEnvelope>,
    message: M,
    id: ProposalId,
    reply: OutboundEnvelope,
) {
    let taken = match to {
        Some(to) => to.try_send(message).await.is_ok(),
        None => false,
    };
    if !taken {
        tracing::warn!("no session is running to put a proposal to the person");
        reply
            .send(ProposalAnswered::new(id, ProposalAnswer::Withdrawn))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(about: About, can_save: bool) -> Proposal {
        Proposal {
            id: ProposalId::new(),
            about,
            provider: Some(Arc::from("local")),
            now: Arc::from("0.7"),
            to: Arc::from("0.2"),
            reason: Arc::from("Fewer surprises."),
            can_save,
            open: true,
        }
    }

    #[test]
    fn a_yes_to_a_temperature_is_the_engines_to_carry_out() {
        let asked = proposal(About::Temperature, true);

        assert_eq!(asked.answer(Verdict::No), ProposalAnswer::Declined);
        assert_eq!(
            asked.answer(Verdict::ForNow),
            ProposalAnswer::Keep(KeepSetting::ThisRun)
        );
        assert_eq!(
            asked.answer(Verdict::Save),
            ProposalAnswer::Keep(KeepSetting::Saved)
        );
    }

    #[test]
    fn nothing_is_saved_where_there_is_nothing_to_save_to() {
        assert_eq!(
            proposal(About::Temperature, false).answer(Verdict::Save),
            ProposalAnswer::Keep(KeepSetting::ThisRun)
        );
    }

    #[test]
    fn a_yes_to_an_effort_is_done_by_the_chat_and_never_saved() {
        let asked = proposal(About::Effort(ReasoningEffort::High), true);

        assert_eq!(asked.answer(Verdict::No), ProposalAnswer::Declined);
        for yes in [Verdict::ForNow, Verdict::Save] {
            assert_eq!(asked.answer(yes), ProposalAnswer::Done { saved: false });
        }
    }

    #[test]
    fn the_engine_hears_the_effort_the_chat_picked_and_no_temperature() {
        let mut answers = Answers {
            provider: Arc::from("local"),
            model: Arc::from("model-a"),
            effort: Some(ReasoningEffort::Low),
        };
        let on = chat_on(&answers);
        assert_eq!(on.provider, "local");
        assert_eq!(on.effort.as_deref(), Some("low"));
        assert_eq!(on.temperature, None);

        answers.effort = None;
        assert_eq!(chat_on(&answers).effort, None);
    }
}
