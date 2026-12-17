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

/// The screen edge the taskbar is docked to (Windows 11 lets the user pick any of the four).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    /// A taskbar along the top or bottom edge: the pet walks left and right.
    pub fn horizontal(self) -> bool {
        matches!(self, Edge::Bottom | Edge::Top)
    }

    /// The edge of a taskbar `bar` on a monitor `screen`.
    pub fn of(bar: Rect, screen: Rect) -> Edge {
        if bar.right - bar.left >= bar.bottom - bar.top {
            if bar.top - screen.top <= screen.bottom - bar.bottom {
                Edge::Top
            } else {
                Edge::Bottom
            }
        } else if bar.left - screen.left <= screen.right - bar.right {
            Edge::Left
        } else {
            Edge::Right
        }
    }
}

/// A screen point next to the pet just outside the taskbar, and the taskbar's edge: bubbles and
/// the list open from it away from the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
    pub edge: Edge,
}

/// A range along the taskbar in physical screen pixels (x for a horizontal taskbar, y for a
/// vertical one), `left` inclusive, `right` exclusive.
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
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// The rectangle's range along a taskbar docked to `edge`.
    pub fn along(&self, edge: Edge) -> Span {
        if edge.horizontal() {
            Span {
                left: self.left,
                right: self.right,
            }
        } else {
            Span {
                left: self.top,
                right: self.bottom,
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// `Shell_TrayWnd` handle (changes when Explorer restarts).
    pub tray: usize,
    pub taskbar: Rect,
    pub edge: Edge,
    /// Taskbar icons centered (`TaskbarAl` missing or 1). The left zone exists only then.
    pub centered: bool,
    pub left_zone: Option<Span>,
    pub right_zone: Option<Span>,
    /// The taskbar's buttons (Start, search, apps...) along the taskbar, tray excluded.
    pub icons: Vec<Span>,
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
    buttons: IUIAutomationCondition,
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
            // buttons only: every element the zones need is one, and Explorer serves less
            let buttons = uia.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &windows::Win32::System::Variant::VARIANT::from(UIA_ButtonControlTypeId.0),
            )?;
            Ok(Self {
                uia,
                cache,
                buttons,
            })
        }
    }

    /// Reads every button on the taskbar in one cross-process round trip and computes the zones.
    /// `None` when the read is not a whole taskbar: while Explorer's right-click menu is open
    /// (and while it starts) the tree has no buttons at all, and zones computed from that would
    /// span the whole bar.
    pub fn layout(
        &self,
        tray: usize,
        taskbar: Rect,
        edge: Edge,
    ) -> windows::core::Result<Option<Layout>> {
        let bar = taskbar.along(edge);
        let mut tray_left = bar.right;
        let mut saw_tray = false;
        let mut start: Option<Span> = None;
        let mut buttons: Vec<Span> = Vec::new();

        unsafe {
            let root = self.uia.ElementFromHandle(HWND(tray as *mut _))?;
            let found =
                root.FindAllBuildCache(TreeScope_Descendants, &self.buttons, &self.cache)?;
            for i in 0..found.Length()? {
                let element = found.GetElement(i)?;
                if element.CachedControlType()? != UIA_ButtonControlTypeId {
                    continue;
                }
                let r = element.CachedBoundingRectangle()?;
                let rect = Rect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                };
                // Only buttons on the bar itself, never a flyout or popup Explorer may put
                // beside it.
                if !on_bar(rect, taskbar) {
                    continue;
                }
                let span = rect.along(edge);
                let class = String::from_utf16_lossy(&element.CachedClassName()?);
                if class.starts_with("SystemTray.") {
                    saw_tray = true;
                    tray_left = tray_left.min(span.left);
                    continue;
                }
                if String::from_utf16_lossy(&element.CachedAutomationId()?) == "StartButton" {
                    start = Some(span);
                }
                buttons.push(span);
            }
        }

        if !complete(saw_tray, &buttons) {
            return Ok(None);
        }
        let centered = icons_centered();
        Ok(Some(compute(
            tray, taskbar, edge, centered, tray_left, start, &buttons,
        )))
    }
}

/// Zones along the taskbar ("left" = before the icons, "right" = between the icons and the
/// tray; on a vertical taskbar that is above the icons and below them).
fn compute(
    tray: usize,
    taskbar: Rect,
    edge: Edge,
    centered: bool,
    tray_left: i32,
    start: Option<Span>,
    buttons: &[Span],
) -> Layout {
    let bar = taskbar.along(edge);
    // Right zone: from the last app/system button before the tray up to the tray.
    let icons_right = buttons
        .iter()
        .filter(|b| b.right <= tray_left)
        .map(|b| b.right)
        .max()
        .unwrap_or(bar.left);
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
            .unwrap_or(bar.right);
        let before = buttons
            .iter()
            .filter(|b| b.right <= group_left)
            .map(|b| b.right)
            .max()
            .unwrap_or(bar.left);
        shrink(Span {
            left: before,
            right: group_left,
        })
    } else {
        None
    };

    let mut icons: Vec<Span> = buttons
        .iter()
        .copied()
        .filter(|b| b.right <= tray_left)
        .collect();
    icons.sort_by_key(|b| b.left);
    Layout {
        tray,
        taskbar,
        edge,
        centered,
        left_zone,
        right_zone,
        icons,
    }
}

