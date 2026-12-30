// SPDX-License-Identifier: GPL-3.0-only

use crate::background;
use crate::config::{Config, MessageActions};
use crate::features::{
    accounts::{self, Accounts},
    avatars::Avatars,
    composer::{self, Composer},
    mailbox::{self, Mailbox},
    reader::{self, Reader},
    search::{self, Search},
};
use crate::fl;
use crate::tray;
use cosmic::Application;
use cosmic::app::Task;
use cosmic::cosmic_config::{self, CosmicConfigEntry};
use cosmic::iced::{Length, Subscription, window};
use cosmic::prelude::*;
use cosmic::widget::{self, about::About, menu, nav_bar, pane_grid};
mod shortcuts;

const SIDEBAR_COLLAPSE_WIDTH: f32 = 900.0;
const SINGLE_PANE_WIDTH: f32 = 600.0;

#[derive(Clone, Copy)]
enum Pane {
    Messages,
    Reader,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextPage {
    Settings,
    Accounts,
    About,
    Shortcuts,
}

impl ContextPage {
    fn title(&self) -> String {
        match self {
            ContextPage::Settings => fl!("settings"),
            ContextPage::Accounts => fl!("accounts"),
            ContextPage::About => fl!("about"),
            ContextPage::Shortcuts => fl!("keyboard-shortcuts"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    Open(ContextPage),
    Quit,
}

impl menu::Action for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        match self {
            Self::Open(page) => Message::ToggleContextPage(*page),
            Self::Quit => Message::ExitRequested,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Accounts(accounts::Message),
    AccountsAvailability(Result<Vec<uuid::Uuid>, accounts::Error>),
    AccountsChanged,
    Search(search::Message),
    Shortcut(shortcuts::Action),
    List(mailbox::Message),
    Reader(reader::Message),
    CloseToast(widget::ToastId),
    ResolvePermanentDelete(bool),
    MenuSurface(cosmic::surface::Action<Message>),
    RowComposeLoaded {
        request: uuid::Uuid,
        action: mailbox::ComposeAction,
        mail: Box<mailbox::Mail>,
        result: Result<reader::ComposeDetails, mailbox::remote::Error>,
    },
    Composer(composer::Message),
    ResizePanes(pane_grid::ResizeEvent),
    ToggleContextPage(ContextPage),
    CloseContext,
    ExitRequested,
    CloseWindow,
    WindowOpened,
    WindowFocused(window::Id),
    WindowClosed(window::Id),
    CheckInbox,
    InboxChecked(bool),
    WindowCloseRequested(window::Id),
    LaunchUrl(String),
    SetLoadRemoteImages(bool),
    SetShowSenderPictures(bool),
    SetHideFooter(bool),
    SetFetchSenderPhotos(bool),
    SenderPhoto(String, Option<cosmic::iced::widget::image::Handle>),
    SetMessageActions(usize),
    Tray(tray::Event),
    SetStartAtLogin(bool),
    SetQuitOnClose(bool),
    StartAtLoginApplied(Result<(), String>),
    ConfigUpdated(Config),
}

pub struct AppModel {
    core: cosmic::Core,
    about: About,
    context_page: ContextPage,
    config: Config,
    config_handler: Option<cosmic_config::Config>,
    config_error: bool,
    accounts: Accounts,
    mailbox: Mailbox,
    avatars: Avatars,
    reader: Reader,
    toasts: widget::Toasts<Message>,
    row_compose_request: Option<uuid::Uuid>,
    permanent_delete: Option<mailbox::MailId>,
    search: Search,
    composer: Composer,
    panes: pane_grid::State<Pane>,
    narrow: bool,
    compact_sidebar: bool,
    checking_inbox: bool,
    inbox_check_failed: bool,
    inbox_retry_at: tokio::time::Instant,
    background_requested: bool,
}

pub const BACKGROUND_ARG: &str = "--background";
const BACKGROUND_ACTION: &str = "background";

const MAILTO_ACTION: &str = "mailto";

pub struct Flags {
    pub background: bool,
    mailto: Vec<String>,
    action: Option<String>,
}

impl Flags {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut background = false;
        let mut mailto = Vec::new();
        for arg in args.into_iter().skip(1) {
            if arg == BACKGROUND_ARG {
                background = true;
            } else if arg.len() > 7 && arg[..7].eq_ignore_ascii_case("mailto:") {
                mailto.push(arg);
            }
        }
        background &= mailto.is_empty();
        let action = if !mailto.is_empty() {
            Some(MAILTO_ACTION)
        } else if background {
            Some(BACKGROUND_ACTION)
        } else {
            None
        };
        Self {
            background,
            mailto,
            action: action.map(str::to_owned),
        }
    }
}

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Self::SubCommand> {
        self.action.as_ref()
    }

    fn args(&self) -> Vec<&str> {
        self.mailto.iter().map(String::as_str).collect()
    }
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;

    const APP_ID: &'static str = "dev.edfloreshz.Mail";

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(core: cosmic::Core, flags: Flags) -> (Self, Task<Message>) {
        let (mut panes, list) = pane_grid::State::new(Pane::Messages);
        let (_, divider) = panes
            .split(pane_grid::Axis::Vertical, list, Pane::Reader)
            .expect("the message list pane exists");
        panes.resize(divider, 0.4);

        let config_handler = cosmic_config::Config::new(Self::APP_ID, Config::VERSION).ok();
        let (config, config_error) = match config_handler.as_ref().map(Config::get_entry) {
            Some(Ok(config)) => (config, false),
            Some(Err((_, config))) => (config, true),
            None => (Config::default(), true),
        };

        let mut app = Self {
            core,
            about: About::default()
                .name(fl!("app-title"))
                .comments(fl!("about-description"))
                .author("Eduardo Flores")
                .developers([("Eduardo Flores", "edfloreshz@gmail.com")])
                .icon(widget::icon::from_svg_bytes(include_bytes!(
                    "../resources/icons/hicolor/scalable/apps/icon.svg"
                )))
                .version(env!("CARGO_PKG_VERSION"))
                .license(env!("CARGO_PKG_LICENSE"))
                .license_url("https://www.gnu.org/licenses/gpl-3.0.html")
                .links([
                    (fl!("repository"), env!("CARGO_PKG_REPOSITORY")),
                    (
                        fl!("about-releases"),
                        concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"),
                    ),
                    (
                        fl!("about-report-issue"),
                        concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"),
                    ),
                ]),
            context_page: ContextPage::Settings,
            config,
            config_handler,
            config_error,
            accounts: Accounts::new(),
            mailbox: Mailbox::new(),
            avatars: Avatars::default(),
            reader: Reader::new(),
            toasts: widget::Toasts::new(Message::CloseToast),
            row_compose_request: None,
            permanent_delete: None,
            search: Search::new(),
            composer: Composer::default(),
            panes,
            narrow: false,
            compact_sidebar: false,
            checking_inbox: false,
            inbox_check_failed: false,
            inbox_retry_at: tokio::time::Instant::now(),
            background_requested: false,
        };
        let open = if flags.background {
            Task::none()
        } else {
            app.open_window()
        };
        let load = app.reload_mail();
        let availability = Task::perform(accounts::enabled_ids(), |result| {
            Message::AccountsAvailability(result).into()
        });
        let discover = app.update(Message::Accounts(accounts::Message::Discover));
        let compose = flags
            .mailto
            .first()
            .map_or_else(Task::none, |link| app.compose_mailto(link));
        let background = if flags.background || app.config.start_at_login {
            app.request_background()
        } else {
            Task::none()
        };
        (
            app,
            Task::batch([open, load, availability, discover, background, compose]),
        )
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        let menu_bar = menu::bar(vec![menu::Tree::with_children(
            Element::from(widget::tooltip(
                widget::button::icon(widget::icon::from_name("open-menu-symbolic"))
                    .padding([4, 12])
                    .class(cosmic::theme::Button::MenuRoot)
                    .name(fl!("app-menu")),
                widget::text(fl!("app-menu")),
                widget::tooltip::Position::Bottom,
            )),
            menu::items(
                &shortcuts::menu_bindings(),
                vec![
                    menu::Item::Button(
                        fl!("manage-accounts"),
                        None,
                        MenuAction::Open(ContextPage::Accounts),
                    ),
                    menu::Item::Button(
                        fl!("settings"),
                        None,
                        MenuAction::Open(ContextPage::Settings),
                    ),
                    menu::Item::Button(
                        fl!("keyboard-shortcuts"),
                        None,
                        MenuAction::Open(ContextPage::Shortcuts),
                    ),
                    menu::Item::Button(fl!("about"), None, MenuAction::Open(ContextPage::About)),
                    menu::Item::Button(fl!("mail-quit"), None, MenuAction::Quit),
                ],
            ),
        )])
        .item_width(menu::ItemWidth::Uniform(280))
        .window_id_maybe(self.core.main_window_id())
        .on_surface_action(Message::MenuSurface);
        vec![menu_bar.into()]
    }

    fn header_center(&self) -> Vec<Element<'_, Message>> {
        vec![self.search.view(self.narrow).map(Message::Search)]
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        vec![self.composer.new_message_button().map(Message::Composer)]
    }

