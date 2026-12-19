// SPDX-License-Identifier: GPL-3.0-only

use super::EmailView;
use cosmic::iced::advanced::image::{self, FilterMethod, Renderer as _};
use cosmic::iced::advanced::{
    Clipboard, Layout, Shell, clipboard, layout, renderer,
    widget::{Tree, Widget},
};
use cosmic::iced::{Event, Length, Rectangle, Size, keyboard, mouse, window};
use cosmic::{Renderer, Theme};
use cursor_icon::CursorIcon;

pub(super) enum Appearance {
    Fixed,
    Themed(Option<bool>),
}

pub(super) struct Pane<'a> {
    pub(super) preview: &'a EmailView,
    pub(super) appearance: Appearance,
}

const LINE_SCROLL: f32 = 76.0;
const CLICK_SLOP: f32 = 4.0;
const MULTI_CLICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

fn word_range(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let class = |character: char| {
        if character.is_alphanumeric() || character == '_' {
            0
        } else if character.is_whitespace() {
            1
        } else {
            2
        }
    };
    let target = text[offset..]
        .chars()
        .next()
        .or_else(|| text[..offset].chars().next_back());
    let Some(target) = target.map(class) else {
        return (offset, offset);
    };
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|&(_, character)| class(character) == target)
        .last()
        .map_or(offset, |(index, _)| index);
    let end = text[offset..]
        .char_indices()
        .find(|&(_, character)| class(character) != target)
        .map_or(text.len(), |(index, _)| offset + index);
    (start, end)
}

