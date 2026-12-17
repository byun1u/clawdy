//! The pet on screen: `clawdy-core` draws a frame into a small buffer at one pixel per art cell,
//! and a `CALayer` shows it magnified with the nearest filter, so the GPU scales it. Each frame
//! image is made once and cached; walking only moves the layer. Nothing is redrawn unless the
//! frame or the position changed (CLAUDE.md: redraw only on frame change).

use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_foundation::NSArray;
use objc2_quartz_core::{
    CAEmitterCell, CAEmitterLayer, CALayer, CATransaction, kCAEmitterLayerLine, kCAFilterNearest,
};

use clawdy_core::anim::{Atlas, Player};
use clawdy_core::scenes::Guest;

/// One frame image: clip, frame, mirrored.
type ImageKey = (&'static str, usize, bool);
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
        // The second pet of the vertical scenes (`p.guest`) gets its own window per place (step 9).
        let key = (p.clip, p.frame, p.mirrored());
        let pos = p.draw_pos(atlas);
        if self.last == Some((key, pos)) {
            return false;
        }
        let new_image = self.last.is_none_or(|(k, _)| k != key);
        self.last = Some((key, pos));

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

    /// Forget the frame images (the atlas changed: theme, light bar, size).
    #[allow(dead_code)]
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
    let space = CGColorSpace::new_device_rgb()?;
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
}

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
        let mut buf = vec![0u32; clip.w * clip.h];
        atlas.draw(&mut buf, clip.w, g.clip, g.frame, anchor, 0, 1, mirror);
        if let Some(cut) = g.cut {
            // behind the icon: nothing at or past the cut line
            let from = ((cut - g.pos).clamp(0, clip.h as i32) as usize) * clip.w;
            buf[from..].fill(0);
        }
        let Some(img) = image(&buf, clip.w, clip.h) else {
            return true;
        };
        let c = self.cell;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let contents: &AnyObject = unsafe { &*(&*img as *const CGImage).cast() };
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

/// New Year snow (PROTOCOL §5.5) over a zone `w` × `h` points, as on Windows: a flake is one art
/// cell (two on a light bar, in two blue-greys there, white on a dark one), falling 3–7 cells a
/// second, about one flake per 45 pixels of width in view. A `CAEmitterLayer`: the GPU moves the
/// flakes, so the app does not wake up for them.
pub fn snow(w: f64, h: f64, cell: f64, scale: f64, light: bool) -> Retained<CAEmitterLayer> {
    let emitter = CAEmitterLayer::new();
    emitter.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)));
    // inside the layer: an emitter outside its bounds draws nothing (measured, macOS 27)
    emitter.setEmitterPosition(CGPoint::new(w / 2.0, h - 0.5));
    emitter.setEmitterSize(CGSize::new(w, 0.0));
    emitter.setEmitterShape(unsafe { kCAEmitterLayerLine });
    let (colors, size): (&[u32], f64) = if light {
        (&[0x6F87A8, 0x4F6A8F], 2.0)
    } else {
        (&[0xF2F2F2], 1.0)
    };
    let speed = 5.0 * cell; // 3–7 cells a second
    // CLAWDY_SNOW_DEBUG=<n>: n times as dense, to see it on a screenshot
    let dense: f64 = std::env::var("CLAWDY_SNOW_DEBUG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    let in_view = (w * scale / 45.0).max(1.0) * dense;
    let cells: Vec<Retained<CAEmitterCell>> = colors
        .iter()
        .filter_map(|&c| {
            let px = [0xFF00_0000 | c];
            let img = image(&px, 1, 1)?;
            let cellr = CAEmitterCell::new();
            let contents: &AnyObject = unsafe { &*(&*img as *const CGImage).cast() };
            unsafe { cellr.setContents(Some(contents)) };
            cellr.setScale(size * cell); // the 1-pixel image, as large as `size` cells
            cellr.setVelocity(speed);
            cellr.setVelocityRange(2.0 * cell);
            cellr.setEmissionLongitude(-std::f64::consts::FRAC_PI_2); // straight down
            // enough lifetime for the slowest flake to cross; births keep `in_view` flakes falling
            let life = (h + cell) / (3.0 * cell);
            cellr.setLifetime(life as f32);
            cellr.setBirthRate((in_view * speed / h / colors.len() as f64) as f32);
            unsafe {
                cellr.setMagnificationFilter(kCAFilterNearest);
                cellr.setMinificationFilter(kCAFilterNearest);
            }
            Some(cellr)
        })
        .collect();
    emitter.setEmitterCells(Some(&NSArray::from_retained_slice(&cells)));
    emitter
}

