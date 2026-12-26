//! Runs the engine's stand-in for OpenAI's sign-in service and API on this
//! machine, to try the app's sign-in without an account and without OpenAI.
//!
//! ```sh
//! cargo run --example chatgpt_stand_in
//! ```
//!
//! It prints one line to start the app against it. The stand-in holds no
//! real credential and reaches nothing outside this machine. Its sign-in
//! page approves at once, as an account it makes up, and its one model
//! answers every question with the same sentence.
//!
//! It also runs a stand-in for a model on this machine and prints the
//! lines that name it in the app's own setup file. With both, a chat can be
//! moved between a model on this machine and one of the plan's in the
//! window, which asks first.

use acton_ai_desktop::account::service::{NAME, STAND_IN};
use acton_ai_testkit::chatgpt::StandIn;
use acton_ai_testkit::{MockServer, Round};

#[tokio::main]
async fn main() {
    let stand_in = StandIn::start(NAME).await;
    let local = MockServer::start_looping(vec![Round::text("Hello from this machine.")]).await;
    println!("The stand-in listens at {}", stand_in.base);
    println!("Start the app against it with:");
    println!("  {STAND_IN}={} cargo run", stand_in.base);
    println!("For a model on this machine as well, put this in the app's own setup file:");
    println!("default_provider = \"local\"\n");
    println!("{}", local.provider_toml("local", "local-stand-in"));
    println!("Stop it with Ctrl-C.");
    std::future::pending::<()>().await;
}