    fn context_drawer(&self) -> widget::ContextDrawer<'_, Message> {
        let content = match self.context_page {
            ContextPage::Settings => self.settings(),
            ContextPage::Accounts => accounts::view(&self.accounts).map(Message::Accounts),
            ContextPage::Shortcuts => shortcuts::view(),
            ContextPage::About => {
                widget::about(&self.about, |url| Message::LaunchUrl(url.to_owned()))
            }
        };

        widget::context_drawer(
            widget::toaster(&self.toasts, content),
            Message::CloseContext,
        )
        .title(self.context_page.title())
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        Some(self.mailbox.nav_model())
    }

    fn on_nav_select(&mut self, id: nav_bar::Id) -> Task<Message> {
        if !self.mailbox.select_folder(id) {
            return Task::none();
        }
        self.search.clear();
        self.reload_mail()
    }

    fn on_window_resize(&mut self, id: window::Id, width: f32, _: f32) {
        if !self.core.main_window_is(id) {
            return;
        }
        let compact = width < SIDEBAR_COLLAPSE_WIDTH;
        if compact != self.compact_sidebar {
            self.core.nav_bar_set_toggled(!compact);
            self.compact_sidebar = compact;
        }
        self.narrow = width < SINGLE_PANE_WIDTH;
    }