/// A read with the tray and at least one other button: a real taskbar, not a passing empty tree.
fn complete(saw_tray: bool, buttons: &[Span]) -> bool {
    saw_tray && !buttons.is_empty()
}

/// A non-empty element whose centre lies on the taskbar (a button on it, not a menu above it).
fn on_bar(r: Rect, taskbar: Rect) -> bool {
    if r.right <= r.left || r.bottom <= r.top {
        return false;
    }
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    cx >= taskbar.left && cx < taskbar.right && cy >= taskbar.top && cy < taskbar.bottom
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
        let l = compute(
            1,
            TB,
            Edge::Bottom,
            true,
            2302,
            Some(span(774, 819)),
            &buttons,
        );
        assert_eq!(l.left_zone, Some(span(6, 768)));
        assert_eq!(l.right_zone, Some(span(1793, 2296)));
    }

    #[test]
    fn widgets_button_pushes_left_zone() {
        let buttons = [span(0, 160), span(774, 819), span(1743, 1787)];
        let l = compute(
            1,
            TB,
            Edge::Bottom,
            true,
            2302,
            Some(span(774, 819)),
            &buttons,
        );
        assert_eq!(l.left_zone, Some(span(166, 768)));
    }

    #[test]
    fn left_aligned_icons_have_no_left_zone() {
        let buttons = [span(0, 45), span(45, 89), span(89, 133)];
        let l = compute(
            1,
            TB,
            Edge::Bottom,
            false,
            2302,
            Some(span(0, 45)),
            &buttons,
        );
        assert_eq!(l.left_zone, None);
        assert_eq!(l.right_zone, Some(span(139, 2296)));
    }

    #[test]
    fn edge_of_the_taskbar() {
        let screen = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(Edge::of(TB, screen), Edge::Bottom);
        assert_eq!(
            Edge::of(
                Rect {
                    left: 0,
                    top: 0,
                    right: 2560,
                    bottom: 32
                },
                screen
            ),
            Edge::Top
        );
        assert_eq!(
            Edge::of(
                Rect {
                    left: 0,
                    top: 0,
                    right: 48,
                    bottom: 1440
                },
                screen
            ),
            Edge::Left
        );
        assert_eq!(
            Edge::of(
                Rect {
                    left: 2512,
                    top: 0,
                    right: 2560,
                    bottom: 1440
                },
                screen
            ),
            Edge::Right
        );
    }

    #[test]
    fn vertical_taskbar_zones_run_along_y() {
        // Measured on a left taskbar (2026-12-16): icons centered from y 314 to 1126, tray from 1236.
        let bar = Rect {
            left: 0,
            top: 0,
            right: 48,
            bottom: 1440,
        };
        let buttons = [span(314, 350), span(350, 386), span(1090, 1126)];
        let l = compute(
            1,
            bar,
            Edge::Left,
            true,
            1236,
            Some(span(314, 350)),
            &buttons,
        );
        assert_eq!(l.left_zone, Some(span(6, 308)));
        assert_eq!(l.right_zone, Some(span(1132, 1230)));
    }

    #[test]
    fn only_elements_on_the_bar_count() {
        // A rectangle above a 1392..1440 taskbar, over the pet's zone.
        let menu_item = Rect {
            left: 1930,
            top: 1340,
            right: 2086,
            bottom: 1374,
        };
        let app_button = Rect {
            left: 1743,
            top: 1392,
            right: 1787,
            bottom: 1440,
        };
        assert!(!on_bar(menu_item, TB));
        assert!(on_bar(app_button, TB));
        assert!(!on_bar(
            Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0
            },
            TB
        ));
        // a side taskbar: a flyout to its right is not on it
        let side = Rect {
            left: 0,
            top: 0,
            right: 48,
            bottom: 1440,
        };
        let flyout = Rect {
            left: 52,
            top: 600,
            right: 300,
            bottom: 640,
        };
        assert!(!on_bar(flyout, side));
    }

    #[test]
    fn an_empty_read_is_not_a_layout() {
        // Seen 2026-12-17: with Explorer's right-click menu open, UI Automation returns no
        // buttons at all, and the zones came out as the whole bar.
        assert!(!complete(false, &[]));
        assert!(!complete(true, &[]));
        assert!(!complete(false, &[span(774, 819)]));
        assert!(complete(true, &[span(774, 819)]));
    }

    #[test]
    fn crowded_taskbar_has_no_room() {
        let buttons = [span(774, 819), span(819, 2290)];
        let l = compute(
            1,
            TB,
            Edge::Bottom,
            true,
            2302,
            Some(span(774, 819)),
            &buttons,
        );
        assert_eq!(l.right_zone, None);
    }
}
