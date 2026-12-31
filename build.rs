//! Says which version this is, and on Windows puts it into the program with the
//! icon. Elsewhere the packages carry the icon.

use std::error::Error;

/// Set by the release workflow, which knows from the tag that a build is a
/// candidate. `Cargo.toml` has the version of the release alone.
const WHOLE: &str = "ACTON_AI_DESKTOP_VERSION";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed={WHOLE}");
    let own = std::env::var("CARGO_PKG_VERSION")?;
    let whole = match std::env::var(WHOLE) {
        Ok(whole) if whole.split('-').next() == Some(&own) => whole,
        Ok(other) => return Err(format!("{WHOLE} is {other}, and Cargo.toml says {own}").into()),
        Err(_) => own,
    };
    println!("cargo:rustc-env=APP_VERSION={whole}");
    #[cfg(windows)]
    into_the_program(&whole)?;
    Ok(())
}

#[cfg(windows)]
fn into_the_program(version: &str) -> Result<(), Box<dyn Error>> {
    let part = |name| std::env::var(format!("CARGO_PKG_VERSION_{name}"));
    let numbers = format!("{},{},{},0", part("MAJOR")?, part("MINOR")?, part("PATCH")?);

    println!("cargo:rerun-if-changed=packaging/windows/acton-ai-desktop.ico");
    println!("cargo:rerun-if-changed=packaging/windows/acton-ai-desktop.rc");
    embed_resource::compile(
        "packaging/windows/acton-ai-desktop.rc",
        embed_resource::ParamsMacros([
            format!("VERSION=\"{version}\""),
            format!("VERSION_NUMBERS={numbers}"),
        ]),
    )
    .manifest_required()?;
    Ok(())
}
