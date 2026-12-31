//! Puts the icon and the version into the program on Windows. Elsewhere it
//! does nothing: there the packages carry them.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let version = std::env::var("CARGO_PKG_VERSION")?;
    let part = |name| std::env::var(format!("CARGO_PKG_VERSION_{name}"));
    let numbers = format!("{},{},{},0", part("MAJOR")?, part("MINOR")?, part("PATCH")?);

    println!("cargo:rerun-if-changed=packaging/windows/acton-ai-desktop.ico");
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
