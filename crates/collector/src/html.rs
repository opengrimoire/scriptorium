//! Reads the few parts of a page that a script needs. It is not a browser: it runs nothing and builds no tree.

use std::iter;

use crate::http::Fields;

/// Longest name of a character, for example `hellip`.
const LONGEST_NAME: usize = 10;

/// One tag of a page, with what is after its name.
#[derive(Clone, Copy, Debug)]
pub struct Tag<'a> {
    inside: &'a str,
    /// The page after the tag.
    pub after: &'a str,
}

impl<'a> Tag<'a> {
    /// Returns an attribute with its characters decoded. One without a value is empty.
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<String> {
        attributes(self.inside)
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, value)| decode(value))
    }

    /// Returns the page from this tag to the next closing tag of a name.
    #[must_use]
    pub fn content(&self, name: &str) -> &'a str {
        let end = format!("</{name}>");
        self.after
            .find(&end)
            .map_or(self.after, |place| &self.after[..place])
    }
}

/// Finds the opening tags with a name, in small letters.
pub fn tags<'a>(page: &'a str, name: &str) -> impl Iterator<Item = Tag<'a>> {
    let start = format!("<{name}");
    let mut rest = page;
    iter::from_fn(move || {
        loop {
            let place = rest.find(&start)?;
            let inside = &rest[place + start.len()..];
            rest = inside;
            // `<t` also starts `<td` and `<table`.
            if !inside.starts_with(|next: char| next.is_ascii_whitespace() || "/>".contains(next)) {
                continue;
            }
            let end = end_of_tag(inside)?;
            rest = &inside[end + 1..];
            return Some(Tag {
                inside: &inside[..end],
                after: rest,
            });
        }
    })
}

/// A part of a page.
#[derive(Clone, Debug)]
pub enum Piece<'a> {
    /// Words between two tags, not decoded.
    Words(&'a str),
    /// An opening tag, with its name in small letters.
    Start(String, Tag<'a>),
    /// A closing tag, with its name in small letters.
    End(String),
}

/// Divides a page into its tags and its words. Comments are left out, and a sign that starts no tag is a word.
pub fn pieces(page: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = page;
    iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            let Some(after) = rest.strip_prefix('<') else {
                let (words, next) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
                rest = next;
                return Some(Piece::Words(words));
            };
            if let Some(comment) = after.strip_prefix("!--") {
                rest = comment.split_once("-->").map_or("", |(_, next)| next);
                continue;
            }
            let (inside, closes) = match after.strip_prefix('/') {
                Some(inside) => (inside, true),
                None => (after, false),
            };
            let is_tag = inside.starts_with(|next: char| next.is_ascii_alphabetic());
            // A browser also reads nothing in a closing tag with a damaged name.
            if !is_tag && !after.starts_with(['!', '?', '/']) {
                rest = after;
                return Some(Piece::Words("<"));
            }
            let Some(end) = end_of_tag(inside) else {
                rest = "";
                continue;
            };
            rest = &inside[end + 1..];
            if !is_tag {
                continue;
            }
            let inside = &inside[..end];
            let (name, inside) = inside.split_at(
                inside
                    .find(|next: char| next.is_ascii_whitespace() || next == '/')
                    .unwrap_or(inside.len()),
            );
            let name = name.to_ascii_lowercase();
            return Some(if closes {
                Piece::End(name)
            } else {
                Piece::Start(
                    name,
                    Tag {
                        inside,
                        after: rest,
                    },
                )
            });
        }
    })
}

/// Finds the end of a tag. A sign inside quotes does not end it.
fn end_of_tag(inside: &str) -> Option<usize> {
    let mut quote = None;
    for (place, byte) in inside.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return Some(place),
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    None
}

