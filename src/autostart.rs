use crate::config;
use crate::models::TASK_NAME;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_autostart_enabled() -> bool {
    Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn set_autostart(enable: bool) -> Result<String, String> {
    if enable {
        let exe = config::exe_path();
        let tr = format!("\"{}\" --minimized", exe.to_string_lossy());
        let out = Command::new("schtasks")
            .args([
                "/Create",
                "/F",
                "/TN",
                TASK_NAME,
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/TR",
                &tr,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok("El optimizador se iniciará con Windows, minimizado en la bandeja.".to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    } else {
        let _ = Command::new("schtasks")
            .args(["/Delete", "/F", "/TN", TASK_NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        Ok("El optimizador ya no se iniciará con Windows.".to_string())
    }
}
