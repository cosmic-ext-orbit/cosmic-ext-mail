// SPDX-License-Identifier: GPL-3.0-only

use lol_html::{RewriteStrSettings, element, html_content::ContentType, rewrite_str, text};

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Foreground,
    Background,
}

pub(crate) fn adapt(html: &str) -> String {
    let mut style = String::new();
    let settings = RewriteStrSettings::new()
        .append_element_content_handler(element!("*", |element| {
            if let Some(value) = element.get_attribute("style") {
                element.set_attribute("style", &transform(&value))?;
            }
            if let Some(value) = element.get_attribute("bgcolor") {
                element.set_attribute("bgcolor", &adapt_value(&value, Role::Background))?;
            }
            let tag = element.tag_name();
            let foreground = match tag.as_str() {
                "font" => "color",
                "body" => "text",
                _ => return Ok(()),
            };
            if let Some(value) = element.get_attribute(foreground) {
                element.set_attribute(foreground, &adapt_value(&value, Role::Foreground))?;
            }
            Ok(())
        }))
        .append_element_content_handler(text!("style", move |chunk| {
            style.push_str(chunk.as_str());
            if chunk.last_in_text_node() {
                let adapted = transform(&std::mem::take(&mut style));
                chunk.replace(&adapted, ContentType::Html);
            } else {
                chunk.remove();
            }
            Ok(())
        }));
    rewrite_str(html, settings).unwrap_or_else(|_| html.to_owned())
}

fn role_for(property: &str) -> Option<Role> {
    if property.eq_ignore_ascii_case("color") {
        Some(Role::Foreground)
    } else if property.eq_ignore_ascii_case("background-color")
        || property.eq_ignore_ascii_case("background")
    {
        Some(Role::Background)
    } else {
        None
    }
}

fn transform(css: &str) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut index = 0;
    let mut boundary = true;
    while index < css.len() {
        let character = css[index..].chars().next().unwrap_or_default();
        if boundary && (character.is_ascii_alphabetic() || character == '-') {
            let start = index;
            let mut end = index;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-') {
                end += 1;
            }
            let mut colon = end;
            while colon < bytes.len() && bytes[colon].is_ascii_whitespace() {
                colon += 1;
            }
            if colon < bytes.len()
                && bytes[colon] == b':'
                && let Some(role) = role_for(&css[start..end])
            {
                let value_start = colon + 1;
                let value_end = value_end(css, value_start);
                out.push_str(&css[start..value_start]);
                out.push_str(&adapt_value(&css[value_start..value_end], role));
                index = value_end;
            } else {
                out.push_str(&css[start..end]);
                index = end;
            }
            boundary = false;
            continue;
        }
        out.push(character);
        index += character.len_utf8();
        boundary = matches!(character, '{' | ';') || (boundary && character.is_whitespace());
    }
    out
}

fn value_end(css: &str, start: usize) -> usize {
    let mut depth = 0usize;
    let mut quote = None;
    for (offset, character) in css[start..].char_indices() {
        match (quote, character) {
            (Some(open), character) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ';' | '}') if depth == 0 => return start + offset,
            _ => {}
        }
    }
    css.len()
}

fn adapt_value(value: &str, role: Role) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut index = 0;
    while index < value.len() {
        let rest = &value[index..];
        let character = rest.chars().next().unwrap_or_default();
        if character == '#' {
            let digits = rest[1..]
                .bytes()
                .take_while(u8::is_ascii_hexdigit)
                .count();
            if let Some(color) = parse_hex(&rest[1..=digits]) {
                out.push_str(&adjust(color, role));
                index += 1 + digits;
                continue;
            }
        } else if character == '"' || character == '\'' {
            let close = rest[1..].find(character).map_or(rest.len(), |at| at + 2);
            out.push_str(&rest[..close]);
            index += close;
            continue;
        } else if character.is_ascii_alphabetic() {
            let length = rest
                .bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
                .count();
            let ident = &rest[..length];
            if bytes.get(index + length) == Some(&b'(') {
                let close = rest.find(')').map_or(rest.len(), |at| at + 1);
                let call = &rest[..close];
                let color = (ident.eq_ignore_ascii_case("rgb") || ident.eq_ignore_ascii_case("rgba"))
                    .then(|| parse_rgb(&call[length + 1..call.len().saturating_sub(1)]))
                    .flatten();
                match color {
                    Some(color) => out.push_str(&adjust(color, role)),
                    None => out.push_str(call),
                }
                index += close;
                continue;
            }
            if let Some(color) = named(ident) {
                out.push_str(&adjust(color, role));
            } else {
                out.push_str(ident);
            }
            index += length;
            continue;
        }
        out.push(character);
        index += character.len_utf8();
    }
    out
}

