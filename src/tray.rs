// SPDX-License-Identifier: GPL-3.0-only

use crate::background::is_flatpak;
use crate::fl;
use crate::unread;
use cosmic::iced::{Subscription, futures::SinkExt, stream};
use ksni::{
    TrayMethods,
    menu::{MenuItem, StandardItem},
};
use std::path::PathBuf;
use tokio::sync::mpsc;

const APP_ID: &str = "dev.edfloreshz.Mail";
const ICON: &str = "dev.edfloreshz.Mail-symbolic";
const ATTENTION_ICON: &str = "dev.edfloreshz.Mail-unread-symbolic";
const ICONS: [(&str, &[u8]); 2] = [
    (
        ICON,
        include_bytes!("../resources/icons/hicolor/symbolic/apps/dev.edfloreshz.Mail-symbolic.svg"),
    ),
    (
        ATTENTION_ICON,
        include_bytes!(
            "../resources/icons/hicolor/symbolic/apps/dev.edfloreshz.Mail-unread-symbolic.svg"
        ),
    ),
];

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Open,
    Quit,
}

struct Tray {
    events: mpsc::UnboundedSender<Event>,
    icon_theme_path: String,
    unread: usize,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        fl!("app-title")
    }

    fn icon_name(&self) -> String {
        ICON.to_owned()
    }

    fn icon_theme_path(&self) -> String {
        self.icon_theme_path.clone()
    }

    fn status(&self) -> ksni::Status {
        if self.unread > 0 {
            ksni::Status::NeedsAttention
        } else {
            ksni::Status::Active
        }
    }

    fn attention_icon_name(&self) -> String {
        ATTENTION_ICON.to_owned()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: fl!("app-title"),
            description: summary(self.unread),
            ..Default::default()
        }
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

fn summary(unread: usize) -> String {
    if unread == 0 {
        String::new()
    } else {
        fl!("tray-unread", count = unread)
    }
}

async fn set_status(message: String) {
    let Ok(proxy) = ashpd::desktop::background::BackgroundProxy::new().await else {
        return;
    };
    let _ = proxy.set_status(&message).await;
}

fn install_icon() -> String {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return String::new();
    };
    let theme = runtime.join("cosmic-ext-mail").join("icons");
    let directory = theme.join("hicolor").join("symbolic").join("apps");
    let written = std::fs::create_dir_all(&directory).and_then(|()| {
        ICONS.iter().try_for_each(|(name, data)| {
            std::fs::write(directory.join(format!("{name}.svg")), data)
        })
    });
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
                    unread: 0,
                };
                let handle = tray
                    .disable_dbus_name(flatpak)
                    .assume_sni_available(true)
                    .spawn()
                    .await;
                if let Err(error) = &handle {
                    eprintln!("Could not show the tray icon: {error}");
                }
                let mut unread = unread::subscribe();
                unread.mark_changed();
                loop {
                    tokio::select! {
                        event = receiver.recv() => {
                            let Some(event) = event else { break };
                            if output.send(event).await.is_err() {
                                break;
                            }
                        }
                        changed = unread.changed() => {
                            if changed.is_err() {
                                break;
                            }
                            let count = *unread.borrow_and_update();
                            if let Ok(handle) = &handle {
                                handle.update(|tray| tray.unread = count).await;
                            }
                            if flatpak {
                                set_status(summary(count)).await;
                            }
                        }
                    }
                }
                drop(handle);
                std::future::pending::<()>().await;
            },
        )
    })
}
