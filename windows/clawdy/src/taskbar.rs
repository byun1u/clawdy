//! Reads the Windows 11 taskbar layout and finds the free zones for the pet.
//! Facts behind this code: docs/windows.md, "Taskbar layout facts".

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition,
    TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
    UIA_ButtonControlTypeId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

/// A horizontal range in physical screen pixels, `left` inclusive, `right` exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub left: i32,
    pub right: i32,
}

impl Span {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// `Shell_TrayWnd` handle (changes when Explorer restarts).
    pub tray: usize,
    pub taskbar: Rect,
    /// Taskbar icons centered (`TaskbarAl` missing or 1). The left zone exists only then.
    pub centered: bool,
    pub left_zone: Option<Span>,
    pub right_zone: Option<Span>,
}

/// Zones narrower than this are treated as "no room".
const MIN_ZONE: i32 = 24;
/// Breathing room between the pet's zone and neighbouring taskbar elements.
const MARGIN: i32 = 6;

/// `TaskbarAl`: 0 = left-aligned icons; 1 or missing = centered (the Windows 11 default).
pub fn icons_centered() -> bool {
    let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let name = wide("TaskbarAl");
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    rc != 0 || value != 0
}

/// UI Automation reader. Create it on a COM-initialized (MTA) worker thread, never on the
/// UI thread: our window is a child of Explorer's taskbar, so the two threads' input is
/// attached and a cross-process UIA call from the UI thread could deadlock.
pub struct Probe {
    uia: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    all: IUIAutomationCondition,
}

impl Probe {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let cache = uia.CreateCacheRequest()?;
            for property in [
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_ClassNamePropertyId,
                UIA_AutomationIdPropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            let all = uia.CreateTrueCondition()?;
            Ok(Self { uia, cache, all })
        }
    }

    /// Reads every button on the taskbar in one cross-process round trip and computes the zones.
    pub fn layout(&self, tray: usize, taskbar: Rect) -> windows::core::Result<Layout> {
        let mut tray_left = taskbar.right;
        let mut start: Option<Span> = None;
        let mut buttons: Vec<Span> = Vec::new();

        unsafe {
            let root = self.uia.ElementFromHandle(HWND(tray as *mut _))?;
            let found = root.FindAllBuildCache(TreeScope_Descendants, &self.all, &self.cache)?;
            for i in 0..found.Length()? {
                let element = found.GetElement(i)?;
                if element.CachedControlType()? != UIA_ButtonControlTypeId {
                    continue;
                }
                let r = element.CachedBoundingRectangle()?;
                if r.right <= r.left || r.right <= taskbar.left || r.left >= taskbar.right {
                    continue;
                }
                let span = Span {
                    left: r.left,
                    right: r.right,
                };
                let class = String::from_utf16_lossy(&element.CachedClassName()?);
                if class.starts_with("SystemTray.") {
                    tray_left = tray_left.min(r.left);
                    continue;
                }
                if String::from_utf16_lossy(&element.CachedAutomationId()?) == "StartButton" {
                    start = Some(span);
                }
                buttons.push(span);
            }
        }

        let centered = icons_centered();
        Ok(compute(tray, taskbar, centered, tray_left, start, &buttons))
    }
}

fn compute(
    tray: usize,
    taskbar: Rect,
    centered: bool,
    tray_left: i32,
    start: Option<Span>,
    buttons: &[Span],
) -> Layout {
    // Right zone: from the last app/system button before the tray up to the tray.
    let icons_right = buttons
        .iter()
        .filter(|b| b.right <= tray_left)
        .map(|b| b.right)
        .max()
        .unwrap_or(taskbar.left);
    let right_zone = shrink(Span {
        left: icons_right,
        right: tray_left,
    });

    // Left zone: only with centered icons; from the taskbar edge (or a left-side button such
    // as Widgets) up to the first button of the centered group.
    let left_zone = if centered {
        let group_left = start
            .map(|s| s.left)
            .or_else(|| buttons.iter().map(|b| b.left).min())
            .unwrap_or(taskbar.right);
        let before = buttons
            .iter()
            .filter(|b| b.right <= group_left)
            .map(|b| b.right)
            .max()
            .unwrap_or(taskbar.left);
        shrink(Span {
            left: before,
            right: group_left,
        })
    } else {
        None
    };

    Layout {
        tray,
        taskbar,
        centered,
        left_zone,
        right_zone,
    }
}

fn shrink(span: Span) -> Option<Span> {
    let s = Span {
        left: span.left + MARGIN,
        right: span.right - MARGIN,
    };
    (s.width() >= MIN_ZONE).then_some(s)
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TB: Rect = Rect {
        left: 0,
        top: 1392,
        right: 2560,
        bottom: 1440,
    };

    fn span(left: i32, right: i32) -> Span {
        Span { left, right }
    }

    #[test]
    fn centered_without_widgets_matches_real_taskbar() {
        // Measured on a 2560 px taskbar (2026-12-16): Start 774..819, last app ends at 1787, tray starts at 2302.
        let buttons = [span(774, 819), span(819, 863), span(1743, 1787)];
        let l = compute(1, TB, true, 2302, Some(span(774, 819)), &buttons);
        assert_eq!(l.left_zone, Some(span(6, 768)));
        assert_eq!(l.right_zone, Some(span(1793, 2296)));
    }

    #[test]
    fn widgets_button_pushes_left_zone() {
        let buttons = [span(0, 160), span(774, 819), span(1743, 1787)];
        let l = compute(1, TB, true, 2302, Some(span(774, 819)), &buttons);
        assert_eq!(l.left_zone, Some(span(166, 768)));
    }

    #[test]
    fn left_aligned_icons_have_no_left_zone() {
        let buttons = [span(0, 45), span(45, 89), span(89, 133)];
        let l = compute(1, TB, false, 2302, Some(span(0, 45)), &buttons);
        assert_eq!(l.left_zone, None);
        assert_eq!(l.right_zone, Some(span(139, 2296)));
    }

    #[test]
    fn crowded_taskbar_has_no_room() {
        let buttons = [span(774, 819), span(819, 2290)];
        let l = compute(1, TB, true, 2302, Some(span(774, 819)), &buttons);
        assert_eq!(l.right_zone, None);
    }
}
