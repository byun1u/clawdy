//! The system's own backdrop for our menu and list panels, so they look like macOS menus: Liquid
//! Glass (`NSGlassEffectView`) on macOS 26 and newer, the menu material (`NSVisualEffectView`) on
//! macOS 15. Our text and highlights are drawn in a layer-backed view on top of it.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, available};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSGlassEffectView, NSPanel, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// Gives `panel` a system backdrop with rounded corners; returns the view to draw into.
pub fn install(mtm: MainThreadMarker, panel: &NSPanel, radius: f64) -> Retained<NSView> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0));
    let fill =
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    let container = NSView::initWithFrame(mtm.alloc(), frame);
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
