//! The pet on screen: `clawdy-core` draws a frame into a small buffer at one pixel per art cell,
//! and a `CALayer` shows it magnified with the nearest filter, so the GPU scales it. Each frame
//! image is made once and cached; walking only moves the layer. Nothing is redrawn unless the
//! frame or the position changed (CLAUDE.md: redraw only on frame change).

use std::collections::HashMap;

use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_quartz_core::{CALayer, CATransaction, kCAFilterNearest};

use clawdy_core::anim::{Atlas, Player};
use clawdy_core::scenes::Guest;

/// One frame image: clip, frame, mirrored, and the second pet's pose when its contact shadow is
/// drawn.
type ImageKey = (&'static str, usize, bool, Option<(&'static str, usize)>);
/// Frame images kept (the default atlas has fewer; a 112-cell scene frame is 17 KB).
const CACHE_MAX: usize = 128;

pub struct PetLayer {
    pub layer: Retained<CALayer>,
    /// Where the zone starts in the parent layer, and points per art cell.
    origin: CGPoint,
    cell: f64,
    cache: HashMap<ImageKey, CFRetained<CGImage>>,
    last: Option<(ImageKey, i32)>,
    /// A vertical zone (side Dock) this many points high: positions run down from its top, the
    /// frame's top along y (as on the Windows vertical taskbar).
    vertical: Option<f64>,
}

/// `CLAWDY_FRAMES=1`: each frame shown is written to stderr with its time (µs), to check the
/// frame times against the atlas.
fn frame_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CLAWDY_FRAMES").is_some())
}

impl PetLayer {
    /// A pet in a zone whose bottom left corner is at `origin` (parent layer points), shown at
    /// `cell` points per art cell.
    pub fn new(cell: f64, origin: CGPoint) -> PetLayer {
        let layer = CALayer::new();
        unsafe {
            layer.setMagnificationFilter(kCAFilterNearest);
            layer.setMinificationFilter(kCAFilterNearest);
        }
        PetLayer {
            layer,
            origin,
            cell,
            cache: HashMap::new(),
            last: None,
            vertical: None,
        }
    }

    /// Positions along a vertical zone `zone_h` points high (side Dock), or along x (None).
    pub fn set_vertical(&mut self, zone_h: Option<f64>) {
        self.vertical = zone_h;
        self.last = None;
    }

    /// Shows the player's frame at its position when either changed; returns true when it did.
    pub fn render(&mut self, atlas: &Atlas, p: &Player) -> bool {
        // The second pet of the vertical scenes (`p.guest`) has its own layer (`GuestLayer`).
        let shadow = p.guest.filter(|_| p.shadow).map(|g| (g.clip, g.frame));
        let key = (p.clip, p.frame, p.mirrored(), shadow);
        let pos = p.draw_pos(atlas);
        if self.last == Some((key, pos)) {
            return false;
        }
        let new_image = self.last.is_none_or(|(k, _)| k != key);
        self.last = Some((key, pos));
        if new_image && frame_log() {
            let us = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_micros());
            eprintln!("clawdy frame {us} {} {}", p.clip, p.frame);
        }

