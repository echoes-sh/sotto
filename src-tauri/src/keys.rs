use crate::runtime::Action;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_graphics::event::*;
use crossbeam_channel::Sender;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{Emitter, State};

// kVK codes paired with IOLLEvent's device-specific flags. The generic Command
// bit alone cannot distinguish the two keys when both are held.
const MODS: [(u16, u64, u64, &str); 9] = [
    (54, 16, 1 << 20, "Right ⌘"),
    (55, 8, 1 << 20, "Left ⌘"),
    (56, 2, 1 << 17, "Left ⇧"),
    (60, 4, 1 << 17, "Right ⇧"),
    (58, 32, 1 << 19, "Left ⌥"),
    (61, 64, 1 << 19, "Right ⌥"),
    (59, 1, 1 << 18, "Left ⌃"),
    (62, 8192, 1 << 18, "Right ⌃"),
    (63, 1 << 23, 1 << 23, "Fn"),
];
fn modifier(code: u16) -> bool {
    MODS.iter().any(|m| m.0 == code)
}
fn label(code: u16) -> String {
    if let Some(m) = MODS.iter().find(|m| m.0 == code) {
        return m.3.into();
    }
    const KEYS:&str="A S D F H G Z X C V § B Q W E R Y T 1 2 3 4 6 5 = 9 7 - 8 0 ] O U [ I P Return L J ' K ; \\ , / N M . Tab Space ` Delete";
    if let Some(k) = KEYS.split_whitespace().nth(code as usize) {
        return k.into();
    }
    match code {
        123 => "←",
        124 => "→",
        125 => "↓",
        126 => "↑",
        57 => "Caps Lock",
        _ => {
            let f = [
                122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
                80, 90,
            ];
            return f
                .iter()
                .position(|&n| n == code)
                .map(|i| format!("F{}", i + 1))
                .unwrap_or_else(|| format!("Key {code}"));
        }
    }
    .into()
}
pub fn describe(keys: &[u16]) -> String {
    keys.iter()
        .copied()
        .map(label)
        .collect::<Vec<_>>()
        .join(" + ")
}
#[derive(Default)]
struct Matcher {
    binding: Vec<u16>,
    mods: Vec<u16>,
    held: bool,
    toggle: bool,
    capture: Option<Instant>,
    candidate: Vec<u16>,
    suppressed: Option<u16>,
}
#[derive(Debug, PartialEq)]
enum Hit {
    Start,
    Stop,
    Cancel,
    Toggle,
    Captured(Vec<u16>),
    Aborted,
}