fn attributes(inside: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = inside;
    iter::from_fn(move || {
        rest = rest.trim_start_matches(|next: char| next.is_ascii_whitespace() || next == '/');
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .find(|next: char| next.is_ascii_whitespace() || next == '=')
            .unwrap_or(rest.len());
        // A sign without a name before it belongs to nothing, but it must not stop the loop.
        let (name, after) = rest.split_at(end.max(rest.chars().next()?.len_utf8()));
        let after = after.trim_start();
        let Some(value) = after.strip_prefix('=').filter(|_| end > 0) else {
            rest = after;
            return Some((name, ""));
        };
        let value = value.trim_start();
        let (value, after) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let value = &value[1..];
                value.split_once(quote).unwrap_or((value, ""))
            }
            _ => value.split_at(
                value
                    .find(|next: char| next.is_ascii_whitespace())
                    .unwrap_or(value.len()),
            ),
        };
        rest = after;
        Some((name, value))
    })
}

/// Returns the fields that a form of the page sends without a click.
#[must_use]
pub fn fields(page: &str) -> Fields {
    let mut fields = Fields::default();
    for tag in tags(page, "input") {
        let kind = tag.attribute("type");
        if matches!(kind.as_deref(), None | Some("hidden" | "text"))
            && let Some(name) = tag.attribute("name")
        {
            fields.set(name, tag.attribute("value").unwrap_or_default());
        }
    }
    fields
}

/// Returns the words of a part of a page, with one space between them.
#[must_use]
pub fn words(part: &str) -> String {
    let mut text = String::new();
    let mut rest = part;
    while let Some((before, after)) = rest.split_once('<') {
        text.push_str(before);
        text.push(' ');
        rest = after.split_once('>').map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    decode(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Replaces the names of characters, for example `&amp;`, with the characters. An unknown name stays.
#[must_use]
pub fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let named = after
            .bytes()
            .take(LONGEST_NAME + 1)
            .position(|byte| byte == b';')
            .and_then(|end| Some((character(&after[..end])?, end)));
        if let Some((character, end)) = named {
            out.push(character);
            rest = &after[end + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn character(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let number = match number.strip_prefix(['x', 'X']) {
            Some(number) => u32::from_str_radix(number, 16),
            None => number.parse(),
        };
        return number.ok().and_then(char::from_u32);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "hellip" => '…',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "uuml" => 'ü',
        "ntilde" => 'ñ',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "Uuml" => 'Ü',
        "Ntilde" => 'Ñ',
        "iexcl" => '¡',
        "iquest" => '¿',
        "ordf" => 'ª',
        "ordm" => 'º',
        "deg" => '°',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "laquo" => '«',
        "raquo" => '»',
        "ndash" => '–',
        "mdash" => '—',
        "minus" => '−',
        "bull" => '•',
        "middot" => '·',
        "sect" => '§',
        "euro" => '€',
        "pound" => '£',
        "cent" => '¢',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "times" => '×',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_sends_its_hidden_and_text_fields() {
        let page = r#"<input type="hidden"/><INPUT name="no" />
            <input type="hidden" name="a$b" value="1&#39;2&amp;&eacute;" />
            <input name='text' onclick="x > 1" value='caf&#233;'><input type=hidden name=bare value=x>
            <input type="submit" name="button" value="no"><input type="checkbox" name="box" checked>
            <inputs name="other"><input name="a$b" value="last"><input name="empty" type="text">"#;
        let fields = fields(page);
        let expected = [
            ("a$b", "last"),
            ("text", "café"),
            ("bare", "x"),
            ("empty", ""),
        ];
        assert!(fields.iter().eq(expected), "{fields:?}");
    }

    #[test]
    fn damaged_pages_end() {
        for page in [
            "<input",
            "<input name=\"a",
            "<input = = =x>",
            "<input ==>",
            "<input é=é/",
            "&#xZZ;&#;&;&",
        ] {
            let _ = (fields(page), words(page), decode(page));
        }
        assert_eq!(
            decode("&#0065;&unknown;&#1114112;&é;"),
            "A&unknown;&#1114112;&é;"
        );
    }

    #[test]
    fn words_leave_the_tags_out() {
        assert_eq!(words("<td>\n a&nbsp;<b>b</b>\t c</td>"), "a b c");
        let row = tags("<table><tr id='x'><td>1</td></tr>", "tr")
            .next()
            .unwrap();
        assert_eq!(row.attribute("id").unwrap(), "x");
        assert_eq!(words(row.content("tr")), "1");
    }
}