        let clip = atlas.clip(p.clip);
        // where the pet's own frame sits inside a wide clip (as `Atlas::draw` mirrors it)
        let anchor = if key.2 {
            clip.w - atlas.fw as usize - clip.anchor
        } else {
            clip.anchor
        } as i32;
        if new_image && !self.cache.contains_key(&key) {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            let mut buf = vec![0u32; clip.w * clip.h];
            atlas.draw(&mut buf, clip.w, p.clip, p.frame, anchor, 0, 1, key.2);
            // under the second pet's feet, as on Windows
            clawdy_core::anim::contact_shadow(&mut buf, clip.w as i32, atlas, p, anchor, 1);
            if let Some(img) = image(&buf, clip.w, clip.h) {
                self.cache.insert(key, img);
            }
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true); // no implicit fade or slide between frames
        if new_image && let Some(img) = self.cache.get(&key) {
            let contents: &AnyObject = unsafe { &*(&**img as *const CGImage).cast() };
            unsafe { self.layer.setContents(Some(contents)) };
        }
        let c = self.cell;
        let origin = match self.vertical {
            // the frame's top `pos` cells down from the zone's top
            Some(zone_h) => CGPoint::new(
                self.origin.x - anchor as f64 * c,
                self.origin.y + zone_h - (pos + clip.h as i32) as f64 * c,
            ),
            None => CGPoint::new(
                self.origin.x + (pos - anchor) as f64 * c,
                self.origin.y + (atlas.fh - clip.h as i32) as f64 * c,
            ),
        };
        self.layer.setFrame(CGRect::new(
            origin,
            CGSize::new(clip.w as f64 * c, clip.h as f64 * c),
        ));
        CATransaction::commit();
        true
    }

    /// Whether the frame shown now has a drawn pixel at `(x, y)` (the parent layer's points):
    /// clicks count only there, as on Windows (a layered window lets clicks
    /// through its clear pixels).
    pub fn drawn_at(&self, atlas: &Atlas, x: f64, y: f64) -> bool {
        let Some(((clip_name, frame, mirror, _), _)) = self.last else {
            return false;
        };
        let f = self.layer.frame();
        let (col, row) = (
            ((x - f.origin.x) / self.cell).floor(),
            ((f.origin.y + f.size.height - y) / self.cell).floor(),
        );
        let clip = atlas.clip(clip_name);
        if col < 0.0 || row < 0.0 || col >= clip.w as f64 || row >= clip.h as f64 {
            return false;
        }
        let anchor = if mirror {
            clip.w - atlas.fw as usize - clip.anchor
        } else {
            clip.anchor
        } as i32;
        let mut buf = vec![0u32; clip.w * clip.h];
        atlas.draw(&mut buf, clip.w, clip_name, frame, anchor, 0, 1, mirror);
        buf[row as usize * clip.w + col as usize] >> 24 != 0
    }

    /// Forget the frame images (the atlas changed: theme, light bar, size).
    pub fn invalidate(&mut self) {
        self.cache.clear();
        self.last = None;
    }
}

