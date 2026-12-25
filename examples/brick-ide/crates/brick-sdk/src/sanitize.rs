use crate::{BrickError, HtmlFragment};

const ALLOWED_TAGS: &[&str] = &[
    "div", "span", "section", "header", "footer", "h1", "h2", "h3", "h4", "h5", "h6", "p", "ul",
    "ol", "li", "button", "input", "select", "option", "pre", "code", "em", "strong", "table",
    "thead", "tbody", "tr", "td", "th", "template", "style", "br", "hr", "label", "textarea",
];

const DROP_WITH_CONTENT_TAGS: &[&str] = &["script", "iframe", "object", "embed"];

const ALLOWED_STYLE_EXACT: &[&str] = &[
    "color",
    "background",
    "display",
    "gap",
    "margin",
    "padding",
    "width",
    "height",
    "max-height",
    "overflow",
    "border",
    "border-radius",
    "text-align",
];

const ALLOWED_STYLE_PREFIXES: &[&str] = &["flex", "grid", "font"];

const ALPINE_DENYLIST: &[&str] = &[
    "window",
    "document",
    "eval",
    "fetch",
    "Function",
    "import",
    "globalThis",
    "self",
    "constructor",
    "ownerDocument",
];

fn is_safe_htmx_path(val: &str) -> bool {
    let trimmed = val.trim();
    trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.starts_with("/\\")
        && !trimmed.contains("://")
        && !trimmed.contains("..")
}

