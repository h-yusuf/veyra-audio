//! Veyra graphite theme and the custom controls the popover is built from.
//!
//! Tokens: background #101516 (translucent graphite), surface #202627,
//! accent #43E8BC, primary text #F4F5F5, secondary #969FA3. Spacing 4/8/12/16,
//! card radius 16, motion 150-200 ms.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSBezierPath, NSColor, NSEvent, NSFont, NSFontAttributeName, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName,
    NSImage, NSImageSymbolConfiguration, NSMenu, NSMenuItem, NSStringDrawing, NSView,
};
use objc2_foundation::{NSArray, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString, NSTimer};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

fn hex(rgb: u32, a: f64) -> Retained<NSColor> {
    let c = |s: u32| ((rgb >> s) & 0xff) as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), a)
}
pub fn background() -> Retained<NSColor> {
    hex(0x101516, 0.86)
}
pub fn surface() -> Retained<NSColor> {
    hex(0x202627, 0.92)
}
pub fn raised() -> Retained<NSColor> {
    hex(0x2A3234, 1.0)
}
pub fn accent() -> Retained<NSColor> {
    hex(0x43E8BC, 1.0)
}
pub fn accent_a(a: f64) -> Retained<NSColor> {
    hex(0x43E8BC, a)
}
pub fn text() -> Retained<NSColor> {
    hex(0xF4F5F5, 1.0)
}
pub fn secondary() -> Retained<NSColor> {
    hex(0x969FA3, 1.0)
}
pub fn hairline() -> Retained<NSColor> {
    hex(0xFFFFFF, 0.08)
}

pub fn font(size: f64, semibold: bool) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(size, unsafe { if semibold { NSFontWeightSemibold } else { NSFontWeightRegular } })
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn attrs(f: &NSFont, c: &NSColor) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    let keys: [&NSAttributedStringKey; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let vals: [&AnyObject; 2] = [f.as_ref(), c.as_ref()];
    NSDictionary::from_slices(&keys, &vals)
}

pub fn text_size(s: &str, f: &NSFont) -> NSSize {
    unsafe { NSString::from_str(s).sizeWithAttributes(Some(&attrs(f, &NSColor::blackColor()))) }
}

/// Draw text; `align` 0 left, 1 centre, 2 right of `x`. `y` is the top.
pub fn draw_text(s: &str, x: f64, y: f64, f: &NSFont, c: &NSColor, align: u8) {
    let w = text_size(s, f).width;
    let x = match align {
        1 => x - w / 2.0,
        2 => x - w,
        _ => x,
    };
    unsafe { NSString::from_str(s).drawAtPoint_withAttributes(NSPoint::new(x, y), Some(&attrs(f, c))) };
}

pub fn round_rect(r: NSRect, radius: f64, fill: &NSColor, stroke: Option<&NSColor>) {
    let p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius);
    fill.setFill();
    p.fill();
    if let Some(s) = stroke {
        s.setStroke();
        p.setLineWidth(1.0);
        p.stroke();
    }
}

pub fn line(x0: f64, y0: f64, x1: f64, y1: f64, w: f64, c: &NSColor) {
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(NSPoint::new(x0, y0));
    p.lineToPoint(NSPoint::new(x1, y1));
    p.setLineWidth(w);
    c.setStroke();
    p.stroke();
}

/// SF Symbol tinted `color`, centred in `r`.
pub fn symbol(name: &str, r: NSRect, pt: f64, color: &NSColor) {
    let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None) else { return };
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(pt, unsafe { NSFontWeightRegular })
        .configurationByApplyingConfiguration(&NSImageSymbolConfiguration::configurationWithPaletteColors(&NSArray::from_slice(&[color])));
    let Some(img) = img.imageWithSymbolConfiguration(&cfg) else { return };
    let s = img.size();
    let dst = rect(r.origin.x + (r.size.width - s.width) / 2.0, r.origin.y + (r.size.height - s.height) / 2.0, s.width, s.height);
    unsafe { img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(dst, NSRect::ZERO, objc2_app_kit::NSCompositingOperation::SourceOver, 1.0, true, None) };
}