/// Call after the snow layer is in its parent: under a flipped parent (the status item's
/// button) the flakes must start at the other edge and fall the other way to fall down.
pub fn orient_snow(emitter: &CAEmitterLayer) {
    if emitter.contentsAreFlipped() {
        let w = emitter.frame().size.width;
        emitter.setEmitterPosition(CGPoint::new(w / 2.0, 0.5));
        if let Some(cells) = emitter.emitterCells() {
            for c in cells.iter() {
                c.setEmissionLongitude(std::f64::consts::FRAC_PI_2);
            }
        }
    }
}

/// Snow moved by the app (the Windows way), for the status item: macOS draws a status item's
/// button apart from the app, and particles the render server animates (`snow`) never show
/// there. Flakes step every 60 ms (only while the New Year look is on, in this place).
pub struct StepSnow {
    flakes: Vec<(f64, f64, f64, Retained<CALayer>)>,
    w: f64,
    h: f64,
    cell: f64,
    at: u64,
    seed: u32,
}

impl StepSnow {
    /// `w` × `h` points in `parent` (bottom-left origin), flakes of `size` cells.
    pub fn new(parent: &CALayer, w: f64, h: f64, cell: f64, scale: f64, light: bool) -> StepSnow {
        let (colors, size): (&[u32], f64) = if light {
            (&[0x6F87A8, 0x4F6A8F], 2.0)
        } else {
            (&[0xF2F2F2], 1.0)
        };
        let count = ((w * scale / 45.0) as usize).clamp(2, 14);
        let mut s = StepSnow {
            flakes: Vec::new(),
            w,
            h,
            cell,
            at: 0,
            seed: 0x9E37_79B9,
        };
        for i in 0..count {
            let l = CALayer::new();
            let c = colors[i % colors.len()];
            let f = |b: u32| ((c >> b) & 0xFF) as f64 / 255.0;
            let color =
                objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0);
            l.setBackgroundColor(Some(&color.CGColor()));
            l.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(size * cell, size * cell),
            ));
            parent.addSublayer(&l);
            let (x, y, v) = (s.rnd() * w, s.rnd() * h, 3.0 + s.rnd() * 4.0);
            s.flakes.push((x, y, v, l));
        }
        s.place();
        s
    }

    fn rnd(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed % 10_000) as f64 / 10_000.0
    }

    fn place(&self) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for (x, y, _, l) in &self.flakes {
            // y counts down from the top; snapped to the art grid like the pet
            let px = (x / self.cell).floor() * self.cell;
            let py = self.h - ((y / self.cell).floor() + 1.0) * self.cell;
            l.setPosition(CGPoint::new(px + self.cell / 2.0, py + self.cell / 2.0));
        }
        CATransaction::commit();
    }

    /// Moves the flakes; returns ms until the next step.
    pub fn step(&mut self, now: u64) -> u64 {
        if self.at != 0 && now < self.at + 60 {
            return self.at + 60 - now;
        }
        let dt = if self.at == 0 {
            0.0
        } else {
            (now - self.at) as f64 / 1000.0
        };
        self.at = now;
        let (w, h, cell) = (self.w, self.h, self.cell);
        for i in 0..self.flakes.len() {
            let (r1, r2) = (self.rnd(), self.rnd());
            let f = &mut self.flakes[i];
            f.1 += f.2 * dt * cell;
            if r1 < 0.04 {
                f.0 = (f.0 + if r2 < 0.5 { -cell } else { cell }).clamp(0.0, w - cell);
            }
            if f.1 >= h {
                f.1 = 0.0;
                f.0 = r2 * w;
            }
        }
        self.place();
        60
    }
}