fn is_safe_alpine_expr(expr: &str) -> bool {
    let decoded = decode_html_entities(expr);
    for denied in ALPINE_DENYLIST {
        if contains_identifier(&decoded, denied) {
            return false;
        }
    }
    true
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '&' {
            if let Some(semi_rel) = input[i..].find(';') {
                let entity = &input[i + 1..i + semi_rel];
                let decoded_ch = if let Some(hex) =
                    entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    match entity {
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        _ => None,
                    }
                };
                if let Some(c) = decoded_ch {
                    out.push(c);
                    while let Some(&(idx, _)) = chars.peek() {
                        if idx <= i + semi_rel {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

impl HtmlFragment {
    /// Sanitizes an HTML fragment for safe insertion into the shell webview.
    pub fn sanitize(fragment: HtmlFragment) -> Result<HtmlFragment, BrickError> {
        let (clean, _) = Self::sanitize_with_report(fragment)?;
        Ok(clean)
    }

    /// Sanitizes an HTML fragment and returns `(sanitized_fragment, removed_items)`.
    pub fn sanitize_with_report(
        fragment: HtmlFragment,
    ) -> Result<(HtmlFragment, Vec<String>), BrickError> {
        let input = fragment.html();
        let mut out = String::with_capacity(input.len());
        let mut removed = Vec::new();
        let mut pos = 0;

        while pos < input.len() {
            let Some(rel_lt) = input[pos..].find('<') else {
                out.push_str(&input[pos..]);
                break;
            };
            let lt = pos + rel_lt;
            out.push_str(&input[pos..lt]);

            if input[lt..].starts_with("<!--") {
                if let Some(end) = input[lt + 4..].find("-->") {
                    pos = lt + 4 + end + 3;
                } else {
                    pos = input.len();
                }
                removed.push("comment".to_string());
                continue;
            }

            let Some(gt_rel) = find_tag_end(&input[lt + 1..]) else {
                removed.push("unclosed-tag".to_string());
                break;
            };
            let gt = lt + 1 + gt_rel;
            let raw_tag = &input[lt + 1..gt];
            pos = gt + 1;

            let trimmed = raw_tag.trim();
            if trimmed.is_empty() {
                continue;
            }

            if let Some(rest) = trimmed.strip_prefix('/') {
                let tag_name = rest.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if is_allowed_tag(&tag_name) {
                    out.push_str("</");
                    out.push_str(&tag_name);
                    out.push('>');
                } else {
                    removed.push(format!("tag:{tag_name}"));
                }
                continue;
            }

            let self_closing = trimmed.ends_with('/');
            let tag_body = if self_closing {
                trimmed[..trimmed.len() - 1].trim_end()
            } else {
                trimmed
            };

            let (tag_name_raw, attr_str) = split_tag_name_and_attrs(tag_body);
            let tag_name = tag_name_raw.to_ascii_lowercase();

            if DROP_WITH_CONTENT_TAGS.contains(&tag_name.as_str()) {
                removed.push(format!("tag:{tag_name}"));
                if !self_closing {
                    let close_pat = format!("</{tag_name}");
                    if let Some(close_rel) = find_case_insensitive(&input[pos..], &close_pat) {
                        let after_close = pos + close_rel + close_pat.len();
                        if let Some(close_gt) = input[after_close..].find('>') {
                            pos = after_close + close_gt + 1;
                        } else {
                            pos = input.len();
                        }
                    } else {
                        pos = input.len();
                    }
                }
                continue;
            }

            if !is_allowed_tag(&tag_name) {
                removed.push(format!("tag:{tag_name}"));
                continue;
            }

            let sanitized_attrs = sanitize_attributes(attr_str, &mut removed);
            out.push('<');
            out.push_str(&tag_name);
            for (name, val) in sanitized_attrs {
                out.push(' ');
                out.push_str(&name);
                if let Some(v) = val {
                    out.push_str("=\"");
                    out.push_str(&escape_attr_value(&v));
                    out.push('"');
                }
            }
            if self_closing {
                out.push_str(" /");
            }
            out.push('>');

            if !self_closing && (tag_name == "style" || tag_name == "textarea") {
                let close_pat = format!("</{tag_name}");
                let (raw_body, next_pos) =
                    if let Some(close_rel) = find_case_insensitive(&input[pos..], &close_pat) {
                        let body = &input[pos..pos + close_rel];
                        let after_close = pos + close_rel + close_pat.len();
                        let end = input[after_close..]
                            .find('>')
                            .map(|g| after_close + g + 1)
                            .unwrap_or(input.len());
                        (body, end)
                    } else {
                        (&input[pos..], input.len())
                    };
                pos = next_pos;
                if tag_name == "style" {
                    let lower_body = raw_body.to_ascii_lowercase();
                    if lower_body.contains("url(") || lower_body.contains("expression(") {
                        removed.push("style:unsafe-css".to_string());
                    } else {
                        out.push_str(raw_body);
                    }
                } else {
                    out.push_str(&raw_body.replace('<', "&lt;").replace('>', "&gt;"));
                }
                out.push_str("</");
                out.push_str(&tag_name);
                out.push('>');
            }
        }

        Ok((HtmlFragment::new(out), removed))
    }
}

fn is_allowed_tag(tag: &str) -> bool {
    ALLOWED_TAGS.contains(&tag)
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (idx, ch) in s.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(idx),
            None => {}
        }
    }
    None
}

fn find_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = needle.to_ascii_lowercase();
    h_lower.find(&n_lower)
}

fn split_tag_name_and_attrs(body: &str) -> (&str, &str) {
    match body.find(char::is_whitespace) {
        Some(idx) => (&body[..idx], body[idx..].trim_start()),
        None => (body, ""),
    }
}

fn sanitize_attributes(attr_str: &str, removed: &mut Vec<String>) -> Vec<(String, Option<String>)> {
    let mut kept = Vec::new();
    let mut rest = attr_str.trim_start();

    while !rest.is_empty() {
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();

        let value = if let Some(after_eq) = rest.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            if let Some(q) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let inner = &after_eq[1..];
                if let Some(end_q) = inner.find(q) {
                    let v = &inner[..end_q];
                    rest = inner[end_q + 1..].trim_start();
                    Some(v.to_string())
                } else {
                    rest = "";
                    Some(inner.to_string())
                }
            } else {
                let val_end = after_eq.find(char::is_whitespace).unwrap_or(after_eq.len());
                let v = &after_eq[..val_end];
                rest = after_eq[val_end..].trim_start();
                Some(v.to_string())
            }
        } else {
            None
        };

        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();

        if lower.starts_with("on") {
            removed.push(format!("attr:{lower}"));
            continue;
        }

        if lower == "style" {
            if let Some(v) = value {
                let filtered = sanitize_style(&v, removed);
                if !filtered.is_empty() {
                    kept.push((lower, Some(filtered)));
                }
            }
            continue;
        }

        if lower.starts_with("hx-") {
            if lower.starts_with("hx-on") {
                removed.push(format!("attr:{lower}"));
            } else if matches!(
                lower.as_str(),
                "hx-get" | "hx-post" | "hx-put" | "hx-patch" | "hx-delete" | "hx-ws" | "hx-sse"
            ) {
                match value {
                    Some(ref v) if is_safe_htmx_path(v) => kept.push((lower, Some(v.clone()))),
                    _ => removed.push(format!("attr:{lower}")),
                }
            } else {
                kept.push((lower, value));
            }
            continue;
        }

        if lower.starts_with("x-on:") || lower.starts_with('@') {
            match value {
                Some(ref v) if is_safe_alpine_expr(v) => kept.push((lower, Some(v.clone()))),
                _ => removed.push(format!("attr:{lower}")),
            }
            continue;
        }

        if matches!(
            lower.as_str(),
            "id" | "class"
                | "type"
                | "value"
                | "placeholder"
                | "title"
                | "x-data"
                | "x-show"
                | "x-text"
                | "x-model"
                | "x-for"
                | "x-if"
                | "x-init"
                | "disabled"
                | "checked"
                | "selected"
                | "name"
                | "rows"
                | "cols"
                | "readonly"
                | "role"
                | "tabindex"
        ) || lower.starts_with("aria-")
            || lower.starts_with("data-")
        {
            kept.push((lower, value));
        } else {
            removed.push(format!("attr:{lower}"));
        }
    }

    kept
}

fn sanitize_style(style: &str, removed: &mut Vec<String>) -> String {
    let mut kept = Vec::new();
    for decl in style.split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let Some((prop_raw, val_raw)) = decl.split_once(':') else {
            removed.push(format!("style:{decl}"));
            continue;
        };
        let prop = prop_raw.trim().to_ascii_lowercase();
        let val = val_raw.trim();
        let val_lower = val.to_ascii_lowercase();

        let prop_allowed = ALLOWED_STYLE_EXACT.contains(&prop.as_str())
            || ALLOWED_STYLE_PREFIXES.iter().any(|p| prop.starts_with(p));
        let val_safe = !val_lower.contains("url(") && !val_lower.contains("expression(");

        if prop_allowed && val_safe {
            kept.push(format!("{prop}: {val}"));
        } else {
            removed.push(format!("style:{prop}"));
        }
    }
    kept.join("; ")
}

fn contains_identifier(haystack: &str, ident: &str) -> bool {
    let mut start = 0;
    while let Some(idx) = haystack[start..].find(ident) {
        let abs = start + idx;
        let before_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let after = abs + ident.len();
        let after_ok = after >= haystack.len()
            || !haystack[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if before_ok && after_ok {
            return true;
        }
        start = abs + ident.len();
    }
    false
}

fn escape_attr_value(val: &str) -> String {
    val.replace('"', "&quot;")
}
