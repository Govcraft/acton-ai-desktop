# Making a release

[release.yml](.github/workflows/release.yml) does the work. Each run tests the commit on every system, builds and packs the app, and starts what it packed. How it was started decides what it publishes:

| Started by | Example | Publishes |
| --- | --- | --- |
| Hand, on any branch | Actions > Release > Run workflow | nothing: the packages stay on the run's page |
| A tag with a hyphen | `v0.1.0-rc.1` | a pre-release; the latest release stays as it is |
| A tag without one | `v0.1.0` | a release |

Nothing is published unless every job passed. The app does not go to crates.io, because it uses acton-ai from a commit of its repository. The notes name that commit.

## Steps

1. Set `version` in `Cargo.toml` to the version of the release, without a hyphen, and merge that. A tag for another version fails within a minute. Write what is new for the people who use the app into `packaging/notes/VERSION.md`, such as `packaging/notes/0.1.0-rc.2.md`. The release's page begins with it.
2. Run the workflow by hand on `main`. That also warms the build caches, which a tag can only read from `main`.
3. Look at the pictures on the run's page. They show the window that each package opened.
4. Tag the commit `v0.1.0-rc.1`, and try the packages of the pre-release on real machines. A fault gets a fix on `main` and the next candidate.
5. Tag the commit of the last candidate `v0.1.0`.

## The packages

[packaging](packaging) has a folder for each system. `package.sh` or `package.ps1` makes the packages there from a built program, and `check.sh` or `check.ps1` installs one, starts it, and has the built-in model write a file. That file shows that the sandbox works from the package, since each tool call runs in a second copy of the program.

On Linux you can make and check them yourself:

```bash
cargo build --release
packaging/notices.sh target/notices.txt
packaging/linux/package.sh target/release/acton-ai-desktop 0.1.0 target/notices.txt target/packages
packaging/linux/check.sh target/window.png target/packages/*.AppImage
```

Such a package starts only on a system as new as yours. The workflow builds on Ubuntu 20.04.

## Signing

Nothing is signed yet. What it would take:

- **macOS**: an Apple Developer ID and notarization. Then the warning on the first start goes away.
- **Windows**: a certificate from a signing service. SignPath offers one free of charge to open source projects.

`packaging/linux/package.sh` fetches the AppImage runtime from a pinned release and checks its checksum. To take a newer one, change the release and both checksums.
