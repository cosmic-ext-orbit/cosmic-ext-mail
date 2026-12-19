// SPDX-License-Identifier: GPL-3.0-only

mod app;
mod background;
mod config;
mod features;
mod i18n;
mod tray;
mod unread;

fn main() -> cosmic::iced::Result {
    // Get the system's preferred languages.
    let requested_languages = i18n_embed::DesktopLanguageRequester::requested_languages();

    // Enable localizations to be applied.
    i18n::init(&requested_languages);

    let settings = cosmic::app::Settings::default()
        .exit_on_close(false)
        .no_main_window(true);
    #[cfg(target_os = "linux")]
    let run = cosmic::app::run_single_instance::<app::AppModel>;
    #[cfg(not(target_os = "linux"))]
    let run = cosmic::app::run::<app::AppModel>;

    run(settings, app::Flags::from_args(std::env::args()))
}
