// AppKit objects never cross threads. No activation, key-window requests or mouse events.
use objc2::{rc::Retained, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreen, NSStatusWindowLevel,
    NSWindowCollectionBehavior as Behavior, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSNumber, NSObjectNSKeyValueCoding, NSPoint, NSRect, NSSize, NSString,
};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
use std::cell::OnceCell;

thread_local! { static HUD: OnceCell<Panel> = const { OnceCell::new() }; }
struct Panel {
    window: Retained<NSPanel>,
    view: Retained<WKWebView>,
}
const HTML: &str = concat!(
    "<!doctype html><style>",
    include_str!("../../design-system/tokens.css"),
    include_str!("../../design-system/styles.css"),
    "</style><script>",
    include_str!("../../design-system/components.js"),
    "</script>",
    include_str!("../../src/hud.html")
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    Listening,
    Transcribing,
    Done,
    Error,
    Hidden,
}

// Leave transparent space for the capsule's 5px lift and expanded glow.
const CAPSULE_SIZE: NSSize = NSSize::new(160., 96.);

fn new(mtm: MainThreadMarker) -> Panel {
    let frame = NSRect::new(NSPoint::new(0., 0.), CAPSULE_SIZE);
    let window = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        frame,
        NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    window.setFloatingPanel(true);
    window.setBecomesKeyOnlyIfNeeded(true);
    window.setHidesOnDeactivate(false);
    window.setIgnoresMouseEvents(true);
    window.setHasShadow(false);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setLevel(NSStatusWindowLevel + 1);
    window.setCollectionBehavior(
        Behavior::CanJoinAllSpaces
            | Behavior::FullScreenAuxiliary
            | Behavior::Stationary
            | Behavior::IgnoresCycle,
    );
    // Match Wry's transparent WebKit configuration. Only embedded UI is loaded.
    unsafe {
        window.setReleasedWhenClosed(false);
        let config = WKWebViewConfiguration::new(mtm);
        config.setValue_forKey(
            Some(&NSNumber::numberWithBool(false)),
            ns_string!("drawsBackground"),
        );
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
        view.setUnderPageBackgroundColor(Some(&NSColor::clearColor()));
        window.setContentView(Some(&view));
        view.loadHTMLString_baseURL(&NSString::from_str(HTML), None);
        Panel { window, view }
    }
}
pub fn prepare(mtm: MainThreadMarker) {
    HUD.with(|slot| {
        slot.get_or_init(|| new(mtm));
    });
}

fn screen(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    let p = NSEvent::mouseLocation();
    NSScreen::screens(mtm)
        .iter()
        .find(|s| {
            let f = s.frame();
            p.x >= f.origin.x
                && p.x < f.origin.x + f.size.width
                && p.y >= f.origin.y
                && p.y < f.origin.y + f.size.height
        })
        .or_else(|| NSScreen::mainScreen(mtm))
}
fn placement(screen: &NSScreen, encoche: bool) -> (NSRect, bool) {
    let frame = screen.frame();
    let top = screen.safeAreaInsets().top;
    if encoche && top > 0. {
        let left = screen.auxiliaryTopLeftArea().size.width;
        let right = screen.auxiliaryTopRightArea().size.width;
        let cutout = frame.size.width - left - right;
        // Extend below the camera, keeping the menu bar controls clear.
        // Match the status row and transparent shadow padding in hud.html.
        let row = 34.;
        let glow = 18.;
        let height = top + row + glow;
        if left > glow && right > glow && cutout > 0. {
            return (
                NSRect::new(
                    NSPoint::new(
                        frame.origin.x + left - glow,
                        frame.origin.y + frame.size.height - height,
                    ),
                    NSSize::new(cutout + 2. * glow, height),
                ),
                true,
            );
        }
    }
    let bottom = screen.visibleFrame().origin.y;
    (
        NSRect::new(
            NSPoint::new(
                (frame.origin.x + (frame.size.width - CAPSULE_SIZE.width) / 2.).round(),
                bottom,
            ),
            CAPSULE_SIZE,
        ),
        false,
    )
}
pub fn show(mtm: MainThreadMarker, stage: Stage, encoche: bool) {
    HUD.with(|slot| {
        let panel = slot.get_or_init(|| new(mtm));
        if stage == Stage::Hidden {
            panel.window.orderOut(None);
        } else if let Some(screen) = screen(mtm) {
            let (rect, notch) = placement(&screen, encoche);
            panel.window.setFrame_display(rect, false);
            let entering = !panel.window.isVisible();
            let script = NSString::from_str(&format!("render('{stage:?}',{notch},{entering})"));
            unsafe {
                panel
                    .view
                    .evaluateJavaScript_completionHandler(&script, None);
            }
            panel.window.orderFrontRegardless();
        }
        #[cfg(debug_assertions)]
        {
            let front = objc2_app_kit::NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .map(|app| app.processIdentifier());
            eprintln!(
                "HUD {stage:?} visible={} key={} front={front:?} frame={:?}",
                panel.window.isVisible(),
                panel.window.isKeyWindow(),
                panel.window.frame()
            );
        }
    })
}

pub fn level(rms: f32) {
    if !rms.is_finite() {
        return;
    }
    HUD.with(|slot| {
        if let Some(panel) = slot.get() {
            let script = NSString::from_str(&format!("level({rms:.6})"));
            unsafe {
                panel
                    .view
                    .evaluateJavaScript_completionHandler(&script, None);
            }
        }
    });
}
