// SPDX-License-Identifier: GPL-3.0-only

use lol_html::{RewriteStrSettings, element, rewrite_str};
use std::collections::HashMap;

pub(super) fn prepare(html: &str, images: &HashMap<String, String>) -> Result<String, String> {
    let settings = RewriteStrSettings::new()
        .append_element_content_handler(element!(
            "script, iframe, frame, object, embed, link, base, meta[http-equiv]",
            |element| {
                element.remove();
                Ok(())
            }
        ))
        .append_element_content_handler(element!("img[src]", |element| {
            if let Some(src) = element.get_attribute("src") {
                let src = src.trim();
                if let Some((scheme, id)) = src.split_once(':')
                    && scheme.eq_ignore_ascii_case("cid")
                {
                    element.remove_attribute("src");
                    if let Ok(id) = urlencoding::decode(id)
                        && let Some(image) =
                            images.get(&format!("cid:{}", id.trim_matches(['<', '>'])))
                    {
                        element.set_attribute("src", image)?;
                    }
                } else if let Some(image) = images.get(src) {
                    element.set_attribute("src", image)?;
                }
            }
            Ok(())
        }));
    rewrite_str(html, settings)
        .map_err(|error| format!("Could not prepare the email body: {error}"))
}

pub(super) fn plain_text_html(text: &str) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<!doctype html><p style="margin:8px;font-family:system-ui,sans-serif;font-size:15px;line-height:1.5;white-space:pre-wrap;overflow-wrap:anywhere">{escaped}</p>"#
    )
}
