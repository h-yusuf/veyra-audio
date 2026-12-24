//! App delegate, the menu bar item and its popover, display timer, sleep/wake.

use super::{equalizer, popover};
use crate::app;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSPopover, NSPopoverBehavior, NSPopoverDelegate, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSViewController, NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRectEdge, NSSize, NSString, NSTimer};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

pub struct Ivars {
    pub demo: Option<std::path::PathBuf>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAAppDelegate"]
    #[ivars = Ivars]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            setup(self);
            if let Some(dir) = self.ivars().demo.clone() {
                super::settings::screenshots(self.mtm(), &dir);
                return;
            }
            let first = app::get(|a| !a.cfg.onboarded);
            if first {
                super::settings::onboarding(self.mtm());
            } else if app::get(|a| a.cfg.enabled) {
                app::set_enabled(true);
            }
            if std::env::args().any(|a| a == "--open-window") {
                equalizer::open(self.mtm(), equalizer::Tab::Equalizer);
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            equalizer::open(self.mtm(), equalizer::Tab::Equalizer);
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            // Fade out and tear the route down before the process exits.
            app::shutdown();
            NSApplicationTerminateReply::TerminateNow
        }
    }

    unsafe impl NSPopoverDelegate for AppDelegate {
        #[unsafe(method(popoverWillShow:))]
        fn will_show(&self, _n: &NSNotification) {
            super::refresh();
            start_display();
        }

        #[unsafe(method(popoverDidClose:))]
        fn did_close(&self, _n: &NSNotification) {
            stop_display_if_hidden();
        }
    }

    impl AppDelegate {
        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, _sender: &AnyObject) {
            let mtm = self.mtm();
            let right = NSApplication::sharedApplication(mtm).currentEvent().is_some_and(|e| {
                e.r#type() == objc2_app_kit::NSEventType::RightMouseUp || e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Control)
            });
            if right { context_menu(mtm) } else { toggle_popover() }
        }
    }
);

impl AppDelegate {
    pub fn new(mtm: MainThreadMarker, demo: Option<std::path::PathBuf>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { demo });
        unsafe { msg_send![super(this), init] }
    }
}

struct Bar {
    item: Retained<NSStatusItem>,
    popover: Retained<NSPopover>,
    timer: Option<Retained<NSTimer>>,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
    static FRAME: Cell<u64> = const { Cell::new(0) };
}

fn setup(delegate: &AppDelegate) {
    let mtm = delegate.mtm();
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    item.setAutosaveName(Some(&NSString::from_str("veyra.audio")));
    if let Some(b) = item.button(mtm) {
        unsafe {
            b.setTarget(Some(delegate));
            b.setAction(Some(sel!(statusClicked:)));
            b.sendActionOn(objc2_app_kit::NSEventMask::LeftMouseUp | objc2_app_kit::NSEventMask::RightMouseUp);
        }
        b.setToolTip(Some(&NSString::from_str("Veyra Audio")));
    }
    let popover = NSPopover::new(mtm);
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setAnimates(true);
    // Graphite design is dark by intent.
    popover.setAppearance(objc2_app_kit::NSAppearance::appearanceNamed(unsafe { objc2_app_kit::NSAppearanceNameDarkAqua }).as_deref());
    popover.setDelegate(Some(ProtocolObject::from_ref(delegate)));
    let vc = NSViewController::new(mtm);
    BAR.with(|b| *b.borrow_mut() = Some(Bar { item, popover: popover.clone(), timer: None }));
    let root = popover::build(mtm);
    popover.setContentSize(root.frame().size);
    vc.setView(&root);
    popover.setContentViewController(Some(&vc));
    observe_sleep();
    super::refresh();
}

fn observe_sleep() {
    let nc = NSWorkspace::sharedWorkspace().notificationCenter();
    let sleep = RcBlock::new(|_n: NonNull<NSNotification>| {
        app::will_sleep();
        super::refresh();
    });
    let wake = RcBlock::new(|_n: NonNull<NSNotification>| app::did_wake());
    unsafe {
        let _ = nc.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceWillSleepNotification), None, None, &sleep);
        let _ = nc.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceDidWakeNotification), None, None, &wake);
    }
}

