//! Asking a project's kept questions again, to see which answers are wrong
//! now.
//!
//! A person keeps a question with what a right answer must have on the page
//! that checks an answer ([`crate::checks`]) or with the `acton-ai`
//! command's `/case`. The engine asks them all and judges the answers
//! ([`acton_ai::eval`]), of one model or of several side by side. What is
//! here says what can be chosen ([`plan`]), decides what happens after what
//! ([`state`]), says how answers count ([`came`]), keeps the results
//! ([`shelf`]), and has it done ([`desk`]).
//!
//! None of it knows of a window: a front end says what the person does and
//! reads a view.

pub mod came;
pub mod desk;
pub mod plan;
pub mod shelf;
pub mod state;