    fn subscription(&self) -> Subscription<Message> {
        let photos =
            self.sender_photos()
                .map_or_else(Subscription::none, |avatars| {
                    avatars
                        .subscription(self.mailbox.visible_sender_addresses(
                            self.search.query(),
                            self.composer.draft_count(),
                        ))
                        .map(|(address, photo)| Message::SenderPhoto(address, photo))
                });
        Subscription::batch([
            photos,
            accounts::changes().map(|()| Message::AccountsChanged),
            self.composer
                .subscription(self.core.main_window_id())
                .map(Message::Composer),
            cosmic::iced::time::every(std::time::Duration::from_secs(60))
                .map(|_| Message::CheckInbox),
            tray::subscription().map(Message::Tray),
            cosmic::iced::window::close_requests().map(Message::WindowCloseRequested),
            cosmic::iced::event::listen_with(|event, _, id| {
                matches!(event, cosmic::iced::Event::Window(window::Event::Focused))
                    .then_some(Message::WindowFocused(id))
            }),
            self.reader.subscription().map(Message::Reader),
            shortcuts::subscription(
                self.core.main_window_id(),
                if self.core.show_context()
                    && self.context_page == ContextPage::Accounts
                    && self.accounts.is_editing()
                {
                    shortcuts::Scope::Account
                } else if self.composer.is_open() {
                    shortcuts::Scope::Composer
                } else {
                    shortcuts::Scope::Mail
                },
            )
            .map(Message::Shortcut),
            self.watch_config(Self::APP_ID)
                .map(|update| Message::ConfigUpdated(update.config)),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Accounts(accounts::Message::Notify(message)) => {
                return self.mail_action_error(message);
            }
            Message::Accounts(accounts::Message::Discovered(result)) => {
                let before: std::collections::HashSet<_> =
                    self.accounts.usable_ids().into_iter().collect();
                let update = self
                    .accounts
                    .update(accounts::Message::Discovered(result))
                    .map(|message| Message::Accounts(message).into());
                let after: std::collections::HashSet<_> =
                    self.accounts.usable_ids().into_iter().collect();
                return if before == after {
                    update
                } else {
                    Task::batch([update, self.reload_mail()])
                };
            }
            Message::Accounts(message) => {
                let add = matches!(
                    &message,
                    accounts::Message::AddOnlineOpen
                        | accounts::Message::AddCustomImapSmtp
                        | accounts::Message::AddProvider(_)
                        | accounts::Message::Reconnect(_)
                );
                let reload = matches!(
                    &message,
                    accounts::Message::CustomImapSmtpAdded(Ok(_))
                        | accounts::Message::AuthCompleted(Ok(_))
                        | accounts::Message::RemovedOnline(Ok(()))
                        | accounts::Message::ToggleFinished(Ok(_))
                );
                let update = self
                    .accounts
                    .update(message)
                    .map(|message| Message::Accounts(message).into());
                if add {
                    self.context_page = ContextPage::Accounts;
                    self.set_show_context(true);
                    return update;
                }
                return if reload {
                    Task::batch([update, self.reload_mail()])
                } else {
                    update
                };
            }
            Message::AccountsChanged => {
                return Task::batch([
                    Task::perform(accounts::enabled_ids(), |result| {
                        Message::AccountsAvailability(result).into()
                    }),
                    self.update(Message::Accounts(accounts::Message::Discover)),
                ]);
            }
            Message::AccountsAvailability(result) => {
                let before: std::collections::HashSet<_> =
                    self.accounts.usable_ids().into_iter().collect();
                if let Ok(ids) = result {
                    crate::unread::retain(&ids);
                    self.accounts.set_usable_online(ids);
                }
                let after: std::collections::HashSet<_> =
                    self.accounts.usable_ids().into_iter().collect();
                return if before == after {
                    Task::none()
                } else {
                    self.reload_mail()
                };
            }
            Message::Search(message) => return self.update_search(message),
            Message::Shortcut(action) => return self.update_shortcut(action),
            Message::List(message) => return self.update_list(message),
            Message::Reader(message) => return self.update_reader(message),
            Message::RowComposeLoaded {
                request,
                action,
                mail,
                result,
            } => {
                if self.row_compose_request != Some(request) || self.core.main_window_id().is_none()
                {
                    return Task::none();
                }
                self.row_compose_request = None;
                let details = match result {
                    Ok(details) => details,
                    Err(error) => return self.mail_action_error(error.text()),
                };
                let task = match action {
                    mailbox::ComposeAction::Reply => {
                        let address = details.reply_address.as_deref().unwrap_or(&mail.address);
                        if address.is_empty() {
                            return self.mail_action_error(fl!("mail-no-reply-address"));
                        }
                        self.composer.reply(
                            &mail,
                            address,
                            details.message_id.as_deref(),
                            &details.text,
                        )
                    }
                    mailbox::ComposeAction::Forward => self.composer.forward(&mail, &details.text),
                };
                return task.map(|message| Message::Composer(message).into());
            }
            Message::ResolvePermanentDelete(confirmed) => {
                if let Some(id) = self.permanent_delete.take()
                    && confirmed
                    && self.mailbox.folder() == mailbox::Folder::Trash
                {
                    return self.change_mail(id, mailbox::Change::DeletePermanently);
                }
            }
            Message::CloseToast(id) => self.toasts.remove(id),
            Message::MenuSurface(action) => return cosmic::surface::surface_task(action),
            Message::Composer(message) => {
                if matches!(
                    message,
                    composer::Message::Open | composer::Message::OpenDraft(_)
                ) {
                    self.row_compose_request = None;
                }
                return self
                    .composer
                    .update(message, &self.accounts.usable().unwrap_or_default())
                    .map(|message| Message::Composer(message).into());
            }
            Message::ResizePanes(event) => self.panes.resize(event.split, event.ratio),
            Message::ToggleContextPage(page) => {
                let show = self.context_page != page || !self.core.show_context();
                self.context_page = page;
                self.set_show_context(show);
                if show && page == ContextPage::Accounts {
                    return self.update(Message::Accounts(accounts::Message::Discover));
                }
            }
            Message::WindowFocused(id) => {
                if self.core.main_window_is(id)
                    && self.core.show_context()
                    && self.context_page == ContextPage::Accounts
                {
                    return self.update(Message::Accounts(accounts::Message::Discover));
                }
            }
            Message::CloseContext => self.set_show_context(false),
            Message::WindowCloseRequested(id) => {
                if self.core.main_window_is(id) {
                    return self.update(Message::CloseWindow);
                }
            }
            Message::CloseWindow => {
                if self.composer.prepare_to_exit()
                    && let Some(id) = self.core.main_window_id()
                {
                    return window::close(id);
                }
            }
            Message::WindowClosed(id) => {
                if self.core.main_window_is(id) {
                    self.core.set_main_window_id(None);
                    self.reader.release_window();
                    self.permanent_delete = None;
                    self.row_compose_request = None;
                    self.mailbox.cancel_sync();
                    if self.config.quit_on_close {
                        return cosmic::iced::exit();
                    }
                    return Task::batch([self.request_background(), self.check_inbox()]);
                }
            }
            Message::WindowOpened => {
                let Some(id) = self.core.main_window_id() else {
                    return Task::none();
                };
                let title = self.set_window_title(fl!("app-title"), id);
                let refresh = self
                    .mailbox
                    .refresh(&self.accounts)
                    .map(|message| Message::List(message).into());
                return Task::batch([title, refresh, self.load_body()]);
            }
            Message::CheckInbox => {
                return Task::batch([
                    self.check_inbox(),
                    Task::perform(accounts::enabled_ids(), |result| {
                        Message::AccountsAvailability(result).into()
                    }),
                ]);
            }
            Message::InboxChecked(success) => {
                self.checking_inbox = false;
                self.inbox_check_failed = !success;
                if !success {
                    self.inbox_retry_at =
                        tokio::time::Instant::now() + std::time::Duration::from_secs(120);
                }
            }
            Message::ExitRequested => {
                return if self.composer.prepare_to_exit() {
                    self.mailbox.cancel_sync();
                    cosmic::iced::exit()
                } else {
                    Task::none()
                };
            }
            Message::LaunchUrl(url) => {
                let _ = open::that_detached(url);
            }
            Message::SetLoadRemoteImages(_)
            | Message::SetShowSenderPictures(_)
            | Message::SetHideFooter(_)
            | Message::SetFetchSenderPhotos(_)
            | Message::SetMessageActions(_) => {
                let Some(handler) = &self.config_handler else {
                    return Task::none();
                };
                let mut config = self.config.clone();
                let result = match message {
                    Message::SetLoadRemoteImages(enabled) => {
                        config.set_load_remote_images(handler, enabled)
                    }
                    Message::SetHideFooter(hidden) => config.set_hide_footer(handler, hidden),
                    Message::SetShowSenderPictures(enabled) => {
                        config.set_show_recipient_pictures(handler, enabled)
                    }
                    Message::SetFetchSenderPhotos(enabled) => {
                        config.set_fetch_sender_photos(handler, enabled)
                    }
                    Message::SetMessageActions(index) => {
                        let Some(&style) = MessageActions::ALL.get(index) else {
                            return Task::none();
                        };
                        config.set_message_actions(handler, style)
                    }
                    _ => unreachable!(),
                };
                self.config_error = result.is_err();
                if !self.config_error {
                    self.apply_config(config);
                }
            }
            Message::Tray(tray::Event::Open) => return self.open_window(),
            Message::Tray(tray::Event::Compose) => {
                return Task::batch([
                    self.open_window(),
                    self.update(Message::Composer(composer::Message::Open)),
                ]);
            }
            Message::Tray(tray::Event::Folder(folder)) => {
                let open = self.open_window();
                let select = self
                    .mailbox
                    .folder_id(folder)
                    .map_or_else(Task::none, |id| self.on_nav_select(id));
                return Task::batch([open, select]);
            }
            Message::Tray(tray::Event::Quit) => return self.update(Message::ExitRequested),
            Message::SetStartAtLogin(enabled) => {
                let Some(handler) = &self.config_handler else {
                    return Task::none();
                };
                let mut config = self.config.clone();
                let result = config.set_start_at_login(handler, enabled);
                self.config_error = result.is_err();
                if self.config_error {
                    return Task::none();
                }
                self.apply_config(config);
                self.background_requested = true;
                return Task::perform(background::apply(enabled), |result| {
                    Message::StartAtLoginApplied(result).into()
                });
            }
            Message::SetQuitOnClose(enabled) => {
                let Some(handler) = &self.config_handler else {
                    return Task::none();
                };
                let mut config = self.config.clone();
                let result = config.set_quit_on_close(handler, enabled);
                self.config_error = result.is_err();
                if !self.config_error {
                    self.apply_config(config);
                }
            }
            Message::StartAtLoginApplied(result) => {
                if let Err(error) = result {
                    eprintln!("Could not update background settings: {error}");
                    return self.mail_action_error(fl!("start-at-login-failed"));
                }
            }
            Message::ConfigUpdated(config) => self.apply_config(config),
            Message::SenderPhoto(address, photo) => {
                if self.sender_photos().is_some() {
                    self.avatars.save(address, photo);
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let list = || {
            self.mailbox
                .view(
                    self.search.query(),
                    &self.composer.draft_rows(),
                    self.composer.draft_read_error(),
                    self.config.show_recipient_pictures,
                    self.sender_photos(),
                    self.core.main_window_id(),
                )
                .map(Message::List)
        };
        let reader = || {
            widget::container(
                self.reader
                    .view(
                        self.mailbox.selected(),
                        self.mailbox.folder(),
                        self.narrow,
                        &self.config,
                        self.sender_photos(),
                    )
                    .map(Message::Reader),
            )
            .padding([0, 0, mailbox::CONTENT_GUTTER, 0])
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        };
        let content: Element<_> = if self.narrow {
            if self.reader.is_open() {
                reader()
            } else {
                list()
            }
        } else {
            pane_grid::PaneGrid::new(&self.panes, |_, pane, _| {
                pane_grid::Content::new(match pane {
                    Pane::Messages => list(),
                    Pane::Reader => reader(),
                })
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .spacing(5)
            .min_size(200)
            .on_resize(8, Message::ResizePanes)
            .into()
        };

        if self.core.show_context() {
            content
        } else {
            widget::toaster(&self.toasts, content).into()
        }
    }

    fn footer(&self) -> Option<Element<'_, Message>> {
        if self.config.hide_footer {
            return None;
        }

        use mailbox::{Activity, FetchActivity};

        let activity = self.mailbox.activity();
        let label = match activity {
            Activity::Changing => Some(fl!("mail-change-working")),
            _ if self.composer.is_sending() => Some(fl!("message-sending")),
            Activity::NoAccounts => Some(fl!("mail-status-no-accounts")),
            Activity::SettingsError => Some(fl!("account-error-settings")),
            Activity::SyncFailed => Some(fl!("mail-status-sync-failed")),
            Activity::Idle if self.inbox_check_failed => Some(fl!("mail-status-inbox-failed")),
            Activity::Idle => None,
        };
        let status: Element<_> = match label {
            Some(label) => widget::text::caption(label).width(Length::Fill).into(),
            None => widget::space::horizontal().width(Length::Fill).into(),
        };

        let fetching = match self.mailbox.fetch_activity() {
            Some(FetchActivity::FetchingHeaders { fetched, total }) => Some((
                fl!("mail-header-progress", fetched = fetched, total = total),
                widget::determinate_linear(fetched as f32 / total as f32),
            )),
            Some(FetchActivity::Downloading { saved, total }) => Some((
                fl!("mail-download-progress", saved = saved, total = total),
                widget::determinate_linear(saved as f32 / total as f32),
            )),
            Some(FetchActivity::Checking) => {
                Some((fl!("mail-refresh-syncing"), widget::indeterminate_linear()))
            }
            None if self.checking_inbox => {
                Some((fl!("mail-checking-inbox"), widget::indeterminate_linear()))
            }
            None if self.reader.is_loading() || self.row_compose_request.is_some() => {
                Some((fl!("mail-body-loading"), widget::indeterminate_linear()))
            }
            None => None,
        };

        let fetch_status = fetching
            .map(|(label, progress)| (label, Some(progress)))
            .or_else(|| {
                (matches!(activity, Activity::Changing | Activity::Idle)
                    && !self.inbox_check_failed)
                    .then(|| (fl!("mail-status-idle"), None))
            })
            .map(|(label, progress)| {
                widget::row::with_capacity(2)
                    .push(
                        widget::text::caption(label)
                            .align_x(cosmic::iced::alignment::Horizontal::Right)
                            .width(Length::Fill),
                    )
                    .push_maybe(progress.map(|bar| bar.width(Length::Fixed(80.0))))
                    .align_y(cosmic::iced::Alignment::Center)
                    .spacing(12)
                    .width(Length::Fill)
            });

        Some(
            widget::container(
                widget::row::with_capacity(2)
                    .push(status)
                    .push_maybe(fetch_status)
                    .align_y(cosmic::iced::Alignment::Center)
                    .spacing(12),
            )
            .padding([0, mailbox::CONTENT_GUTTER])
            .into(),
        )
    }

    fn on_app_exit(&mut self) -> Option<Message> {
        Some(Message::CloseWindow)
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        self.core
            .main_window_is(id)
            .then_some(Message::WindowClosed(id))
    }

    #[cfg(target_os = "linux")]
    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        let link = match &message.msg {
            cosmic::dbus_activation::Details::ActivateAction { action, args } => {
                match action.as_str() {
                    "quit" => return self.update(Message::ExitRequested),
                    BACKGROUND_ACTION => return Task::none(),
                    MAILTO_ACTION => args.first().cloned(),
                    _ => None,
                }
            }
            cosmic::dbus_activation::Details::Open { url } => url
                .iter()
                .find(|url| url.scheme() == "mailto")
                .map(ToString::to_string),
            cosmic::dbus_activation::Details::Activate => None,
        };
        let open = self.open_window();
        match link {
            Some(link) => Task::batch([open, self.compose_mailto(&link)]),
            None => open,
        }
    }

    fn on_escape(&mut self) -> Task<Message> {
        if self.permanent_delete.take().is_some() {
            return Task::none();
        }
        if self.core.show_context()
            && self.context_page == ContextPage::Accounts
            && self.accounts.is_editing()
        {
            return self.update(Message::Accounts(accounts::Message::CancelCustomForm));
        }
        if self.core.show_context()
            && self.context_page == ContextPage::Accounts
            && self.accounts.is_adding_online()
        {
            return self.update(Message::Accounts(accounts::Message::AddOnlineClose));
        }
        if self.composer.is_open() {
            return self.update(Message::Composer(composer::Message::Close));
        }
        if self.core.show_context() {
            self.set_show_context(false);
            return Task::none();
        }
        self.update_reader(reader::Message::BackToList)
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        if let Some(dialog) = self.accounts.store_dialog() {
            return Some(dialog.map(Message::Accounts));
        }
        if self.permanent_delete.is_some() {
            return Some(
                widget::dialog()
                    .title(fl!("mail-delete-permanently"))
                    .control(widget::text::body(fl!("mail-delete-permanently-confirm")))
                    .secondary_action(
                        widget::button::standard(fl!("compose-cancel"))
                            .on_press(Message::ResolvePermanentDelete(false)),
                    )
                    .primary_action(
                        widget::button::destructive(fl!("mail-delete-permanently"))
                            .on_press(Message::ResolvePermanentDelete(true)),
                    )
                    .into(),
            );
        }
        self.composer
            .dialog(&self.accounts.usable().unwrap_or_default())
            .map(|dialog| dialog.map(Message::Composer))
    }
}

impl AppModel {
    fn sender_photos(&self) -> Option<&Avatars> {
        (self.core.main_window_id().is_some()
            && self.config.show_recipient_pictures
            && self.config.fetch_sender_photos)
            .then_some(&self.avatars)
    }

    fn settings(&self) -> Element<'_, Message> {
        let mut preferences = widget::settings::section().title(fl!("mail-display")).add(
            widget::settings::item::builder(fl!("mail-show-remote-images")).control(
                widget::toggler(self.config.load_remote_images).on_toggle_maybe(
                    self.config_handler
                        .as_ref()
                        .map(|_| Message::SetLoadRemoteImages),
                ),
            ),
        );
        preferences = preferences.add(
            widget::settings::item::builder(fl!("mail-hide-footer")).control(
                widget::toggler(self.config.hide_footer)
                    .on_toggle_maybe(self.config_handler.as_ref().map(|_| Message::SetHideFooter)),
            ),
        );
        preferences = preferences.add(
            widget::settings::item::builder(fl!("start-at-login")).control(
                widget::toggler(self.config.start_at_login).on_toggle_maybe(
                    self.config_handler
                        .as_ref()
                        .map(|_| Message::SetStartAtLogin),
                ),
            ),
        );
        preferences = preferences.add(
            widget::settings::item::builder(fl!("quit-on-close")).control(
                widget::toggler(self.config.quit_on_close).on_toggle_maybe(
                    self.config_handler
                        .as_ref()
                        .map(|_| Message::SetQuitOnClose),
                ),
            ),
        );
        let selected = MessageActions::ALL
            .iter()
            .position(|&style| style == self.config.message_actions);
        preferences = preferences.add(
            widget::settings::item::builder(fl!("message-actions")).control(widget::dropdown(
                MessageActions::ALL.map(MessageActions::label).to_vec(),
                selected,
                Message::SetMessageActions,
            )),
        );
        preferences = preferences.add(
            widget::settings::item::builder(fl!("show-sender-pictures")).control(
                widget::toggler(self.config.show_recipient_pictures).on_toggle_maybe(
                    self.config_handler
                        .as_ref()
                        .map(|_| Message::SetShowSenderPictures),
                ),
            ),
        );
        preferences = preferences
            .add(
                widget::settings::item::builder(fl!("fetch-sender-photos")).control(
                    widget::toggler(self.config.fetch_sender_photos).on_toggle_maybe(
                        self.config_handler
                            .as_ref()
                            .map(|_| Message::SetFetchSenderPhotos),
                    ),
                ),
            )
            .add(widget::text::caption(fl!(
                "fetch-sender-photos-description"
            )));
        if self.config_error {
            preferences = preferences.add(widget::text::body(fl!("settings-error")));
        }

        let accounts = widget::settings::section().title(fl!("accounts")).add(
            widget::settings::item::builder(fl!("manage-accounts"))
                .description(fl!("accounts-add-description"))
                .control(
                    widget::button::standard(fl!("open"))
                        .on_press(Message::ToggleContextPage(ContextPage::Accounts)),
                ),
        );

        widget::column::with_capacity(2)
            .spacing(cosmic::theme::spacing().space_m)
            .push(preferences)
            .push(accounts)
            .into()
    }

    fn compose_mailto(&mut self, link: &str) -> Task<Message> {
        self.composer
            .compose_mailto(link)
            .map(|message| Message::Composer(message).into())
    }

    fn request_background(&mut self) -> Task<Message> {
        if self.background_requested {
            return Task::none();
        }
        self.background_requested = true;
        Task::perform(background::apply(self.config.start_at_login), |result| {
            Message::StartAtLoginApplied(result).into()
        })
    }

    fn apply_config(&mut self, config: Config) {
        if self.config.load_remote_images != config.load_remote_images {
            self.reader.set_remote_images(config.load_remote_images);
        }
        self.config = config;
    }

    fn update_shortcut(&mut self, action: shortcuts::Action) -> Task<Message> {
        use mailbox::{ComposeAction, RowAction};
        use shortcuts::Action;

        if self.permanent_delete.is_some() {
            return Task::none();
        }
        let message = match action {
            Action::Menu(action) => menu::Action::message(&action),
            Action::NewMessage => Message::Composer(composer::Message::Open),
            Action::Search => Message::Search(search::Message::Focus),
            Action::Refresh => Message::List(mailbox::Message::Refresh),
            Action::CloseWindow => Message::CloseWindow,
            Action::Folder(folder) => {
                return self
                    .mailbox
                    .folder_id(folder)
                    .map_or_else(Task::none, |id| self.on_nav_select(id));
            }
            Action::Step(direction) => Message::List(mailbox::Message::Step(direction)),
            Action::OpenMessage => Message::List(mailbox::Message::OpenSelected),
            Action::Send => Message::Composer(composer::Message::Send),
            Action::Attach => Message::Composer(composer::Message::Attach),
            Action::SaveDraft => Message::Composer(composer::Message::Autosave),
            Action::DiscardDraft => Message::Composer(composer::Message::ConfirmDiscard(true)),
            Action::CloseDialog => return self.on_escape(),
            Action::TestAccount => return Task::none(),
            Action::SaveAccount if self.accounts.is_editing() => {
                Message::Accounts(accounts::Message::SubmitCustomImapSmtp)
            }
            Action::SaveAccount => return Task::none(),
            action => {
                let Some(mail) = self.mailbox.selected() else {
                    return Task::none();
                };
                let row_action = match action {
                    Action::Reply => RowAction::Compose(ComposeAction::Reply),
                    Action::Forward => RowAction::Compose(ComposeAction::Forward),
                    Action::CopySender if !mail.address.is_empty() => RowAction::CopySender,
                    Action::ToggleRead => RowAction::Change(mailbox::Change::Seen(mail.unread)),
                    Action::ToggleStar => {
                        RowAction::Change(mailbox::Change::Flagged(!mail.flagged))
                    }
                    Action::Move(mailbox::Folder::Trash)
                        if self.mailbox.folder() == mailbox::Folder::Trash =>
                    {
                        RowAction::ConfirmPermanentDelete
                    }
                    Action::Move(folder) if self.mailbox.folder() != folder => {
                        RowAction::Change(mailbox::Change::Move(folder))
                    }
                    _ => return Task::none(),
                };
                return self.update_row(mail.id.clone(), row_action);
            }
        };
        self.update(message)
    }

    fn update_search(&mut self, message: search::Message) -> Task<Message> {
        match message {
            search::Message::Changed(query) => {
                self.search.set_query(query);
                self.refresh_list()
            }
            search::Message::Focus => self
                .search
                .focus()
                .map(|message| Message::Search(message).into()),
            search::Message::Submit => self.open_selected(),
        }
    }

    fn update_list(&mut self, message: mailbox::Message) -> Task<Message> {
        match message {
            mailbox::Message::Changed(folder, id, change, result) => {
                let outcome =
                    self.mailbox
                        .complete_change(&self.accounts, folder, id, change, result);
                let toast = outcome
                    .error
                    .map_or_else(Task::none, |error| self.mail_action_error(error.text()));
                let reader = if outcome.reload_reader {
                    self.reader.set_open(true);
                    self.load_body()
                } else {
                    Task::none()
                };
                return Task::batch([
                    outcome.task.map(|message| Message::List(message).into()),
                    toast,
                    reader,
                ]);
            }
            mailbox::Message::RowAction(id, action) => return self.update_row(id, action),
            mailbox::Message::MenuSurface(action) => {
                return cosmic::surface::surface_task(action.map(Message::List));
            }
            mailbox::Message::ToggleThread(key) => {
                let query = self.search.query();
                let selection = self.mailbox.toggle_thread(key, query).or_else(|| {
                    self.mailbox
                        .selection_for(query, self.composer.draft_count())
                });
                return self.select(selection);
            }
            mailbox::Message::Select(id) => {
                let Some(index) = self.mailbox.message_index(&id) else {
                    return Task::none();
                };
                let task = self.select(Some(index));
                return Task::batch([task, self.open_selected()]);
            }
            mailbox::Message::Step(direction) => {
                let (selection, scroll) = self.mailbox.step_selection(
                    self.search.query(),
                    self.composer.draft_count(),
                    direction,
                );
                let task = Task::batch([
                    self.select(selection),
                    scroll.map(|message| Message::List(message).into()),
                ]);
                return if self.narrow {
                    task
                } else {
                    Task::batch([task, self.open_selected()])
                };
            }
            mailbox::Message::TurnPage(direction) => {
                let Some(scroll) = self.mailbox.turn_page(
                    self.search.query(),
                    self.composer.draft_count(),
                    direction,
                ) else {
                    return Task::none();
                };
                self.reader.set_open(false);
                return Task::batch([
                    self.select(
                        self.mailbox
                            .selection_for(self.search.query(), self.composer.draft_count()),
                    ),
                    scroll.map(|message| Message::List(message).into()),
                ]);
            }
            mailbox::Message::OpenSelected => return self.open_selected(),
            mailbox::Message::Scrolled(offset) => self.mailbox.remember_scroll(offset),
            mailbox::Message::ResumeDraft(id) => {
                return self.update(Message::Composer(composer::Message::OpenDraft(id)));
            }
            mailbox::Message::Refresh => {
                return self
                    .mailbox
                    .refresh(&self.accounts)
                    .map(|message| Message::List(message).into());
            }
            mailbox::Message::Sort(order) => {
                let scroll = self.mailbox.set_sort_order(order);
                return Task::batch([
                    self.select(
                        self.mailbox
                            .selection_for(self.search.query(), self.composer.draft_count()),
                    ),
                    scroll.map(|message| Message::List(message).into()),
                ]);
            }
            mailbox::Message::AddAccount => {
                return self.update(Message::Accounts(accounts::Message::AddOnlineOpen));
            }
            mailbox::Message::Download(
                request,
                Some(mailbox::remote::DownloadEvent::HeadersReady(batch)),
            ) => {
                if let Some(selection_removed) = self.mailbox.apply_header_batch(request, batch) {
                    let selection = self
                        .mailbox
                        .selection_for(self.search.query(), self.composer.draft_count());
                    if selection_removed && selection.is_none() {
                        self.reader.set_open(false);
                        return self.load_body();
                    }
                    return self.select(selection);
                }
            }
            mailbox::Message::Download(request, event) => {
                self.mailbox.update_download(request, event)
            }
            mailbox::Message::Cached(request, contents) => {
                if self.mailbox.finish_load(request, contents, false).is_some() {
                    return self.select(
                        self.mailbox
                            .selection_for(self.search.query(), self.composer.draft_count()),
                    );
                }
            }
            mailbox::Message::Loaded(request, contents) => {
                if self.mailbox.is_current_request(request)
                    && self.mailbox.folder() == mailbox::Folder::Inbox
                {
                    self.inbox_check_failed = !contents.failures.is_empty();
                    if self.inbox_check_failed {
                        self.inbox_retry_at =
                            tokio::time::Instant::now() + std::time::Duration::from_secs(120);
                    }
                }
                if let Some(selection_removed) =
                    self.mailbox.finish_load(request, Some(contents), true)
                {
                    let selection = self
                        .mailbox
                        .selection_for(self.search.query(), self.composer.draft_count());
                    if selection_removed && selection.is_none() {
                        self.reader.set_open(false);
                        return self.load_body();
                    }
                    return self.select(selection);
                }
            }
        }
        Task::none()
    }

    fn update_row(&mut self, id: mailbox::MailId, action: mailbox::RowAction) -> Task<Message> {
        use mailbox::RowAction;

        let Some(mail) = self.mailbox.message(&id) else {
            return self.mail_action_error(fl!("mail-unavailable"));
        };
        match action {
            RowAction::Open => {
                let task = self.select(self.mailbox.message_index(&id));
                Task::batch([task, self.open_selected()])
            }
            RowAction::Change(change) => self.change_mail(id, change),
            RowAction::ConfirmPermanentDelete => {
                if self.mailbox.folder() == mailbox::Folder::Trash {
                    self.permanent_delete = Some(id);
                }
                Task::none()
            }
            RowAction::CopySender => cosmic::iced::clipboard::write(mail.address.clone()),
            RowAction::ComposeToSender => {
                self.row_compose_request = None;
                self.composer
                    .compose_to(mail.address.clone(), Some(id.account))
                    .map(|message| Message::Composer(message).into())
            }
            RowAction::Compose(action) => {
                let Some(account) = self
                    .accounts
                    .usable_vec()
                    .into_iter()
                    .find(|account| account.id == id.account)
                else {
                    return self.mail_action_error(fl!("mail-unavailable"));
                };
                let mail = Box::new(mail.clone());
                let request = uuid::Uuid::new_v4();
                self.row_compose_request = Some(request);
                Task::perform(
                    async move {
                        let bytes = mailbox::remote::body(account, id).await?;
                        tokio::task::spawn_blocking(move || reader::ComposeDetails::parse(&bytes))
                            .await
                            .map_err(|_| mailbox::remote::Error::Fetch)
                    },
                    move |result| {
                        Message::RowComposeLoaded {
                            request,
                            action,
                            mail,
                            result,
                        }
                        .into()
                    },
                )
            }
        }
    }

    fn update_reader(&mut self, message: reader::Message) -> Task<Message> {
        match message {
            reader::Message::Wake => {}
            reader::Message::BackToList => {
                self.reader.set_open(false);
                return self
                    .mailbox
                    .restore_list_position(self.search.query(), self.composer.draft_count())
                    .map(|message| Message::List(message).into());
            }
            reader::Message::ShowRemoteImages => self.reader.set_remote_images(true),
            reader::Message::SetTheme(id, dark) => self.reader.set_theme(id, dark),
            reader::Message::SaveAttachment(request, index) => {
                return self
                    .reader
                    .save_attachment(request, index)
                    .map(|message| Message::Reader(message).into());
            }
            reader::Message::AttachmentSaved(Err(())) => {
                return self.mail_action_error(fl!("mail-save-attachment-failed"));
            }
            reader::Message::AttachmentSaved(Ok(())) => {}
            reader::Message::Retry => return self.load_body(),
            reader::Message::Loaded(request, result) => {
                self.reader
                    .finish_load(request, result, self.config.load_remote_images);
            }
            reader::Message::Reply => {
                self.row_compose_request = None;
                if let Some(mail) = self.mailbox.selected() {
                    return self
                        .composer
                        .reply(
                            mail,
                            self.reader.reply_address(mail),
                            self.reader.message_id(),
                            self.reader.forward_text(),
                        )
                        .map(|message| Message::Composer(message).into());
                }
            }
            reader::Message::Forward => {
                self.row_compose_request = None;
                if let Some(mail) = self.mailbox.selected() {
                    return self
                        .composer
                        .forward(mail, self.reader.forward_text())
                        .map(|message| Message::Composer(message).into());
                }
            }
            reader::Message::CopyAddress(address) => {
                return cosmic::iced::clipboard::write(address);
            }
            reader::Message::ComposeTo(address) => {
                let account = self.mailbox.selected().map(|mail| mail.id.account);
                return self
                    .composer
                    .compose_to(address, account)
                    .map(|message| Message::Composer(message).into());
            }
            reader::Message::ConfirmPermanentDelete => {
                if let Some(mail) = self.mailbox.selected() {
                    return self
                        .update_row(mail.id.clone(), mailbox::RowAction::ConfirmPermanentDelete);
                }
            }
            reader::Message::Change(change) => return self.change_selected(change),
        }
        Task::none()
    }

    fn open_window(&mut self) -> Task<Message> {
        if let Some(id) = self.core.main_window_id() {
            return window::gain_focus(id);
        }
        let settings = window::Settings {
            size: cosmic::iced::Size::new(1400.0, 900.0),
            min_size: Some(cosmic::iced::Size::new(360.0, 180.0)),
            decorations: false,
            transparent: true,
            exit_on_close_request: false,
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: Self::APP_ID.to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (id, open) = window::open(settings);
        self.core.set_main_window_id(Some(id));
        open.map(|_| Message::WindowOpened.into())
    }

    fn check_inbox(&mut self) -> Task<Message> {
        if self.checking_inbox || tokio::time::Instant::now() < self.inbox_retry_at {
            return Task::none();
        }
        if self.mailbox.folder() == mailbox::Folder::Inbox {
            return self
                .mailbox
                .poll_inbox(&self.accounts)
                .map(|message| Message::List(message).into());
        }
        let Ok(accounts) = self.accounts.usable() else {
            return Task::none();
        };
        if accounts.is_empty() {
            return Task::none();
        }
        self.checking_inbox = true;
        Task::perform(mailbox::remote::poll_inbox(accounts.to_vec()), |success| {
            Message::InboxChecked(success).into()
        })
    }

    fn reload_mail(&mut self) -> Task<Message> {
        let reload = self.mailbox.reload(&self.accounts);
        self.reader.set_open(false);
        Task::batch([
            reload.map(|message| Message::List(message).into()),
            self.load_body(),
            self.mailbox
                .scroll_to(0.0)
                .map(|message| Message::List(message).into()),
        ])
    }

    fn refresh_list(&mut self) -> Task<Message> {
        self.reader.set_open(false);
        let scroll = self.mailbox.reset_page();
        Task::batch([
            self.select(
                self.mailbox
                    .selection_for(self.search.query(), self.composer.draft_count()),
            ),
            scroll.map(|message| Message::List(message).into()),
        ])
    }

    fn select(&mut self, selection: Option<usize>) -> Task<Message> {
        if self.mailbox.set_selection(selection) {
            self.load_body()
        } else {
            Task::none()
        }
    }

    fn load_body(&mut self) -> Task<Message> {
        if self.core.main_window_id().is_none() {
            return Task::none();
        }
        self.reader
            .load(self.mailbox.selected(), &self.accounts)
            .map(|message| Message::Reader(message).into())
    }

    fn open_selected(&mut self) -> Task<Message> {
        let Some(mail) = self.mailbox.selected() else {
            return Task::none();
        };
        self.reader.set_open(true);
        if mail.unread {
            self.change_selected(mailbox::Change::Seen(true))
        } else {
            Task::none()
        }
    }

    fn change_selected(&mut self, change: mailbox::Change) -> Task<Message> {
        if let Some(mail) = self.mailbox.selected() {
            self.change_mail(mail.id.clone(), change)
        } else {
            Task::none()
        }
    }

    fn change_mail(&mut self, id: mailbox::MailId, change: mailbox::Change) -> Task<Message> {
        let (request, closes_reader) = self.mailbox.request_change(&self.accounts, id, change);
        let request = request.map(|message| Message::List(message).into());
        if closes_reader {
            self.reader.set_open(false);
            return Task::batch([request, self.load_body()]);
        }
        request
    }

    fn mail_action_error(&mut self, error: String) -> Task<Message> {
        self.toasts
            .push(widget::Toast::new(error))
            .map(cosmic::action::app)
    }
}
