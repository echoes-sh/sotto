use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::process::Command;

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

#[derive(serde::Serialize, Debug)]
pub struct Permissions {
    pub microphone: &'static str,
    pub accessibility: bool,
}

#[tauri::command]
pub fn permissions() -> Permissions {
    // Both calls query the current process without requesting access.
    unsafe {
        let status: isize =
            msg_send![class!(AVCaptureDevice),authorizationStatusForMediaType:AVMediaTypeAudio];
        Permissions {
            microphone: match status {
                0 => "Not requested",
                1 => "Restricted",
                2 => "Denied",
                3 => "Granted",
                _ => "Unknown",
            },
            accessibility: AXIsProcessTrusted() != 0,
        }
    }
}
#[tauri::command]
pub fn open_permission(kind: String) -> Result<(), String> {
    let pane = match kind.as_str() {
        "microphone" => "Privacy_Microphone",
        "accessibility" => "Privacy_Accessibility",
        "input" => "Privacy_ListenEvent",
        _ => return Err("Unknown permission".into()),
    };
    let status = Command::new("/usr/bin/open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{pane}"
        ))
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not open System Settings".into())
    }
}
