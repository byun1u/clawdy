//! Brings a session's EXISTING window to the front. Never opens a new window.
//!
//! - CLI in Windows Terminal: the Claude Code process's pseudo-console window is owned by the
//!   WT window that hosts it, and the console title equals the WT tab name (verified
//!   2026-12-16), so we focus that window and select the tab through UI Automation.
//! - CLI in a classic console: focus the console window.
//! - Claude Desktop (Code tab, chat): activate the Claude Desktop window.
//! - VS Code: activate the VS Code window whose title contains the session's folder.

use std::os::windows::process::CommandExt;

use windows::Win32::Foundation::HWND as WHWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationSelectionItemPattern, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_SelectionItemPatternId,
    UIA_TabItemControlTypeId,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleTitleW, GetConsoleWindow,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GW_OWNER, GetAncestor, GetClassNameW, GetWindow,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_RESTORE, SetForegroundWindow, ShowWindow,
};

use crate::procs::image_path;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub claude_pid: Option<u32>,
    pub cwd: Option<String>,
}

/// Runs on a short-lived thread so the UI never blocks on another process.
pub fn focus(target: Target) {
    std::thread::spawn(move || {
        if !focus_now(&target) {
            // not the whole target: a chat's title is never logged (PROTOCOL §6)
            eprintln!(
                "focus: no window found for {} (process {:?})",
                target.host, target.claude_pid
            );
        }
    });
}

pub fn focus_now(target: &Target) -> bool {
    match target.host.as_str() {
        "desktop-code" | "desktop-chat" | "desktop-design" => activate_claude_desktop(),
        "vscode" => activate_vscode(target.cwd.as_deref()),
        _ => target.claude_pid.is_some_and(focus_terminal),
    }
}

/// `clawdy.exe --console-of <pid>`: prints "<root window>\t<console title>" for that process.
/// Runs in a separate process because attaching to another console detaches our own.
pub fn print_console_of(pid: u32) -> i32 {
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return 1;
        }
        let console = GetConsoleWindow();
        let mut buf = [0u16; 1024];
        let len = GetConsoleTitleW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        let root = GetAncestor(console, GA_ROOTOWNER);
        FreeConsole();
        let root = if root.is_null() { console } else { root };
        println!(
            "{}\t{}",
            root as usize,
            String::from_utf16_lossy(&buf[..len.min(buf.len())])
        );
    }
    0
}

fn focus_terminal(pid: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Ok(out) = std::process::Command::new(exe)
        .args(["--console-of", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((root, title)) = text.trim_end().split_once('\t') else {
        return false;
    };
    let Ok(root) = root.parse::<usize>() else {
        return false;
    };
    let root = root as HWND;
    if root.is_null() {
        return false;
    }
    bring_to_front(root);
    if class_name(root) == "CASCADIA_HOSTING_WINDOW_CLASS" {
        select_terminal_tab(root, title);
    }
    true
}

/// Tab names carry a status glyph (✳, ◐, …) that changes; compare without it.
fn normalize(title: &str) -> &str {
    title
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim()
}

fn select_terminal_tab(window: HWND, title: &str) {
    let wanted = normalize(title);
    if wanted.is_empty() {
        return;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(uia) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        let Ok(root) = uia.ElementFromHandle(WHWND(window)) else {
            return;
        };
        let Ok(cache) = uia.CreateCacheRequest() else {
            return;
        };
        let _ = cache.AddProperty(UIA_NamePropertyId);
        let _ = cache.AddProperty(UIA_ControlTypePropertyId);
        let Ok(all) = uia.CreateTrueCondition() else {
            return;
        };
        let Ok(found) = root.FindAllBuildCache(TreeScope_Descendants, &all, &cache) else {
            return;
        };
        for i in 0..found.Length().unwrap_or(0) {
            let Ok(el) = found.GetElement(i) else {
                continue;
            };
            if el.CachedControlType().ok() != Some(UIA_TabItemControlTypeId) {
                continue;
            }
            let name = el
                .CachedName()
                .map(|n| String::from_utf16_lossy(&n))
                .unwrap_or_default();
            if normalize(&name) == wanted {
                if let Ok(pattern) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                ) {
                    let _ = pattern.Select();
                }
                return;
            }
        }
    }
}

fn activate_claude_desktop() -> bool {
    let window = top_level_windows().into_iter().find(|&h| {
        let path = image_path(window_pid(h))
            .unwrap_or_default()
            .to_ascii_lowercase();
        clawdy_core::procs::is_claude_desktop_exe(&path) && path.ends_with("\\claude.exe")
    });
    window.is_some_and(|h| {
        bring_to_front(h);
        true
    })
}

fn activate_vscode(cwd: Option<&str>) -> bool {
    let folder = cwd
        .and_then(|c| c.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next())
        .unwrap_or("")
        .to_lowercase();
    let windows: Vec<HWND> = top_level_windows()
        .into_iter()
        .filter(|&h| {
            clawdy_core::procs::is_vscode_like_exe(&image_path(window_pid(h)).unwrap_or_default())
        })
        .collect();
    let chosen = windows
        .iter()
        .copied()
        .find(|&h| !folder.is_empty() && window_title(h).to_lowercase().contains(&folder))
        .or_else(|| windows.first().copied());
    chosen.is_some_and(|h| {
        bring_to_front(h);
        true
    })
}

fn bring_to_front(h: HWND) {
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}

/// Visible, titled, unowned top-level windows.
fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> i32 {
        let list = unsafe { &mut *(lp as *mut Vec<HWND>) };
        let visible = unsafe { IsWindowVisible(h) } != 0;
        let owned = !unsafe { GetWindow(h, GW_OWNER) }.is_null();
        if visible && !owned && unsafe { GetWindowTextLengthW(h) } > 0 {
            list.push(h);
        }
        1
    }
    let mut list: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut list as *mut Vec<HWND> as LPARAM) };
    list
}

fn window_pid(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}

fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn tab_titles_match_without_status_glyph() {
        assert_eq!(normalize("✳ Аналіз вебхуків"), "Аналіз вебхуків");
        assert_eq!(normalize("◐ Clawdy taskbar"), normalize("✳ Clawdy taskbar"));
        assert_eq!(normalize("plain"), "plain");
    }
}