impl Matcher {
    fn update(&mut self, code: u16, down: bool, repeat: bool, active: bool) -> (Option<Hit>, bool) {
        if !down && self.suppressed == Some(code) {
            self.suppressed = None;
            if !self.held {
                return (None, true);
            }
        }
        if repeat {
            return (None, self.suppressed == Some(code));
        }
        let is_mod = modifier(code);
        if is_mod {
            self.mods.retain(|&c| c != code);
            if down {
                self.mods.push(code);
                self.mods.sort_unstable()
            }
        }
        if self.capture.is_some() {
            if down && code == 53 {
                self.suppressed = Some(code);
                self.capture = None;
                return (Some(Hit::Aborted), true);
            }
            if down {
                self.candidate = self.mods.clone();
                if is_mod {
                    return (None, false);
                }
                self.candidate.push(code);
                self.suppressed = Some(code);
            } else if !is_mod || self.candidate.is_empty() {
                return (None, false);
            }
            self.capture = None;
            return (
                Some(Hit::Captured(std::mem::take(&mut self.candidate))),
                !is_mod,
            );
        }
        if code == 53 && down && (active || self.held) {
            self.suppressed = Some(code);
            self.held = false;
            return (Some(Hit::Cancel), true);
        }
        if self.held {
            if down && !self.binding.contains(&code) {
                self.held = false;
                return (Some(Hit::Cancel), false);
            }
            if !down && self.binding.contains(&code) {
                self.held = false;
                return (
                    if !self.toggle {
                        Some(Hit::Stop)
                    } else if self.binding.iter().all(|&c| modifier(c)) {
                        Some(Hit::Toggle)
                    } else {
                        None
                    },
                    !is_mod,
                );
            }
            return (None, false);
        }
        if !down || self.binding.is_empty() {
            return (None, false);
        }
        if !self.binding.contains(&code) {
            return (None, false);
        }
        let mut chord = self.mods.clone();
        if !is_mod {
            chord.push(code)
        }
        if chord != self.binding {
            return (None, false);
        }
        self.held = true;
        if !is_mod {
            self.suppressed = Some(code)
        }
        (
            if !self.toggle {
                Some(Hit::Start)
            } else if is_mod {
                None
            } else {
                Some(Hit::Toggle)
            },
            !is_mod,
        )
    }
}
#[derive(Clone, Default)]
pub struct Keys {
    inner: Arc<Mutex<Matcher>>,
    pub ready: Arc<AtomicBool>,
    pub active: Arc<AtomicBool>,
}
extern "C" {
    fn CGEventTapIsEnabled(port: *const std::ffi::c_void) -> bool;
}
fn enabled(tap: &CGEventTap<'_>) -> bool {
    use core_foundation::base::TCFType;
    unsafe { CGEventTapIsEnabled(tap.mach_port().as_CFTypeRef()) }
}
fn reenable(tap: &CGEventTap<'_>) -> bool {
    tap.enable();
    enabled(tap)
}
fn disabled(kind: CGEventType) -> bool {
    matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    )
}
impl Keys {
    fn reset(&self, tx: &Sender<Action>) {
        let mut m = self.inner.lock().unwrap();
        if m.capture.is_some() {
            let _ = tx.send(Action::Binding(vec![]));
        }
        *m = Matcher {
            binding: std::mem::take(&mut m.binding),
            toggle: m.toggle,
            ..Default::default()
        };
        let _ = tx.send(Action::Interrupt);
    }
    fn observe_power(&self, tx: &Sender<Action>) -> Arc<AtomicBool> {
        use objc2_app_kit::{
            NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
        };
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let restart = Arc::new(AtomicBool::new(false));
        for name in unsafe {
            [
                NSWorkspaceWillSleepNotification,
                NSWorkspaceDidWakeNotification,
            ]
        } {
            let signal = restart.clone();
            let keys = self.clone();
            let events = tx.clone();
            let block = block2::RcBlock::new(
                move |_: std::ptr::NonNull<objc2_foundation::NSNotification>| {
                    keys.reset(&events);
                    signal.store(true, Ordering::Release);
                },
            );
            // The workspace retains the observer for the application's lifetime.
            let _observer = unsafe {
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
            };
        }
        restart
    }
    pub fn configure(&self, binding: Vec<u16>, toggle: bool) {
        let mut m = self.inner.lock().unwrap();
        m.binding = binding;
        m.toggle = toggle;
        m.held = false;
        m.capture = None;
    }
    pub fn cancel_recorder(&self) {
        self.inner.lock().unwrap().capture = None
    }
    pub fn launch(&self, app: tauri::AppHandle, tx: Sender<Action>) {
        let restart = self.observe_power(&tx);
        let keys = self.clone();
        thread::spawn(move || loop {
            let handler = keys.clone();
            let events = tx.clone();
            let tap = CGEventTap::new(
                CGEventTapLocation::Session,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                vec![
                    CGEventType::KeyDown,
                    CGEventType::KeyUp,
                    CGEventType::FlagsChanged,
                ],
                move |_, kind, event| {
                    if disabled(kind) {
                        handler.reset(&events);
                        CFRunLoop::get_current().stop();
                        return CallbackResult::Keep;
                    }
                    let mut m = handler.inner.lock().unwrap();
                    if event.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA)
                        == crate::paste::MARKER
                    {
                        return CallbackResult::Keep;
                    }
                    let code =
                        event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
                    let down = match kind {
                        CGEventType::FlagsChanged => {
                            let Some((_, side, mask, _)) = MODS.iter().find(|m| m.0 == code) else {
                                return CallbackResult::Keep;
                            };
                            let flags = event.get_flags().bits();
                            flags & side != 0
                                || (flags & mask != 0
                                    && !MODS.iter().any(|m| m.2 == *mask && flags & m.1 != 0)
                                    && !m.mods.contains(&code))
                        }
                        CGEventType::KeyDown => true,
                        _ => false,
                    };
                    let repeat =
                        event.get_integer_value_field(EventField::KEYBOARD_EVENT_AUTOREPEAT) != 0;
                    let (hit, consume) =
                        m.update(code, down, repeat, handler.active.load(Ordering::Acquire));
                    if let Some(hit) = hit {
                        let _ = events.send(match hit {
                            Hit::Start => Action::Start,
                            Hit::Stop => Action::Stop,
                            Hit::Cancel => Action::Cancel,
                            Hit::Toggle => Action::Toggle,
                            Hit::Captured(v) => Action::Binding(v),
                            Hit::Aborted => Action::Binding(vec![]),
                        });
                    }
                    if consume {
                        CallbackResult::Drop
                    } else {
                        CallbackResult::Keep
                    }
                },
            );
            if let Ok(tap) = tap {
                if let Ok(source) = tap.mach_port().create_runloop_source(0) {
                    let run = CFRunLoop::get_current();
                    run.add_source(&source, unsafe { kCFRunLoopCommonModes });
                    if !reenable(&tap) {
                        run.remove_source(&source, unsafe { kCFRunLoopCommonModes });
                        thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                    keys.ready.store(true, Ordering::Release);
                    let _ = app.emit("tap-ready", true);
                    loop {
                        let r = CFRunLoop::run_in_mode(
                            unsafe { core_foundation::runloop::kCFRunLoopDefaultMode },
                            Duration::from_secs(1),
                            false,
                        );
                        if restart.swap(false, Ordering::AcqRel) {
                            break;
                        }
                        if matches!(r, core_foundation::runloop::CFRunLoopRunResult::Stopped) {
                            if reenable(&tap) {
                                continue;
                            }
                            break;
                        }
                        if !enabled(&tap) {
                            keys.reset(&tx);
                            if reenable(&tap) {
                                continue;
                            }
                            break;
                        }
                        let mut m = keys.inner.lock().unwrap();
                        if m.capture
                            .is_some_and(|t| t.elapsed() > Duration::from_secs(12))
                        {
                            m.capture = None;
                            let _ = tx.send(Action::Binding(vec![]));
                        }
                    }
                    run.remove_source(&source, unsafe { kCFRunLoopCommonModes });
                }
            }
            let was_ready = keys.ready.swap(false, Ordering::AcqRel);
            let _ = app.emit("tap-ready", false);
            if !was_ready {
                thread::sleep(Duration::from_secs(2));
            }
        });
    }
}
#[tauri::command]
pub fn record_shortcut(keys: State<Keys>, enabled: bool) -> Result<(), String> {
    if enabled && !keys.ready.load(Ordering::Acquire) {
        return Err("Enable Accessibility for Sotto first".into());
    }
    if enabled && keys.active.load(Ordering::Acquire) {
        return Err("Stop dictation first".into());
    }
    let mut m = keys.inner.lock().unwrap();
    m.candidate.clear();
    m.capture = enabled.then(Instant::now);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_sleep_and_wake_request_fresh_taps() {
        use objc2_app_kit::{
            NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
        };
        let keys = Keys::default();
        keys.configure(vec![54], true);
        let (tx, rx) = crossbeam_channel::unbounded();
        let restart = keys.observe_power(&tx);
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // These synthetic notifications stay in this test process.
        for name in unsafe {
            [
                NSWorkspaceWillSleepNotification,
                NSWorkspaceDidWakeNotification,
            ]
        } {
            keys.inner.lock().unwrap().update(54, true, false, false);
            unsafe { center.postNotificationName_object(name, None) };
            assert!(restart.swap(false, Ordering::AcqRel));
            assert!(matches!(rx.try_recv(), Ok(Action::Interrupt)));
            assert!(!keys.inner.lock().unwrap().held);
        }
    }
    #[test]
    fn disabled_taps_reset_stale_modifiers() {
        for kind in [
            CGEventType::TapDisabledByTimeout,
            CGEventType::TapDisabledByUserInput,
        ] {
            assert!(disabled(kind));
            let (tx, rx) = crossbeam_channel::unbounded();
            let keys = Keys::default();
            keys.configure(vec![54], true);
            keys.inner.lock().unwrap().update(54, true, false, false);
            keys.reset(&tx);
            assert!(matches!(rx.try_recv(), Ok(Action::Interrupt)));
            let mut m = keys.inner.lock().unwrap();
            assert!(m.mods.is_empty() && !m.held);
            m.update(54, true, false, false);
            assert_eq!(m.update(54, false, false, false).0, Some(Hit::Toggle));
        }
    }
    #[test]
    #[ignore = "requires macOS input access"]
    fn native_tap_reenable() {
        use core_foundation::base::TCFType;
        extern "C" {
            fn CGEventTapEnable(port: *const std::ffi::c_void, enabled: bool);
        }
        let tap = CGEventTap::new(
            CGEventTapLocation::Session,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            vec![CGEventType::KeyDown],
            |_, _, _| CallbackResult::Keep,
        )
        .unwrap();
        unsafe { CGEventTapEnable(tap.mach_port().as_CFTypeRef(), false) };
        assert!(!enabled(&tap));
        assert!(reenable(&tap));
    }
    #[test]
    fn right_command_guard() {
        let mut m = Matcher {
            binding: vec![54],
            ..Default::default()
        };
        assert_eq!(m.update(55, true, false, false).0, None);
        m.update(55, false, false, false);
        assert_eq!(m.update(54, true, false, false).0, Some(Hit::Start));
        assert_eq!(m.update(8, true, false, true), (Some(Hit::Cancel), false));
        assert_eq!(m.update(54, false, false, false).0, None);
        m.update(54, true, false, false);
        assert_eq!(m.update(54, false, false, true).0, Some(Hit::Stop));
    }
    #[test]
    fn toggle_and_escape() {
        let mut m = Matcher {
            binding: vec![54],
            toggle: true,
            ..Default::default()
        };
        assert_eq!(m.update(54, true, false, false).0, None);
        assert_eq!(m.update(54, false, false, false).0, Some(Hit::Toggle));
        assert_eq!(m.update(53, true, false, true).0, Some(Hit::Cancel));
    }
    #[test]
    fn chord() {
        let mut m = Matcher {
            binding: vec![58, 49],
            ..Default::default()
        };
        m.update(58, true, false, false);
        assert_eq!(m.update(49, true, false, false), (Some(Hit::Start), true));
        assert_eq!(m.update(49, true, true, true), (None, true));
        assert_eq!(m.update(49, false, false, true), (Some(Hit::Stop), true));
    }
}