macro_rules! flipped_view {
    ($name:ident, $objc:literal, $state:ty) => {
        define_class!(
            #[unsafe(super(NSView))]
            #[thread_kind = MainThreadOnly]
            #[name = $objc]
            #[ivars = RefCell<$state>]
            pub struct $name;

            impl $name {
                #[unsafe(method(isFlipped))]
                fn is_flipped(&self) -> bool {
                    true
                }

                #[unsafe(method(acceptsFirstMouse:))]
                fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
                    true
                }

                #[unsafe(method(drawRect:))]
                fn draw_rect(&self, _r: NSRect) {
                    self.draw();
                }

                #[unsafe(method(mouseDown:))]
                fn mouse_down(&self, e: &NSEvent) {
                    self.down(e);
                }

                #[unsafe(method(mouseDragged:))]
                fn mouse_dragged(&self, e: &NSEvent) {
                    self.dragged(e);
                }

                #[unsafe(method(scrollWheel:))]
                fn scroll_wheel(&self, e: &NSEvent) {
                    self.scrolled(e);
                }
            }
        );

        impl $name {
            fn make(mtm: MainThreadMarker, frame: NSRect, st: $state) -> Retained<Self> {
                unsafe { msg_send![super(Self::alloc(mtm).set_ivars(RefCell::new(st))), initWithFrame: frame] }
            }
        }
    };
}

// ------------------------------------------------------------- Backdrop / Card

pub struct BoxState {
    color: fn() -> Retained<NSColor>,
    radius: f64,
    border: bool,
}

flipped_view!(Panel, "VAPanel", BoxState);

impl Panel {
    /// Rounded surface. `radius` 0 = full-bleed backdrop.
    pub fn new(mtm: MainThreadMarker, frame: NSRect, color: fn() -> Retained<NSColor>, radius: f64, border: bool) -> Retained<Panel> {
        Self::make(mtm, frame, BoxState { color, radius, border })
    }
    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        let r = if s.border { rect(0.5, 0.5, b.size.width - 1.0, b.size.height - 1.0) } else { b };
        let edge = hairline();
        round_rect(r, s.radius, &(s.color)(), if s.border { Some(&edge) } else { None });
    }
    fn down(&self, _e: &NSEvent) {}
    fn dragged(&self, _e: &NSEvent) {}
    fn scrolled(&self, _e: &NSEvent) {}
}

// ------------------------------------------------------------- Toggle

pub struct ToggleState {
    tag: isize,
    on: bool,
    pos: f64,
}

flipped_view!(Toggle, "VAToggle", ToggleState);

thread_local! {
    static ANIMS: RefCell<Vec<(Retained<Toggle>, f64, f64, std::time::Instant)>> = const { RefCell::new(Vec::new()) };
    static ANIM_TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
    static PICKED: Cell<Option<isize>> = const { Cell::new(None) };
}

const MOTION_S: f64 = 0.16;

fn animate(t: Retained<Toggle>, from: f64, to: f64) {
    ANIMS.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|(v, ..)| !std::ptr::eq(&**v, &*t));
        a.push((t, from, to, std::time::Instant::now()));
    });
    if ANIM_TIMER.with(|t| t.borrow().is_some()) {
        return;
    }
    let block = block2::RcBlock::new(|_t: NonNull<NSTimer>| {
        let done = ANIMS.with(|a| {
            let mut a = a.borrow_mut();
            a.retain(|(v, from, to, start)| {
                let k = (start.elapsed().as_secs_f64() / MOTION_S).min(1.0);
                let e = 1.0 - (1.0 - k).powi(3); // ease out
                v.ivars().borrow_mut().pos = from + (to - from) * e;
                v.setNeedsDisplay(true);
                k < 1.0
            });
            a.is_empty()
        });
        if done {
            if let Some(t) = ANIM_TIMER.with(|t| t.borrow_mut().take()) {
                t.invalidate();
            }
        }
    });
    let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
    ANIM_TIMER.with(|a| *a.borrow_mut() = Some(t));
}

impl Toggle {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, tag: isize, label: &str) -> Retained<Toggle> {
        let t = Self::make(mtm, frame, ToggleState { tag, on: false, pos: 0.0 });
        t.setAccessibilityElement(true);
        unsafe { t.setAccessibilityRole(Some(objc2_app_kit::NSAccessibilityCheckBoxRole)) };
        t.setAccessibilityLabel(Some(&NSString::from_str(label)));
        t.setToolTip(Some(&NSString::from_str(label)));
        t
    }

    pub fn set_on(&self, on: bool) {
        let changed = {
            let mut s = self.ivars().borrow_mut();
            let c = s.on != on;
            s.on = on;
            if c && self.window().is_none() {
                s.pos = on as u8 as f64;
            }
            c
        };
        if changed {
            if self.window().is_some() {
                let p = self.ivars().borrow().pos;
                animate(self.retain(), p, on as u8 as f64);
            } else {
                self.setNeedsDisplay(true);
            }
        }
    }

    fn retain(&self) -> Retained<Toggle> {
        objc2::Message::retain(self)
    }

    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        let h = b.size.height;
        let mix = |a: f64, b: f64| a + (b - a) * s.pos;
        // off #3A4244 -> accent
        let c = NSColor::colorWithSRGBRed_green_blue_alpha(mix(0x3A as f64, 0x43 as f64) / 255.0, mix(0x42 as f64, 0xE8 as f64) / 255.0, mix(0x44 as f64, 0xBC as f64) / 255.0, 1.0);
        round_rect(b, h / 2.0, &c, None);
        let k = h - 4.0;
        let x = 2.0 + (b.size.width - k - 4.0) * s.pos;
        NSColor::whiteColor().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(x, 2.0, k, k)).fill();
    }

    fn down(&self, _e: &NSEvent) {
        let (tag, on) = {
            let s = self.ivars().borrow();
            (s.tag, !s.on)
        };
        self.set_on(on);
        super::set_flag(tag, on);
    }
    fn dragged(&self, _e: &NSEvent) {}
    fn scrolled(&self, _e: &NSEvent) {}
}

