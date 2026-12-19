// SPDX-License-Identifier: GPL-3.0-only

use crate::background::is_flatpak;
use crate::fl;
use cosmic::iced::{Subscription, futures::SinkExt, stream};
use ksni::{
    TrayMethods,
    menu::{MenuItem, StandardItem},
};
use std::path::PathBuf;
use tokio::sync::mpsc;

const APP_ID: &str = "dev.edfloreshz.Mail";
const ICON: &[u8] = include_bytes!("../resources/icons/hicolor/scalable/apps/icon.svg");

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Open,
    Quit,
}

struct Tray {
    events: mpsc::UnboundedSender<Event>,
    icon_theme_path: String,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        fl!("app-title")
    }

    fn icon_name(&self) -> String {
        APP_ID.to_owned()
    }

    fn icon_theme_path(&self) -> String {
        self.icon_theme_path.clone()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.events.send(Event::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: fl!("tray-open"),
                icon_name: "mail-unread-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.events.send(Event::Open);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: fl!("mail-quit"),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.events.send(Event::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn install_icon() -> String {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return String::new();
    };
    let theme = runtime.join("cosmic-ext-mail").join("icons");
    let directory = theme.join("hicolor").join("scalable").join("apps");
    let written = std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(directory.join(format!("{APP_ID}.svg")), ICON));
    if written.is_ok() {
        theme.to_string_lossy().into_owned()
    } else {
        String::new()
    }
}

pub fn subscription() -> Subscription<Event> {
    Subscription::run(|| {
        stream::channel(
            4,
            |mut output: cosmic::iced::futures::channel::mpsc::Sender<Event>| async move {
                let (events, mut receiver) = mpsc::unbounded_channel();
                let flatpak = is_flatpak();
                let tray = Tray {
                    events,
                    icon_theme_path: if flatpak {
                        String::new()
                    } else {
                        install_icon()
                    },
                };
                let handle = tray
                    .disable_dbus_name(flatpak)
                    .assume_sni_available(true)
                    .spawn()
                    .await;
                if let Err(error) = &handle {
                    eprintln!("Could not show the tray icon: {error}");
                }
                while let Some(event) = receiver.recv().await {
                    if output.send(event).await.is_err() {
                        break;
                    }
                }
                drop(handle);
                std::future::pending::<()>().await;
            },
        )
    })
}