/// AppKit calls the popover delegate synchronously from show/close, and the
/// delegate touches `BAR`: never hold the borrow across those calls.
fn parts() -> Option<(Retained<NSStatusItem>, Retained<NSPopover>)> {
    BAR.with(|b| b.borrow().as_ref().map(|b| (b.item.clone(), b.popover.clone())))
}

pub fn toggle_popover() {
    let Some((item, popover)) = parts() else { return };
    if popover.isShown() {
        unsafe { popover.performClose(None) };
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    if let Some(btn) = item.button(mtm) {
        NSApplication::sharedApplication(mtm).activate();
        popover.showRelativeToRect_ofView_preferredEdge(btn.bounds(), &btn, NSRectEdge::MinY);
    }
}

pub fn close_popover() {
    if let Some((_, popover)) = parts() {
        if popover.isShown() {
            unsafe { popover.performClose(None) };
        }
    }
}

/// Right-click on the menu bar icon.
fn context_menu(mtm: MainThreadMarker) {
    let Some((item, _)) = parts() else { return };
    let Some(btn) = item.button(mtm) else { return };
    let menu = objc2_app_kit::NSMenu::new(mtm);
    let h = super::handler(mtm);
    for (title, tag) in [("Equalizer & Effects…", super::T_ADVANCED), ("Settings…", super::T_SETTINGS), ("Quit Veyra Audio", super::T_QUIT)] {
        let key = if tag == super::T_QUIT { "q" } else { "" };
        let it = unsafe { objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(objc2_app_kit::NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(sel!(menu:)), &NSString::from_str(key)) };
        unsafe { it.setTarget(Some(&h)) };
        it.setTag(tag);
        if tag == super::T_QUIT {
            menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
        }
        menu.addItem(&it);
    }
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, btn.bounds().size.height + 4.0), Some(&btn));
}

/// Sections open/close: the popover follows the content height.
pub fn resize_popover(size: NSSize) {
    if let Some((_, p)) = parts() {
        p.setContentSize(size);
    }
}

pub fn popover_shown() -> bool {
    parts().is_some_and(|(_, p)| p.isShown())
}

/// 30 fps display timer: exists only while the popover or EQ window is visible.
pub fn start_display() {
    let running = BAR.with(|b| b.borrow().as_ref().is_some_and(|b| b.timer.is_some()));
    if running {
        return;
    }
    app::get(|a| a.engine.shared.meters.viz.store(true, std::sync::atomic::Ordering::Relaxed));
    let block = RcBlock::new(|_t: NonNull<NSTimer>| {
        let f = FRAME.with(|f| {
            f.set(f.get() + 1);
            f.get()
        });
        app::get(|a| super::graph::update_live(&a.engine.shared, a.sample_rate(), a.engine.is_running()));
        if popover_shown() {
            popover::tick(f);
        }
        equalizer::tick();
    });
    let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 30.0, true, &block) };
    t.setTolerance(0.01);
    BAR.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.timer = Some(t);
        }
    });
}

pub fn stop_display_if_hidden() {
    if popover_shown() || equalizer::visible() {
        return;
    }
    let t = BAR.with(|b| b.borrow_mut().as_mut().and_then(|b| b.timer.take()));
    if let Some(t) = t {
        t.invalidate();
    }
    if app::ready() {
        app::get(|a| a.engine.shared.meters.viz.store(false, std::sync::atomic::Ordering::Relaxed));
    }
}

pub fn refresh_icon(mtm: MainThreadMarker) {
    let running = app::get(|a| a.engine.is_running());
    let enabled = app::get(|a| a.cfg.enabled);
    {
        let Some((item, _)) = parts() else { return };
        let Some(btn) = item.button(mtm) else { return };
        if btn.image().is_none() {
            if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str("slider.vertical.3"), Some(&NSString::from_str("Veyra Audio"))) {
                img.setTemplate(true);
                btn.setImage(Some(&img));
            }
        }
        // Full contrast only while really processing.
        btn.setAppearsDisabled(!running);
        let tip = if running { "Veyra Audio: processing" } else if enabled { "Veyra Audio: not processing" } else { "Veyra Audio: off" };
        btn.setToolTip(Some(&NSString::from_str(tip)));
    }
}