// ------------------------------------------------------------- Dropdown

pub struct DropState {
    tag: isize,
    items: Vec<String>,
    selected: Option<usize>,
    title: String,
    icon: Option<&'static str>,
}

flipped_view!(Dropdown, "VADropdown", DropState);

impl Dropdown {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, tag: isize, icon: Option<&'static str>, label: &str) -> Retained<Dropdown> {
        let d = Self::make(mtm, frame, DropState { tag, items: vec![], selected: None, title: String::new(), icon });
        d.setAccessibilityElement(true);
        unsafe { d.setAccessibilityRole(Some(objc2_app_kit::NSAccessibilityPopUpButtonRole)) };
        d.setAccessibilityLabel(Some(&NSString::from_str(label)));
        d
    }

    /// `title`: what the closed control shows (may be an "Edited" state not in `items`).
    pub fn set(&self, items: Vec<String>, selected: Option<usize>, title: &str) {
        let changed = {
            let mut s = self.ivars().borrow_mut();
            let c = s.items != items || s.selected != selected || s.title != title;
            s.items = items;
            s.selected = selected;
            s.title = title.to_string();
            c
        };
        if changed {
            unsafe { self.setAccessibilityValue(Some(&NSString::from_str(title))) };
            self.setNeedsDisplay(true);
        }
    }

    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        round_rect(rect(0.5, 0.5, b.size.width - 1.0, b.size.height - 1.0), 10.0, &raised(), Some(&hairline()));
        let mut x = 12.0;
        if let Some(i) = s.icon {
            symbol(i, rect(10.0, 0.0, 22.0, b.size.height), 15.0, &text());
            x = 40.0;
        }
        let f = font(14.0, false);
        let ty = (b.size.height - text_size("Ag", &f).height) / 2.0;
        // Truncate to fit before the chevron.
        let avail = b.size.width - x - 34.0;
        let mut t = s.title.clone();
        if text_size(&t, &f).width > avail {
            let mut base: Vec<char> = s.title.chars().collect();
            while base.len() > 1 {
                base.pop();
                t = format!("{}…", base.iter().collect::<String>().trim_end());
                if text_size(&t, &f).width <= avail {
                    break;
                }
            }
        }
        draw_text(&t, x, ty, &f, &text(), 0);
        symbol("chevron.down", rect(b.size.width - 30.0, 0.0, 20.0, b.size.height), 11.0, &secondary());
    }

    fn down(&self, _e: &NSEvent) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let (tag, items, sel) = {
            let s = self.ivars().borrow();
            (s.tag, s.items.clone(), s.selected)
        };
        let menu = NSMenu::new(mtm);
        let h = super::handler(mtm);
        for (i, t) in items.iter().enumerate() {
            let it = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(t), Some(objc2::sel!(pick:)), &NSString::from_str("")) };
            unsafe { it.setTarget(Some(&h)) };
            it.setTag(i as isize);
            if Some(i) == sel {
                it.setState(1);
            }
            menu.addItem(&it);
        }
        PICKED.with(|p| p.set(None));
        let at = NSPoint::new(0.0, self.bounds().size.height + 4.0);
        menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(self));
        if let Some(i) = PICKED.with(|p| p.take()) {
            super::dropdown_picked(tag, i);
        }
    }
    fn dragged(&self, _e: &NSEvent) {}
    fn scrolled(&self, _e: &NSEvent) {}
}

/// Called by the handler's `pick:` while a dropdown menu is open.
pub fn picked(index: isize) {
    PICKED.with(|p| p.set(Some(index)));
}

// ------------------------------------------------------------- Segments

pub struct SegState {
    tag: isize,
    items: Vec<&'static str>,
    selected: usize,
}

flipped_view!(Segments, "VASegments", SegState);

