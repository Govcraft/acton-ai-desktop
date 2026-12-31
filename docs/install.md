# Install

Download the file for your computer from [the releases](https://github.com/Govcraft/acton-ai-desktop/releases). The app is not signed yet, so macOS and Windows stop it the first time. The steps below take you past that.

## Check the download

Each release has a file `checksums-sha256.txt`. With it you can see that a file arrived whole. It comes from the same page as the app, so it doesn't prove who made them. Put it beside the file you downloaded, open a terminal in that folder, and run the line for your system.

Linux:

```bash
sha256sum --check --ignore-missing checksums-sha256.txt
```

macOS:

```bash
shasum -a 256 --check --ignore-missing checksums-sha256.txt
```

Both print the name of your file and `OK`. In PowerShell on Windows, a file that is right prints its line from the list, and any other prints nothing:

```powershell
Select-String (Get-FileHash .\acton-ai-desktop-*).Hash checksums-sha256.txt
```

## macOS

For macOS 12 or newer. Take `macos-apple-silicon.dmg` for a Mac with an M1 or newer, and `macos-intel.dmg` for one with an Intel processor.

1. Open the `.dmg` and drag **Acton AI** to **Applications**.
2. Open **Acton AI**. macOS says that it can't check the app. Choose **Done**.
3. Open **System Settings**, then **Privacy & Security**, and scroll down to **Security**. Beside the line about Acton AI, choose **Open Anyway**. The button is there for about an hour after you tried to open the app.

From then on it opens like any other app. A new version asks once more.

## Windows

For Windows 10 or 11 on x86_64. Run `windows-x86_64-setup.exe`. When Windows says that it protected your PC, choose **More info** and then **Run anyway**. The installer needs no administrator and puts **Acton AI** in the Start menu.

For the model to run commands, install [Git for Windows](https://git-scm.com/downloads/win) as well. Commands run in the bash it brings, and without it the model can still read and write files.

To run the app without installing it, unpack the `.zip` and start `acton-ai-desktop.exe` in it.

There is no sandbox on Windows: a tool you allow can change whatever you can.

## Linux

For x86_64 and arm64, with glibc 2.31 or newer: Debian 11, Ubuntu 20.04, RHEL 9, or anything since. The window needs X11 or Wayland and a graphics driver for Vulkan or OpenGL ES.

**Debian, Ubuntu and their relatives**: install the `.deb`. It puts **Acton AI** in the menu.

```bash
sudo apt install ./acton-ai-desktop-*.deb
```

**Any other distribution**: the AppImage is one file that runs where it is.

```bash
chmod +x acton-ai-desktop-*.AppImage
./acton-ai-desktop-*.AppImage
```

If it says that a library is missing, install your distribution's `libxkbcommon-x11`. To have the app in the menu, unpack the `.tar.gz` into `~/.local` instead. `~/.local/bin` has to be in your `PATH` when you log in.

```bash
tar -xzf acton-ai-desktop-*.tar.gz --strip-components=1 -C ~/.local
```

## The first folder

Opened from a menu, the Finder or the Dock, the app starts in your home folder, or on a Mac in `/`. The model gets no tools there, because opening an app is not choosing what a model may work on. The top of the chat says so. Press **Choose a folder** beside it for a new chat with tools in the folder you pick. From a terminal, the app works in the folder you start it in, or in the one you name:

```bash
acton-ai-desktop --workspace ~/some/project
```

## Commands from your terminal

Started from the Finder, the Dock or a menu, the app asks your shell for its `PATH`, so that the model finds the same commands you do. It waits three seconds at most. If your shell gave no answer, the help page says why, under **When a command is not found**. Start the app from a terminal then, and it has the `PATH` of that terminal.

## Update

The app does not look for new versions. Take the new file from [the releases](https://github.com/Govcraft/acton-ai-desktop/releases), close the app, and install as you did the first time:

- **macOS**: drag **Acton AI** to **Applications** and choose **Replace**. macOS asks once more whether to open it.
- **Windows**: run the new installer. It takes the place of the earlier version.
- **Debian, Ubuntu and their relatives**: install the new `.deb`.
- **AppImage**: use the new file instead of the old one.
- **`.tar.gz`**: unpack the new one over the old.

Delete the earlier download first. The commands above end in `*`, and with two versions in the folder they would take both.

Your chats and settings stay. `acton-ai-desktop --version` says which version you have. The first candidate, `v0.1.0-rc.1`, says only `0.1.0`.

## Remove

- **macOS**: move **Acton AI** from **Applications** to the Trash.
- **Windows**: open **Settings**, then **Apps**, and uninstall **Acton AI**. If you unpacked the `.zip`, delete its folder.
- **Debian, Ubuntu and their relatives**: `sudo apt remove acton-ai-desktop`
- **AppImage**: delete the file.
- **`.tar.gz`**: delete what it put into `~/.local`:

  ```bash
  cd ~/.local && rm -r bin/acton-ai-desktop share/applications/acton-ai-desktop.desktop \
    share/doc/acton-ai-desktop share/icons/hicolor/*/apps/acton-ai-desktop.*
  ```

Your chats, your settings and a ChatGPT sign-in are still there afterwards. To delete them too, delete the folders named `acton-ai-desktop`:

| System | Where they are |
|---|---|
| Linux | `~/.config` and `~/.local/share` |
| macOS | `~/Library/Application Support` |
| Windows | `%APPDATA%` |

A folder named `acton-ai` beside them is shared with the `acton-ai` command. It holds what is remembered about your projects, and the tasks of your agents with files that may not be merged yet. Look before you delete that one. Agents and projects you made in the app are in `~/.agents`, which the command reads too.