type Rgba = (u8, u8, u8, f32);

fn parse_hex(digits: &str) -> Option<Rgba> {
    let value = |text: &str| u8::from_str_radix(text, 16).ok();
    let double = |at: usize| value(&digits[at..=at]).map(|nibble| nibble * 17);
    match digits.len() {
        3 => Some((double(0)?, double(1)?, double(2)?, 1.0)),
        4 => Some((
            double(0)?,
            double(1)?,
            double(2)?,
            f32::from(double(3)?) / 255.0,
        )),
        6 => Some((value(&digits[0..2])?, value(&digits[2..4])?, value(&digits[4..6])?, 1.0)),
        8 => Some((
            value(&digits[0..2])?,
            value(&digits[2..4])?,
            value(&digits[4..6])?,
            f32::from(value(&digits[6..8])?) / 255.0,
        )),
        _ => None,
    }
}

fn parse_rgb(arguments: &str) -> Option<Rgba> {
    let mut parts = arguments
        .split(|character: char| character == ',' || character == '/' || character.is_whitespace())
        .filter(|part| !part.is_empty());
    let mut channel = || -> Option<u8> {
        let part = parts.next()?;
        let number = match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().ok()? * 2.55,
            None => part.parse::<f32>().ok()?,
        };
        Some(number.round().clamp(0.0, 255.0) as u8)
    };
    let (red, green, blue) = (channel()?, channel()?, channel()?);
    let alpha = match parts.next() {
        None => 1.0,
        Some(part) => match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().ok()? / 100.0,
            None => part.parse::<f32>().ok()?,
        },
    };
    Some((red, green, blue, alpha.clamp(0.0, 1.0)))
}

fn named(name: &str) -> Option<Rgba> {
    let (red, green, blue) = match name.to_ascii_lowercase().as_str() {
        "white" => (255, 255, 255),
        "black" => (0, 0, 0),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "navy" => (0, 0, 128),
        "maroon" => (128, 0, 0),
        "teal" => (0, 128, 128),
        "aqua" | "cyan" => (0, 255, 255),
        "lime" => (0, 255, 0),
        "fuchsia" | "magenta" => (255, 0, 255),
        "olive" => (128, 128, 0),
        "whitesmoke" => (245, 245, 245),
        "gainsboro" => (220, 220, 220),
        "ivory" => (255, 255, 240),
        "beige" => (245, 245, 220),
        "lightyellow" => (255, 255, 224),
        "lightblue" => (173, 216, 230),
        "pink" => (255, 192, 203),
        "brown" => (165, 42, 42),
        _ => return None,
    };
    Some((red, green, blue, 1.0))
}

fn adjust((red, green, blue, alpha): Rgba, role: Role) -> String {
    let (hue, saturation, lightness) = to_hsl(red, green, blue);
    let lightness = match role {
        Role::Background if lightness > 0.5 => 0.09 + (1.0 - lightness) * 0.4,
        Role::Foreground if lightness < 0.5 => 0.97 - lightness * 0.5,
        _ => lightness,
    };
    let (red, green, blue) = from_hsl(hue, saturation, lightness);
    if alpha < 1.0 {
        format!("rgba({red},{green},{blue},{alpha:.3})")
    } else {
        format!("#{red:02x}{green:02x}{blue:02x}")
    }
}

fn to_hsl(red: u8, green: u8, blue: u8) -> (f32, f32, f32) {
    let (red, green, blue) = (
        f32::from(red) / 255.0,
        f32::from(green) / 255.0,
        f32::from(blue) / 255.0,
    );
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    if delta == 0.0 {
        return (0.0, 0.0, lightness);
    }
    let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == red {
        ((green - blue) / delta).rem_euclid(6.0)
    } else if max == green {
        (blue - red) / delta + 2.0
    } else {
        (red - green) / delta + 4.0
    };
    (hue * 60.0, saturation, lightness)
}

fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> (u8, u8, u8) {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (red, green, blue) = match sector as u8 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let offset = lightness - chroma / 2.0;
    let channel = |value: f32| ((value + offset) * 255.0).round().clamp(0.0, 255.0) as u8;
    (channel(red), channel(green), channel(blue))
}