impl Segments {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, tag: isize, items: Vec<&'static str>) -> Retained<Segments> {
        let s = Self::make(mtm, frame, SegState { tag, items, selected: 0 });
        s.setAccessibilityElement(true);
        unsafe { s.setAccessibilityRole(Some(objc2_app_kit::NSAccessibilityTabGroupRole)) };
        s
    }

    pub fn set(&self, i: usize) {
        if self.ivars().borrow().selected != i {
            self.ivars().borrow_mut().selected = i;
            self.setNeedsDisplay(true);
        }
    }

    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        let n = s.items.len().max(1) as f64;
        let w = b.size.width / n;
        for (i, t) in s.items.iter().enumerate() {
            let x = i as f64 * w;
            let on = i == s.selected;
            if on {
                round_rect(rect(x + 0.5, 0.5, w - 1.0, b.size.height - 1.0), 10.0, &accent_a(0.16), Some(&accent_a(0.32)));
            } else if i > 0 && i - 1 != s.selected {
                line(x, 9.0, x, b.size.height - 9.0, 1.0, &hairline());
            }
            let f = font(15.0, on);
            let ty = (b.size.height - text_size("Ag", &f).height) / 2.0;
            let c = if on { text() } else { secondary() };
            draw_text(t, x + w / 2.0, ty, &f, &c, 1);
        }
    }

    fn down(&self, e: &NSEvent) {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        let (tag, i) = {
            let s = self.ivars().borrow();
            let w = self.bounds().size.width / s.items.len().max(1) as f64;
            (s.tag, ((p.x / w).floor().max(0.0) as usize).min(s.items.len() - 1))
        };
        self.set(i);
        super::segment_changed(tag, i);
    }
    fn dragged(&self, _e: &NSEvent) {}
    fn scrolled(&self, _e: &NSEvent) {}
}

// ------------------------------------------------------------- Stat (scrubbable value)

pub struct StatState {
    tag: isize,
    label: &'static str,
    value: f64,
    text: String,
    min: f64,
    max: f64,
    reset: f64,
    drag: Option<(f64, f64)>,
}

flipped_view!(Stat, "VAStat", StatState);

impl Stat {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, tag: isize, label: &'static str, min: f64, max: f64, reset: f64) -> Retained<Stat> {
        let s = Self::make(mtm, frame, StatState { tag, label, value: reset, text: String::new(), min, max, reset, drag: None });
        s.setAccessibilityElement(true);
        unsafe { s.setAccessibilityRole(Some(objc2_app_kit::NSAccessibilitySliderRole)) };
        s.setAccessibilityLabel(Some(&NSString::from_str(label)));
        s.setToolTip(Some(&NSString::from_str(&format!("{label}: drag sideways or scroll to adjust, double-click to reset"))));
        s
    }

    pub fn set(&self, value: f64, text: &str) {
        let changed = {
            let mut s = self.ivars().borrow_mut();
            let c = s.value != value || s.text != text;
            s.value = value;
            s.text = text.to_string();
            c
        };
        if changed {
            unsafe { self.setAccessibilityValue(Some(&NSString::from_str(text))) };
            self.setNeedsDisplay(true);
        }
    }

    fn commit(&self, v: f64) {
        let (tag, v) = {
            let s = self.ivars().borrow();
            (s.tag, v.clamp(s.min, s.max))
        };
        super::set_value(tag, v);
    }

    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        let lf = font(14.0, false);
        let vf = font(15.0, true);
        let lw = text_size(s.label, &lf).width;
        let vw = text_size(&s.text, &vf).width;
        let x0 = (b.size.width - lw - 10.0 - vw) / 2.0;
        let ty = (b.size.height - text_size("Ag", &vf).height) / 2.0;
        draw_text(s.label, x0, ty + 1.0, &lf, &secondary(), 0);
        draw_text(&s.text, x0 + lw + 10.0, ty, &vf, &text(), 0);
    }

    fn down(&self, e: &NSEvent) {
        let (reset, value) = {
            let s = self.ivars().borrow();
            (s.reset, s.value)
        };
        if e.clickCount() == 2 {
            return self.commit(reset);
        }
        self.ivars().borrow_mut().drag = Some((e.locationInWindow().x, value));
    }

    fn dragged(&self, e: &NSEvent) {
        let next = {
            let s = self.ivars().borrow();
            let Some((x0, v0)) = s.drag else { return };
            let fine = if e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Option) { 0.2 } else { 1.0 };
            v0 + (e.locationInWindow().x - x0) / 200.0 * (s.max - s.min) * fine
        };
        self.commit(next);
    }

    fn scrolled(&self, e: &NSEvent) {
        let next = {
            let s = self.ivars().borrow();
            let k = if e.hasPreciseScrollingDeltas() { 0.004 } else { 0.03 };
            s.value + (e.scrollingDeltaY() - e.scrollingDeltaX()) * k * (s.max - s.min)
        };
        self.commit(next);
    }
}
