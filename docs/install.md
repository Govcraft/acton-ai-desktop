# Install

Download the file for your computer from [the releases](https://github.com/Govcraft/acton-ai-desktop/releases). The app is not signed yet, so macOS and Windows stop it the first time. The steps below take you past that.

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

## Commands from your terminal

Started from the Finder, the Dock or a menu, the app asks your shell for its `PATH`, so that the model finds the same commands you do. It waits three seconds at most. If your shell gave no answer, the help page says why, under **When a command is not found**. Start the app from a terminal then, and it has the `PATH` of that terminal.