/// Premultiplied 0xAARRGGBB words → a CGImage (little-endian BGRA in memory).
fn image(buf: &[u32], w: usize, h: usize) -> Option<CFRetained<CGImage>> {
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len() * 4) };
    let data = CFData::from_bytes(bytes);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    // sRGB like on Windows: device RGB showed every colour paler (#D87850 → #D6906B, measured)
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let info = CGBitmapInfo(
        CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
    );
    unsafe {
        CGImage::new(
            w,
            h,
            8,
            32,
            w * 4,
            Some(&space),
            info,
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

/// The second pet of a side Dock's scenes (`core::scenes`): it comes out of the Dock's icons, so
/// it lives in its own panel over them. Positions run down from the zone's top like the pet's;
/// rows at or past `cut` are not drawn (still behind an icon).
pub struct GuestLayer {
    pub layer: Retained<CALayer>,
    /// The pet's left edge and the zone's top, in the guest panel's points.
    x: f64,
    zone_top: f64,
    cell: f64,
    last: Option<(Guest, bool)>,
    /// Frame images by clip, frame, mirrored and the rows kept above the icon's cut line (a
    /// scene replays the same few frames).
    cache: HashMap<GuestKey, CFRetained<CGImage>>,
}

type GuestKey = (&'static str, usize, bool, Option<i32>);

impl GuestLayer {
    pub fn new(cell: f64, x: f64, zone_top: f64) -> GuestLayer {
        let layer = CALayer::new();
        unsafe {
            layer.setMagnificationFilter(kCAFilterNearest);
            layer.setMinificationFilter(kCAFilterNearest);
        }
        GuestLayer {
            layer,
            x,
            zone_top,
            cell,
            last: None,
            cache: HashMap::new(),
        }
    }

    /// The zone moved (the Dock got longer or shorter): its top in the guest panel's points.
    pub fn set_zone_top(&mut self, zone_top: f64) {
        if (zone_top - self.zone_top).abs() >= 0.5 {
            self.zone_top = zone_top;
            self.last = None; // place it again at the next frame
        }
    }

    /// Draws the guest when it changed; returns whether one is shown.
    pub fn render(&mut self, atlas: &Atlas, guest: Option<Guest>, mirror: bool) -> bool {
        let Some(g) = guest else {
            self.last = None;
            return false;
        };
        if self.last == Some((g, mirror)) {
            return true;
        }
        self.last = Some((g, mirror));
        let clip = atlas.clip(g.clip);
        let anchor = if mirror {
            clip.w - atlas.fw as usize - clip.anchor
        } else {
            clip.anchor
        } as i32;
        // behind the icon: nothing at or past the cut line
        let rows = g.cut.map(|cut| (cut - g.pos).clamp(0, clip.h as i32));
        let key = (g.clip, g.frame, mirror, rows);
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            let mut buf = vec![0u32; clip.w * clip.h];
            atlas.draw(&mut buf, clip.w, g.clip, g.frame, anchor, 0, 1, mirror);
            if let Some(rows) = rows {
                buf[rows as usize * clip.w..].fill(0);
            }
            let Some(img) = image(&buf, clip.w, clip.h) else {
                return true;
            };
            self.cache.insert(key, img);
        }
        let Some(img) = self.cache.get(&key) else {
            return true;
        };
        let c = self.cell;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let contents: &AnyObject = unsafe { &*(&**img as *const CGImage).cast() };
        unsafe { self.layer.setContents(Some(contents)) };
        self.layer.setFrame(CGRect::new(
            CGPoint::new(
                self.x - anchor as f64 * c,
                self.zone_top - (g.pos + clip.h as i32) as f64 * c,
            ),
            CGSize::new(clip.w as f64 * c, clip.h as f64 * c),
        ));
        CATransaction::commit();
        true
    }
}

/// New Year snow (PROTOCOL §5.5), moved by the app every 60 ms like on Windows. Not a
/// `CAEmitterLayer`: in a click-through panel macOS advances its particles only when something
/// near them is redrawn (measured, macOS 27: snow showed only around the walking pet), and in a
/// status item never. A few sublayers moved in one transaction cost next to nothing.
///
/// A flake's layer is never smaller than a point: a dark bar's flake is one device pixel (half a
/// point), and macOS left such layers unredrawn where they moved, so over a full-screen app's
/// black bar the snow showed only around the pet (the user's screenshot, macOS 27). Its pixel is
/// then the top left of a point-sized layer, the rest clear.
pub struct StepSnow {
    parent: Retained<CALayer>,
    /// x, y (points from the area's top), speed (cells a second), the flake
    flakes: Vec<(f64, f64, f64, Retained<CALayer>)>,
    w: f64,
    h: f64,
    cell: f64,
    scale: f64,
    light: bool,
    at: u64,
    seed: u32,
    /// The point-sized images of the one-pixel flakes, by colour.
    dots: Vec<(u32, CFRetained<CGImage>)>,
}

impl Drop for StepSnow {
    fn drop(&mut self) {
        for (_, _, _, l) in &self.flakes {
            l.removeFromSuperlayer();
        }
    }
}

impl StepSnow {
    /// Takes the snow away together with the layer it was made in (a status item's snow has a
    /// layer of its own).
    pub fn remove_with_parent(self) {
        self.parent.removeFromSuperlayer();
    }

    /// Snow over `w` × `h` points of `parent` (bottom-left origin), behind what is added after.
    pub fn new(parent: &CALayer, w: f64, h: f64, cell: f64, scale: f64, light: bool) -> StepSnow {
        let mut s = StepSnow {
            parent: parent.retain(),
            flakes: Vec::new(),
            w,
            h,
            cell,
            scale,
            light,
            at: 0,
            dots: Vec::new(),
            // a different pattern each time (as on Windows, seeded from the clock)
            seed: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0x9E37_79B9, |d| d.subsec_nanos() | 1),
        };
        s.fill();
        s.recolor(light);
        s.place();
        s
    }

    /// As many flakes as on Windows for this width: one per 45 pixels, at least 4.
    fn fill(&mut self) {
        let want = ((self.w * self.scale / 45.0) as usize).clamp(4, 200);
        while self.flakes.len() > want {
            if let Some((_, _, _, l)) = self.flakes.pop() {
                l.removeFromSuperlayer();
            }
        }
        let added = self.flakes.len();
        while self.flakes.len() < want {
            let l = CALayer::new();
            l.setAnchorPoint(CGPoint::new(0.0, 0.0));
            self.parent.insertSublayer_atIndex(&l, 0); // behind the pet
            let (x, y, v) = (
                self.rnd() * self.w,
                self.rnd() * self.h,
                3.0 + self.rnd() * 4.0,
            );
            self.flakes.push((x, y, v, l));
        }
        if self.flakes.len() > added {
            self.recolor(self.light);
        }
    }

    /// The area moved and resized (the free space, the Dock's zone): the flakes stay where they
    /// are on the screen, as on Windows. `dx`: how far the area's left edge moved left (the
    /// flakes' x grows by it); `dy`: how far its top edge moved up (their y from the top grows).
    pub fn moved(&mut self, dx: f64, dy: f64, w: f64, h: f64) {
        self.w = w;
        self.h = h;
        self.fill();
        for i in 0..self.flakes.len() {
            let (r1, r2) = (self.rnd(), self.rnd());
            let f = &mut self.flakes[i];
            f.0 += dx;
            f.1 += dy;
            if f.0 < 0.0 || f.0 >= w {
                f.0 = r1 * w;
            }
            if f.1 < 0.0 || f.1 >= h {
                f.1 = r2 * h;
            }
        }
        self.place();
    }

    /// White flakes on a dark bar, blue-grey 2×2 on a light one.
    pub fn recolor(&mut self, light: bool) {
        self.light = light;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for i in 0..self.flakes.len() {
            self.paint(i);
        }
        CATransaction::commit();
    }

    /// One flake's colour and size (inside a transaction).
    fn paint(&mut self, i: usize) {
        let (colors, size): (&[u32], f64) = if self.light {
            (&[0x6F87A8, 0x4F6A8F], 2.0)
        } else {
            (&[0xF2F2F2], 1.0)
        };
        // as on Windows: the faster flakes are the nearer, darker ones
        let c = colors[usize::from(self.flakes[i].2 >= 5.0) % colors.len()];
        let (vis, b) = (size * self.cell, self.box_size());
        let l = self.flakes[i].3.clone();
        l.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(b, b)));
        if b > vis {
            let img = self.dot(
                c,
                (vis * self.scale).round() as usize,
                (b * self.scale).round() as usize,
            );
            l.setBackgroundColor(None);
            if let Some(img) = img {
                let contents: &AnyObject = unsafe { &*(&*img as *const CGImage).cast() };
                unsafe { l.setContents(Some(contents)) };
            }
            return;
        }
        let f = |b: u32| ((c >> b) & 0xFF) as f64 / 255.0;
        let color =
            objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0);
        unsafe { l.setContents(None) };
        l.setBackgroundColor(Some(&color.CGColor()));
    }

    /// A flake layer's side (points): its visible size, at least a point.
    fn box_size(&self) -> f64 {
        let size = if self.light { 2.0 } else { 1.0 };
        (size * self.cell).max(1.0)
    }

    /// A `side` px clear square with a `px` px flake of colour `c` in its top left (cached).
    fn dot(&mut self, c: u32, px: usize, side: usize) -> Option<CFRetained<CGImage>> {
        if let Some((_, img)) = self.dots.iter().find(|(k, _)| *k == c) {
            return Some(img.clone());
        }
        let side = side.max(1);
        let mut buf = vec![0u32; side * side];
        for y in 0..px.min(side) {
            for x in 0..px.min(side) {
                buf[y * side + x] = 0xFF00_0000 | c;
            }
        }
        let img = image(&buf, side, side)?;
        self.dots.push((c, img.clone()));
        Some(img)
    }

    fn rnd(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed % 10_000) as f64 / 10_000.0
    }

    fn place(&self) {
        let size = self.box_size();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for (x, y, _, l) in &self.flakes {
            // y counts down from the top; on the device pixel grid, as on Windows (a flake
            // moves a pixel at a time, half a cell at 2 px per cell)
            let snap = |v: f64| (v * self.scale).floor() / self.scale;
            let px = snap(*x);
            let py = self.h - snap(*y) - size;
            l.setPosition(CGPoint::new(px, py));
        }
        CATransaction::commit();
    }

    /// Moves the flakes; returns ms until the next step.
    pub fn step(&mut self, now: u64) -> u64 {
        if now < self.at {
            self.at = now;
        }
        if self.at != 0 && now < self.at + 60 {
            return self.at + 60 - now;
        }
        // after a pause (the pet unseen: no ticks) the snow goes on from where it stopped; a whole
        // pause in one step would send every flake past the bottom and back to the top at once
        let dt = if self.at == 0 {
            0.0
        } else {
            ((now - self.at) as f64 / 1000.0).min(0.12)
        };
        self.at = now;
        let (w, h, cell) = (self.w, self.h, self.cell);
        let pixel = 1.0 / self.scale;
        let mut respawned = Vec::new();
        for i in 0..self.flakes.len() {
            let (r1, r2, r3) = (self.rnd(), self.rnd(), self.rnd());
            let f = &mut self.flakes[i];
            f.1 += f.2 * dt * cell;
            if r1 < 0.04 {
                // a sideways drift of one device pixel, as on Windows
                f.0 = (f.0 + if r2 < 0.5 { -pixel } else { pixel }).clamp(0.0, (w - cell).max(0.0));
            }
            if f.1 >= h - pixel {
                *f = (r2 * w, 0.0, 3.0 + r3 * 4.0, f.3.clone());
                respawned.push(i);
            }
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if self.light {
            // a new speed may change a flake's shade
            for i in respawned {
                self.paint(i);
            }
        }
        CATransaction::commit();
        self.place();
        60
    }

    /// The same flakes as `other` (same area size): the snow of the pet's copy in a full-screen
    /// app's slid-down menu bar is the desktop's own snow, so going between them shows one snow
    /// going on, not another one in its place (the user saw "a mass replaced by another").
    pub fn copy_from(&mut self, other: &StepSnow) {
        if (self.w - other.w).abs() > 0.5 || (self.h - other.h).abs() > 0.5 {
            self.w = other.w;
            self.h = other.h;
        }
        let want = other.flakes.len();
        while self.flakes.len() > want {
            if let Some((_, _, _, l)) = self.flakes.pop() {
                l.removeFromSuperlayer();
            }
        }
        let mut repaint = Vec::new();
        while self.flakes.len() < want {
            let l = CALayer::new();
            l.setAnchorPoint(CGPoint::new(0.0, 0.0));
            self.parent.insertSublayer_atIndex(&l, 0); // behind the pet
            self.flakes.push((0.0, 0.0, 3.0, l));
            repaint.push(self.flakes.len() - 1);
        }
        for (i, (x, y, v, _)) in other.flakes.iter().enumerate() {
            let f = &mut self.flakes[i];
            if (f.2 >= 5.0) != (*v >= 5.0) {
                repaint.push(i);
            }
            (f.0, f.1, f.2) = (*x, *y, *v);
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for i in repaint {
            self.paint(i);
        }
        CATransaction::commit();
        self.place();
    }
}
