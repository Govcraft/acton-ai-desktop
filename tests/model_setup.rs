//! Reading the model's setup from files, and starting the engine from it.

use std::path::Path;

use acton_ai_desktop::engine;
use acton_ai_desktop::setup::{self, Candidate, Origin, Problem, Via};

/// A setup with one provider on this machine. Nothing is sent to it: the
/// engine only talks to a provider when a question is asked.
const LOCAL: &str = r#"
default_provider = "local"

[providers.local]
type = "ollama"
model = "qwen3:8b"
base_url = "http://127.0.0.1:9"
context_window_tokens = 32768

[mcp_servers.files]
command = "a-server-that-must-not-start"
"#;

fn candidate(origin: Origin, file: &Path) -> Candidate {
    Candidate {
        origin,
        file: file.to_owned(),
    }
}

#[test]
fn the_apps_own_file_wins_over_the_shared_one() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let own = folder.path().join("own.toml");
    let shared = folder.path().join("shared.toml");
    std::fs::write(&own, LOCAL)?;
    std::fs::write(&shared, LOCAL.replace("qwen3:8b", "another-model"))?;

    let setup = setup::read(&[
        candidate(Origin::Own, &own),
        candidate(Origin::Shared, &shared),
    ])
    .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert_eq!(setup.source, candidate(Origin::Own, &own));
    assert_eq!(setup.config.providers["local"].model, "qwen3:8b");
    assert!(setup.config.mcp_servers.is_empty());
    Ok(())
}

#[test]
fn the_shared_file_is_used_when_the_app_has_none() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let shared = folder.path().join("shared.toml");
    std::fs::write(&shared, LOCAL)?;

    let setup = setup::read(&[
        candidate(Origin::Own, &folder.path().join("missing.toml")),
        candidate(Origin::Shared, &shared),
    ])
    .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert_eq!(setup.source.origin, Origin::Shared);
    Ok(())
}

#[test]
fn a_file_that_cannot_be_read_as_a_setup_is_named_with_the_reason() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let broken = folder.path().join("broken.toml");
    std::fs::write(&broken, "default_provider = [")?;

    let problem = setup::read(&[candidate(Origin::Own, &broken)]).map(|setup| setup.source);

    assert!(
        matches!(&problem, Err(Problem::Unusable { file, reason }) if file == &broken && !reason.is_empty()),
        "got {problem:?}"
    );
    Ok(())
}

#[test]
fn a_file_with_no_provider_is_not_a_setup() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let empty = folder.path().join("empty.toml");
    std::fs::write(&empty, "")?;

    let problem = setup::read(&[candidate(Origin::Own, &empty)]).map(|setup| setup.source);

    assert_eq!(
        problem,
        Err(Problem::Unusable {
            file: empty,
            reason: "it names no provider".to_owned(),
        })
    );
    Ok(())
}

/// A paid provider with a spend cap, as the `acton-ai` command's file may
/// have it.
const CAPPED: &str = r#"
[providers.paid]
type = "anthropic"
model = "a-model"
api_key = "not-a-real-key"

[providers.paid.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0

[budget]
total_usd = 5.0
"#;

#[test]
fn a_cap_kept_in_the_commands_ledger_does_not_start_a_model() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let own = folder.path().join("own.toml");
    let shared = folder.path().join("shared.toml");
    std::fs::write(&shared, format!("{CAPPED}ledger = \"spend.db\"\n"))?;

    let problem = setup::read(&[
        candidate(Origin::Own, &own),
        candidate(Origin::Shared, &shared),
    ])
    .map(|setup| setup.source);

    assert_eq!(
        problem,
        Err(Problem::CapNeedsLedger {
            file: shared,
            ledger: "spend.db".into(),
            own: Some(own),
        })
    );
    Ok(())
}

#[test]
fn the_same_cap_in_the_apps_own_file_is_the_apps_to_keep() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let own = folder.path().join("own.toml");
    std::fs::write(&own, format!("{CAPPED}ledger = \"spend.db\"\n"))?;

    let setup = setup::read(&[candidate(Origin::Own, &own)])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert!(setup.config.budget.is_some_and(|cap| cap.ledger.is_some()));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cap_from_the_shared_file_is_in_force_in_the_engine() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let shared = folder.path().join("shared.toml");
    std::fs::write(&shared, CAPPED)?;
    let setup = setup::read(&[candidate(Origin::Shared, &shared)])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    let opened = engine::open(setup)
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert!(opened.engine.enforces_spend_cap());
    opened.engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_starts_on_the_provider_the_setup_names() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("config.toml");
    std::fs::write(&file, LOCAL)?;
    let setup = setup::read(&[candidate(Origin::Own, &file)])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    let opened = engine::open(setup)
        .await
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    assert!(!opened.engine.enforces_spend_cap());
    assert_eq!(opened.using.model, "qwen3:8b");
    assert_eq!(
        opened.using.via,
        Via::Provider {
            name: "local".to_owned(),
            file,
        }
    );
    opened.engine.shutdown().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setup_the_engine_refuses_is_a_problem_to_show() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("config.toml");
    std::fs::write(
        &file,
        LOCAL.replace(
            "default_provider = \"local\"",
            "default_provider = \"gone\"",
        ),
    )?;
    let setup = setup::read(&[candidate(Origin::Own, &file)])
        .map_err(|problem| anyhow::anyhow!("{problem:?}"))?;

    let problem = engine::open(setup).await.map(|opened| opened.using);

    assert!(
        matches!(&problem, Err(Problem::Unusable { file: named, reason }) if named == &file && reason.contains("gone")),
        "got {problem:?}"
    );
    Ok(())
}
