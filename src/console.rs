//! Where `--help` and a wrong option are printed on Windows.
//!
//! The released app is a program with a window, and Windows starts those
//! without a console, even from a terminal. What they print goes nowhere and
//! no error says so. The app can ask for the console of the program that
//! started it, though.

/// Lets this program print to the terminal it was started from, if it was.
///
/// Does nothing where a program always has that: off Windows, and in a debug
/// build. Output that was sent to a file or another program still goes there.
#[cfg(not(windows))]
pub fn attach() {}

/// Lets this program print to the terminal it was started from, if it was.
///
/// Does nothing where a program always has that: off Windows, and in a debug
/// build. Output that was sent to a file or another program still goes there.
#[cfg(windows)]
pub fn attach() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // It fails when there is no console to share, or this program has one
    // already. Neither needs anything done.
    //
    // SAFETY: the call takes a number and touches none of our memory.
    let _attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
