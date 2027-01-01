use core_graphics::{
    event::{CGEvent, CGEventFlags, EventField},
    event_source::{CGEventSource, CGEventSourceStateID},
};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString, NSWorkspace};
use objc2_app_kit::{NSPasteboardItem, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSString};
use std::cell::RefCell;
use tauri::{AppHandle, Emitter};

pub const MARKER: i64 = 0x536F74746F;
pub fn front() -> Option<i32> {
    objc2::rc::autoreleasepool(|_| {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|app| app.processIdentifier())
            .filter(|&pid| pid > 0 && pid as u32 != std::process::id())
    })
}
pub fn copy(text: &str) -> Result<(), String> {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    if board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
        Ok(())
    } else {
        Err("Transcript saved, but clipboard access failed".into())
    }
}
fn command_v(pid: i32) -> Result<(), String> {
    let unavailable = || "Copied. Enable Accessibility to allow automatic paste.".to_string();
    if !crate::permissions::permissions().accessibility {
        return Err(unavailable());
    }
    let source = CGEventSource::new(CGEventSourceStateID::Private).map_err(|_| unavailable())?;
    let down = CGEvent::new_keyboard_event(source.clone(), 9, true).map_err(|_| unavailable())?;
    let up = CGEvent::new_keyboard_event(source, 9, false).map_err(|_| unavailable())?;
    for event in [down, up] {
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, MARKER);
        event.post_to_pid(pid);
    }
    Ok(())
}
fn output(text: &str, target: Option<i32>) -> Result<bool, String> {
    copy(text)?;
    if let Some(pid) = target.filter(|pid| front() == Some(*pid)) {
        command_v(pid)?;
        return Ok(true);
    }
    Ok(false)
}
// Copy each representation before taking ownership. Never restore over a
// newer copy made by the user or a different app.
type Items = Vec<Retained<NSPasteboardItem>>;
thread_local! {static PENDING:RefCell<Option<(isize,Items)>>=const{RefCell::new(None)};}
fn snapshot(board: &NSPasteboard) -> Result<Items, String> {
    let mut saved = Vec::new();
    if let Some(items) = board.pasteboardItems() {
        for item in items.iter() {
            let clone = NSPasteboardItem::new();
            for ty in item.types().iter() {
                let data = item
                    .dataForType(&ty)
                    .ok_or("Could not read the previous clipboard. Transcript saved to History.")?;
                if !clone.setData_forType(&data, &ty) {
                    return Err("Could not preserve clipboard. Transcript saved to History.".into());
                }
            }
            saved.push(clone);
        }
    }
    Ok(saved)
}
fn restore(board: &NSPasteboard, count: isize, items: Items) -> bool {
    if board.changeCount() != count {
        return true;
    }
    let objects: Vec<&ProtocolObject<dyn NSPasteboardWriting>> = items
        .iter()
        .map(|i| ProtocolObject::from_ref(&**i))
        .collect();
    board.clearContents();
    objects.is_empty() || board.writeObjects(&NSArray::from_slice(&objects))
}
fn deliver_main(
    app: &AppHandle,
    text: &str,
    target: Option<i32>,
    temporary: bool,
) -> Result<(), String> {
    if !temporary {
        if !output(text, target)? {
            let _ = app.emit("copied", ());
        }
        return Ok(());
    }
    let Some(pid) = target.filter(|pid| front() == Some(*pid)) else {
        return Ok(());
    };
    let board = NSPasteboard::generalPasteboard();
    let before = board.changeCount();
    let saved = PENDING
        .with(|p| p.borrow_mut().take())
        .filter(|(count, _)| *count == before)
        .map(|(_, items)| Ok(items))
        .unwrap_or_else(|| snapshot(&board))?;
    if before != board.changeCount() {
        return Err("Clipboard changed. Transcript saved to History.".into());
    }
    let result = output(text, Some(pid));
    let count = board.changeCount();
    PENDING.with(|p| p.replace(Some((count, saved))));
    let h = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(650));
        let notifier = h.clone();
        let _ = h.run_on_main_thread(move || {
            PENDING.with(|pending| {
                let mut slot = pending.borrow_mut();
                if slot
                    .as_ref()
                    .is_some_and(|(generation, _)| *generation == count)
                {
                    let (_, items) = slot.take().unwrap();
                    if !restore(&NSPasteboard::generalPasteboard(), count, items) {
                        let _ = notifier.emit("storage-error", "Clipboard restoration failed");
                    }
                }
            })
        });
    });
    result.map(|_| ())
}
pub fn deliver(app: &AppHandle, text: String, target: Option<i32>, temporary: bool) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(e) = deliver_main(&h, &text, target, temporary) {
            let _ = h.emit("storage-error", e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_only_our_clipboard() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let ty = unsafe { NSPasteboardTypeString };
        board.setString_forType(&NSString::from_str("before"), ty);
        let old = snapshot(&board).unwrap();
        board.clearContents();
        board.setString_forType(&NSString::from_str("speech"), ty);
        let count = board.changeCount();
        assert!(restore(&board, count, old));
        assert_eq!(board.stringForType(ty).unwrap().to_string(), "before");
        let old = snapshot(&board).unwrap();
        board.clearContents();
        board.setString_forType(&NSString::from_str("new"), ty);
        assert!(restore(&board, count, old));
        assert_eq!(board.stringForType(ty).unwrap().to_string(), "new");
    }
    #[test]
    #[ignore = "requires a dedicated, focused test editor"]
    fn focused_editor() {
        let pid = std::env::var("SOTTO_TEST_EDITOR").unwrap().parse().unwrap();
        assert_eq!(super::front(), Some(pid));
        let text = if let Ok(model) = std::env::var("SOTTO_MODEL") {
            let wav = std::fs::read(std::env::var("SOTTO_WAV").unwrap()).unwrap();
            let pcm = crate::engine::decode(&wav).unwrap();
            crate::engine::load(&model, "")
                .unwrap()
                .transcribe(&pcm, &crate::engine::Options::default())
                .unwrap()
        } else {
            "Sotto — local dictation ✓".into()
        };
        assert!(super::output(text.trim(), Some(pid)).unwrap());
    }
}
