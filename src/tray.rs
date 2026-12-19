// SPDX-License-Identifier: GPL-3.0-only

use crate::background::is_flatpak;
use crate::features::mailbox::Folder;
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
    Compose,
    Folder(Folder),
    Quit,
}

struct Tray {
    events: mpsc::UnboundedSender<Event>,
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
        let mut items = vec![
            StandardItem {
                label: fl!("tray-open"),
                icon_name: ICON.into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.events.send(Event::Open);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: fl!("new-message"),
                icon_name: "mail-message-new-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.events.send(Event::Compose);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
        ];
        items.extend(Folder::ALL.map(|folder| {
            StandardItem {
                label: folder.label(),
                icon_name: folder.icon().into(),
                activate: Box::new(move |tray: &mut Self| {
                    let _ = tray.events.send(Event::Folder(folder));
                }),
                ..Default::default()
            }
            .into()
        }));
        items.extend([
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
        ]);
        items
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

fn install_icons() {
    let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    else {
        return;
    };
    let directory = data.join("icons/hicolor/symbolic/apps");
    if std::fs::create_dir_all(&directory).is_err() {
        return;
    }
    for (name, contents) in ICONS {
        let path = directory.join(format!("{name}.svg"));
        if std::fs::read(&path).is_ok_and(|existing| existing == contents) {
            continue;
        }
        if let Err(error) = std::fs::write(&path, contents) {
            eprintln!("Could not install the tray icon: {error}");
        }
    }
}

pub fn subscription() -> Subscription<Event> {
    Subscription::run(|| {
        stream::channel(
            4,
            |mut output: cosmic::iced::futures::channel::mpsc::Sender<Event>| async move {
                let (events, mut receiver) = mpsc::unbounded_channel();
                if !is_flatpak() {
                    install_icons();
                }
                let flatpak = is_flatpak();
                let tray = Tray { events, unread: 0 };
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
