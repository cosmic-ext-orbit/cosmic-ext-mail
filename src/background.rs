// SPDX-License-Identifier: GPL-3.0-only

use crate::app::BACKGROUND_ARG;
use crate::fl;
use std::path::PathBuf;

const APP_ID: &str = "dev.edfloreshz.Mail";
const BINARY: &str = "cosmic-ext-mail";

pub fn is_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").is_file()
}

pub async fn apply(start_at_login: bool) -> Result<(), String> {
    if is_flatpak() {
        portal(start_at_login).await
    } else {
        autostart_file(start_at_login).map_err(|error| error.to_string())
    }
}

async fn portal(start_at_login: bool) -> Result<(), String> {
    let reason = fl!("background-reason");
    let response = ashpd::desktop::background::Background::request()
        .reason(reason.as_str())
        .auto_start(start_at_login)
        .dbus_activatable(false)
        .command([BINARY, BACKGROUND_ARG])
        .send()
        .await
        .map_err(|error| error.to_string())?
        .response()
        .map_err(|error| error.to_string())?;
    if start_at_login && !response.auto_start() {
        return Err(fl!("start-at-login-denied"));
    }
    Ok(())
}

fn autostart_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("autostart").join(format!("{APP_ID}.desktop")))
}

fn executable() -> std::io::Result<PathBuf> {
    match std::env::var_os("APPIMAGE").filter(|path| !path.is_empty()) {
        Some(path) => Ok(PathBuf::from(path)),
        None => std::env::current_exe(),
    }
}

fn quote(argument: &str) -> String {
    let mut quoted = String::from("\"");
    for character in argument.chars() {
        match character {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn autostart_file(start_at_login: bool) -> std::io::Result<()> {
    let Some(path) = autostart_path() else {
        return Err(std::io::Error::other("no config directory"));
    };
    if !start_at_login {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let executable = executable()?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nIcon={APP_ID}\nExec={exec} {BACKGROUND_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        name = fl!("app-title"),
        exec = quote(&executable.to_string_lossy()),
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, entry)
}
