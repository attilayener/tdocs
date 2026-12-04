//! Copying text: the system's clipboard program when there is one, else the terminal's own escape.

use std::io::Write;
use std::process::{Command, Stdio};

fn pipe(program: &str, arguments: &[&str], bytes: &[u8]) -> bool {
    let child = Command::new(program).args(arguments).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let written = child.stdin.take().is_some_and(|mut input| input.write_all(bytes).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

/// Puts text on the Windows clipboard. `clip.exe` would leave a byte order mark in front of it.
#[cfg(windows)]
fn system(text: &str) -> bool {
    use std::ffi::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(window: *mut c_void) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void;
        fn CloseClipboard() -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    }
    const UNICODE_TEXT: u32 = 13;
    const MOVEABLE: u32 = 2;
    let wide: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    // SAFETY: the block is as large as what is copied into it, and belongs to the system only once
    // SetClipboardData has taken it; otherwise it is freed here.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        let memory = GlobalAlloc(MOVEABLE, wide.len() * 2);
        let target = if memory.is_null() { std::ptr::null_mut() } else { GlobalLock(memory) };
        let mut taken = false;
        if !target.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), target.cast::<u16>(), wide.len());
            GlobalUnlock(memory);
            taken = EmptyClipboard() != 0 && !SetClipboardData(UNICODE_TEXT, memory).is_null();
        }
        if !taken && !memory.is_null() {
            GlobalFree(memory);
        }
        CloseClipboard();
        taken
    }
}

#[cfg(not(windows))]
fn system(_text: &str) -> bool {
    false
}

pub fn copy(text: &str) {
    let copied = if cfg!(windows) {
        system(text)
    } else if cfg!(target_os = "macos") {
        pipe("pbcopy", &[], text.as_bytes())
    } else {
        [("wl-copy", &[][..]), ("xclip", &["-selection", "clipboard"][..]), ("termux-clipboard-set", &[][..])]
            .iter()
            .any(|(program, arguments)| pipe(program, arguments, text.as_bytes()))
    };
    if !copied {
        // OSC 52, which many terminals honour, also over ssh
        let mut out = std::io::stdout();
        let _ = write!(out, "\x1b]52;c;{}\x07", crate::host::base64(text.as_bytes()));
        let _ = out.flush();
    }
}
