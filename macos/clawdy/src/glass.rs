//! The system's own backdrop for our menu and list panels, so they look like macOS menus: Liquid
//! Glass (`NSGlassEffectView`) on macOS 26 and newer, the menu material (`NSVisualEffectView`) on
//! macOS 15. Our text and highlights are drawn in a layer-backed view on top of it.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, available, define_class};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSGlassEffectView, NSPanel, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// Gives `panel` a system backdrop with rounded corners; returns the view to draw into.
pub fn install(mtm: MainThreadMarker, panel: &NSPanel, radius: f64) -> Retained<NSView> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0));
    let fill =
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    let container = NSView::initWithFrame(mtm.alloc(), frame);
    // the window's shadow follows what is drawn: without this clip the glass leaves a trace in the
    // square corners, and the shadow outlines them instead of the round ones
    container.setWantsLayer(true);
    if let Some(l) = container.layer() {
        l.setCornerRadius(radius);
        l.setMasksToBounds(true);
    }
    let backdrop: Retained<NSView> = if available!(macos = 26.0) {
        let glass = NSGlassEffectView::initWithFrame(mtm.alloc(), frame);
        glass.setCornerRadius(radius);
        Retained::into_super(glass)
    } else {
        let v = NSVisualEffectView::initWithFrame(mtm.alloc(), frame);
        v.setMaterial(NSVisualEffectMaterial::Menu);
        v.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        v.setState(NSVisualEffectState::Active);
        v.setWantsLayer(true);
        if let Some(l) = v.layer() {
            l.setCornerRadius(radius);
            l.setMasksToBounds(true);
        }
        Retained::into_super(v)
    };
    backdrop.setAutoresizingMask(fill);
    container.addSubview(&backdrop);
    let content = NSView::initWithFrame(mtm.alloc(), frame);
    content.setAutoresizingMask(fill);
    content.setWantsLayer(true);
    container.addSubview(&content);
    panel.setContentView(Some(&container));
    content
}

define_class!(
    /// A borderless panel that can take the keyboard without making Clawdy the active app (a
    /// borderless window cannot by default): while the list or the menu is open, Esc reaches us
    /// with no permission, as in Spotlight. The app in front stays active and gets the keyboard
    /// back when the panel closes.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "ClawdyKeyPanel"]
    pub struct KeyPanel;

    impl KeyPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

/// A borderless, non-activating panel that can become key (the list, the menu).
pub fn key_panel(mtm: MainThreadMarker, size: NSSize) -> Retained<NSPanel> {
    let panel = unsafe {
        objc2::msg_send![
            KeyPanel::alloc(mtm),
            initWithContentRect: NSRect::new(NSPoint::new(0.0, 0.0), size),
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    let panel: Retained<KeyPanel> = panel;
    Retained::into_super(panel)
}
