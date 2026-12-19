// SPDX-License-Identifier: GPL-3.0-only

mod net;
mod pane;

use super::{EmailBody, PreparedEmail};
use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentConfig, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;
use cosmic::iced::advanced::image::{self, Renderer as _};
use cosmic::iced::{Rectangle, Subscription, futures};
use cosmic::{Element, Renderer};
use net::{MailNet, WakeSignal};
use pane::Pane;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const READER_STYLES: &str = "
    body > :is(div, main, section):not([align]),
    table:not(table table, [align]) {
        margin-inline: auto;
    }
    td:not([hidden]),
    th:not([hidden]) {
        display: table-cell !important;
    }
";

const DARK_READER_STYLES: &str = "
    html {
        color-scheme: dark;
        background-color: #18181b;
        color: #f7f7f8;
    }
    html a:is(:link, :visited, :any-link) { color: #8ab4f8; }
";

const LIGHT_BACKGROUND: [u8; 3] = [255, 255, 255];
const DARK_BACKGROUND: [u8; 3] = [0x18, 0x18, 0x1b];

struct State {
    html: Arc<str>,
    remote_images: bool,
    dark: bool,
    doc: Option<HtmlDocument>,
    renderer: Option<VelloCpuImageRenderer>,
    buffer: Vec<u8>,
    layout: (u32, u32, f32),
    needs_paint: bool,
    frame: Option<image::Allocation>,
    started: Instant,
}

pub struct EmailView {
    state: RefCell<State>,
    wake: WakeSignal,
    resource_loaded: Arc<AtomicBool>,
    scale: Cell<f32>,
    focused: Cell<bool>,
    dragging: Cell<bool>,
    selection_anchor: Cell<Option<(blitz_dom::NodeId, usize)>>,
    press_point: Cell<Option<(f32, f32)>>,
    last_click: Cell<Option<(Instant, f32, f32, u8)>>,
    cursor: Cell<cursor_icon::CursorIcon>,
}

impl EmailView {
    pub fn new(body: EmailBody<'_>) -> Result<Self, String> {
        Self::new_with_remote_images(body, false)
    }

    pub fn new_with_remote_images(
        body: EmailBody<'_>,
        remote_images: bool,
    ) -> Result<Self, String> {
        Self::new_with_appearance(body, remote_images, false)
    }

    pub fn new_with_appearance(
        body: EmailBody<'_>,
        remote_images: bool,
        dark_mode: bool,
    ) -> Result<Self, String> {
        Self::from_prepared(body.prepare()?, remote_images, dark_mode)
    }

    pub fn from_prepared(
        body: PreparedEmail,
        remote_images: bool,
        dark_mode: bool,
    ) -> Result<Self, String> {
        let PreparedEmail(html) = body;
        Ok(Self {
            state: RefCell::new(State {
                html,
                remote_images,
                dark: dark_mode,
                doc: None,
                renderer: None,
                buffer: Vec::new(),
                layout: (0, 0, 0.0),
                needs_paint: true,
                frame: None,
                started: Instant::now(),
            }),
            wake: WakeSignal::default(),
            resource_loaded: Arc::new(AtomicBool::new(false)),
            scale: Cell::new(1.0),
            focused: Cell::new(false),
            dragging: Cell::new(false),
            selection_anchor: Cell::new(None),
            press_point: Cell::new(None),
            last_click: Cell::new(None),
            cursor: Cell::new(cursor_icon::CursorIcon::Default),
        })
    }

    pub fn set_body(&mut self, body: EmailBody<'_>) -> Result<(), String> {
        self.set_body_with_remote_images(body, false)
    }

    pub fn set_body_with_remote_images(
        &mut self,
        body: EmailBody<'_>,
        remote_images: bool,
    ) -> Result<(), String> {
        self.set_prepared(body.prepare()?, remote_images);
        Ok(())
    }

    pub fn set_prepared(&mut self, body: PreparedEmail, remote_images: bool) {
        let PreparedEmail(html) = body;
        {
            let mut state = self.state.borrow_mut();
            state.html = html;
            state.remote_images = remote_images;
        }
        self.invalidate_document();
    }

    fn set_dark_mode(&self, enabled: bool) {
        let changed = {
            let mut state = self.state.borrow_mut();
            let changed = state.dark != enabled;
            state.dark = enabled;
            changed
        };
        if changed {
            self.invalidate_document();
        }
    }

    pub fn show_remote_images(&mut self) {
        self.set_remote_images(true);
    }

    pub fn set_remote_images(&mut self, enabled: bool) {
        let changed = {
            let mut state = self.state.borrow_mut();
            let changed = state.remote_images != enabled;
            state.remote_images = enabled;
            changed
        };
        if changed {
            self.invalidate_document();
        }
    }

    pub fn remote_images_enabled(&self) -> bool {
        self.state.borrow().remote_images
    }

    fn invalidate_document(&self) {
        let mut state = self.state.borrow_mut();
        state.doc = None;
        state.frame = None;
        state.needs_paint = true;
        drop(state);
        self.dragging.set(false);
        self.selection_anchor.set(None);
        self.wake.wake();
    }

    pub fn view<Message>(&self) -> Element<'_, Message> {
        Element::new(Pane {
            preview: self,
            appearance: pane::Appearance::Fixed,
        })
    }

    pub fn view_themed<Message>(&self, dark_override: Option<bool>) -> Element<'_, Message> {
        Element::new(Pane {
            preview: self,
            appearance: pane::Appearance::Themed(dark_override),
        })
    }

    pub fn subscription(&self) -> Subscription<()> {
        Subscription::run_with(self.wake.clone(), |wake| {
            futures::stream::unfold(wake.clone(), |wake| async move {
                wake.notified().await;
                Some(((), wake))
            })
        })
    }

    fn build_document(&self, state: &State, width: u32, height: u32, scale: f32) -> HtmlDocument {
        let mut stylesheets = vec![
            UserAgentStylesheet::default_sheet(),
            UserAgentStylesheet::parse(READER_STYLES),
        ];
        let scheme = if state.dark {
            stylesheets.push(UserAgentStylesheet::parse(DARK_READER_STYLES));
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let html: std::borrow::Cow<'_, str> = if state.dark {
            super::dark::adapt(&state.html).into()
        } else {
            (&*state.html).into()
        };
        let net = MailNet::shared(
            state.remote_images,
            self.wake.clone(),
            self.resource_loaded.clone(),
        );
        HtmlDocument::from_html(
            &html,
            DocumentConfig {
                viewport: Some(Viewport::new(width, height, scale, scheme)),
                base_url: Some("http://cosmic-mail.invalid/".to_owned()),
                ua_stylesheets: stylesheets,
                net_provider: Some(net),
                ..Default::default()
            },
        )
    }

    fn update_frame(&self, bounds: Rectangle, renderer: &Renderer) {
        let scale = self.scale.get();
        let width = (bounds.width * scale).round().max(1.0) as u32;
        let height = (bounds.height * scale).round().max(1.0) as u32;
        let mut state = self.state.borrow_mut();
        let state = &mut *state;

        if state.doc.is_none() {
            let doc = self.build_document(state, width, height, scale);
            state.doc = Some(doc);
            state.layout = (width, height, scale);
            state.needs_paint = true;
        }
        if state.layout != (width, height, scale) {
            let scheme = if state.dark {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            };
            if let Some(doc) = state.doc.as_mut() {
                doc.set_viewport(Viewport::new(width, height, scale, scheme));
            }
            state.layout = (width, height, scale);
            state.needs_paint = true;
        }
        if self.resource_loaded.swap(false, Ordering::AcqRel) {
            state.needs_paint = true;
        }
        if !state.needs_paint {
            return;
        }
        state.needs_paint = false;

        let Some(doc) = state.doc.as_mut() else {
            return;
        };
        doc.resolve_frame(Timestamp::from_duration(state.started.elapsed()));

        let image_renderer = state
            .renderer
            .get_or_insert_with(|| VelloCpuImageRenderer::new(width, height));
        image_renderer.resize(width, height);
        state.buffer.resize(width as usize * height as usize * 4, 0);
        state.buffer.fill(0);
        image_renderer.render(
            |scene| blitz_paint::paint_scene(scene, doc, 1.0, width, height, 0, 0),
            &mut state.buffer,
        );

        let [r, g, b] = if state.dark {
            DARK_BACKGROUND
        } else {
            LIGHT_BACKGROUND
        };
        for pixel in state.buffer.chunks_exact_mut(4) {
            let behind = u16::from(255 - pixel[3]);
            pixel[0] = pixel[0].saturating_add(((u16::from(r) * behind) / 255) as u8);
            pixel[1] = pixel[1].saturating_add(((u16::from(g) * behind) / 255) as u8);
            pixel[2] = pixel[2].saturating_add(((u16::from(b) * behind) / 255) as u8);
            pixel[3] = 255;
        }

        let handle = image::Handle::from_rgba(width, height, state.buffer.clone());
        if let Ok(allocation) = renderer.load_image(&handle) {
            state.frame = Some(allocation);
        }
    }

    fn request_paint(&self) {
        self.state.borrow_mut().needs_paint = true;
    }
}