impl<Message> Widget<Message, Theme, Renderer> for Pane<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(Length::Fill, Length::Fill, Size::ZERO))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Appearance::Themed(dark_override) = self.appearance {
            self.preview
                .set_dark_mode(dark_override.unwrap_or(theme.cosmic().is_dark));
        }
        let scale = style.scale_factor as f32;
        if self.preview.scale.replace(scale) != scale {
            self.preview.wake.wake();
        }
        let bounds = layout.bounds();
        if let Some(frame) = self.preview.state.borrow().frame.as_ref()
            && let Some(clip) = bounds.intersection(viewport)
        {
            let (frame_width, frame_height) = self.preview.frame_size();
            let snap = |value: f32| (value * scale).round() / scale;
            let bounds = Rectangle {
                x: snap(bounds.x),
                y: snap(bounds.y),
                width: frame_width as f32 / scale,
                height: frame_height as f32 / scale,
            };
            let mut image = image::Image::new(frame.handle().clone());
            image.filter_method = FilterMethod::Nearest;
            if matches!(self.appearance, Appearance::Themed(_)) {
                let [_, _, bottom_right, bottom_left] = theme.cosmic().corner_radii.radius_s;
                image.border_radius = match renderer {
                    Renderer::Primary(_) => [bottom_right, bottom_left, 0.0, 0.0],
                    Renderer::Secondary(_) => [0.0, 0.0, bottom_right, bottom_left],
                }
                .into();
            }
            renderer.draw_image(image, bounds, clip);
        }
    }

    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let preview = self.preview;
        let bounds = layout.bounds();
        let inside = cursor.is_over(bounds);
        let point = cursor
            .position_from(bounds.position())
            .map(|position| (position.x, position.y));
        let mut handled = false;

        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                preview.update_frame(bounds, renderer);
                return;
            }
            Event::Window(window::Event::Unfocused) => preview.focused.set(false),
            Event::Mouse(mouse::Event::CursorMoved { .. }) if inside || preview.dragging.get() => {
                if let Some((x, y)) = point {
                    handled = preview.pointer_moved(x, y);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                preview.focused.set(inside);
                if inside && let Some((x, y)) = point {
                    handled = preview.pointer_pressed(x, y);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if preview.dragging.replace(false) =>
            {
                if let (Some((x, y)), Some((press_x, press_y))) =
                    (point, preview.press_point.take())
                    && (x - press_x).abs() < CLICK_SLOP
                    && (y - press_y).abs() < CLICK_SLOP
                {
                    preview.open_link_at(x, y);
                }
                handled = true;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if inside => {
                let (x, y) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * LINE_SCROLL, y * LINE_SCROLL),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                handled = preview.scrolled(x, y);
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if preview.focused.get()
                    && modifiers.control()
                    && key.as_ref() == keyboard::Key::Character("c") =>
            {
                if let Some(text) = preview.selected_text() {
                    clipboard.write(clipboard::Kind::Standard, text);
                    handled = true;
                }
            }
            _ => {}
        }

        if handled {
            shell.capture_event();
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        match self.preview.cursor.get() {
            CursorIcon::Text | CursorIcon::VerticalText => mouse::Interaction::Text,
            CursorIcon::Pointer => mouse::Interaction::Pointer,
            _ => mouse::Interaction::Idle,
        }
    }
}

impl EmailView {
    fn pointer_moved(&self, x: f32, y: f32) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(doc) = state.doc.as_mut() else {
            return false;
        };
        let hover_changed = doc.set_hover_to(x, y);
        self.cursor
            .set(doc.get_cursor().unwrap_or(CursorIcon::Default));
        let mut changed = hover_changed;
        if self.dragging.get()
            && let Some((anchor_node, anchor_offset)) = self.selection_anchor.get()
            && let Some((node, offset)) = doc.find_text_position(x, y)
        {
            doc.set_text_selection(anchor_node, anchor_offset, node, offset);
            changed = true;
        }
        drop(state);
        if changed {
            self.request_paint();
        }
        changed
    }

    fn pointer_pressed(&self, x: f32, y: f32) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(doc) = state.doc.as_mut() else {
            return false;
        };
        self.dragging.set(true);
        self.press_point.set(Some((x, y)));
        let position = doc.find_text_position(x, y);
        self.selection_anchor.set(position);
        let now = std::time::Instant::now();
        let clicks = match self.last_click.get() {
            Some((time, last_x, last_y, count))
                if now.duration_since(time) < MULTI_CLICK_INTERVAL
                    && (x - last_x).abs() < CLICK_SLOP
                    && (y - last_y).abs() < CLICK_SLOP =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last_click.set(Some((now, x, y, clicks)));
        if let Some((node, offset)) = position {
            let range = (clicks > 1)
                .then(|| {
                    let text = &doc
                        .get_node(node)?
                        .element_data()?
                        .inline_layout_data
                        .as_ref()?
                        .text;
                    Some(if clicks == 2 {
                        word_range(text, offset)
                    } else {
                        (0, text.len())
                    })
                })
                .flatten();
            match range {
                Some((start, end)) => {
                    self.selection_anchor.set(Some((node, start)));
                    doc.set_text_selection(node, start, node, end);
                }
                None => doc.set_text_selection(node, offset, node, offset),
            }
        }
        drop(state);
        self.request_paint();
        true
    }

    fn scrolled(&self, x: f32, y: f32) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(doc) = state.doc.as_mut() else {
            return false;
        };
        let changed = doc.scroll_viewport_by_has_changed(f64::from(x), f64::from(y));
        drop(state);
        if changed {
            self.request_paint();
        }
        changed
    }

    fn frame_size(&self) -> (u32, u32) {
        let (width, height, _) = self.state.borrow().layout;
        (width.max(1), height.max(1))
    }

    fn open_link_at(&self, x: f32, y: f32) {
        let state = self.state.borrow();
        let Some(doc) = state.doc.as_ref() else {
            return;
        };
        let mut node = doc.hit(x, y).and_then(|hit| doc.get_node(hit.node_id));
        while let Some(current) = node {
            if current
                .element_data()
                .is_some_and(|element| element.is_link())
            {
                let href = current
                    .attrs()
                    .and_then(|attrs| attrs.iter().find(|attr| &*attr.name.local == "href"))
                    .map(|attr| attr.value.as_str());
                if let Some(url) = href.and_then(|href| url::Url::parse(href.trim()).ok())
                    && matches!(url.scheme(), "http" | "https" | "mailto")
                {
                    let _ = open::that_detached(url.as_str());
                }
                return;
            }
            node = current.parent.and_then(|id| doc.get_node(id));
        }
    }

    fn selected_text(&self) -> Option<String> {
        self.state
            .borrow()
            .doc
            .as_ref()
            .and_then(|doc| doc.get_selected_text())
            .filter(|text| !text.is_empty())
    }
}
