//! A small XML reader for Tiled's `.tmx` and `.tsx` files: elements, attributes, text, CDATA,
//! comments, processing instructions and a skipped DOCTYPE; the five named entities and
//! character references. No namespaces, no DTD entities. Nesting is limited, so a hostile file
//! cannot exhaust the stack.

/// How deep elements may nest. Tiled nests groups of layers; 64 is far past any real map.
const MAX_DEPTH: usize = 64;

/// One element: its name, attributes in file order, children and the text directly inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
}

/// Parses a document and returns its root element.
pub(crate) fn parse(bytes: &[u8]) -> Result<Element, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("not UTF-8: {e}"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader {
        s: text.as_bytes(),
        text,
        at: 0,
    };
    reader.skip_misc()?;
    if reader.peek() != Some(b'<') {
        return reader.fail("expected the root element");
    }
    let root = reader.element(0)?;
    reader.skip_misc()?;
    if reader.at != reader.s.len() {
        return reader.fail("content after the root element");
    }
    Ok(root)
}

struct Reader<'a> {
    s: &'a [u8],
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn fail<T>(&self, message: &str) -> Result<T, String> {
        let line = 1 + self.s[..self.at.min(self.s.len())]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        Err(format!("XML line {line}: {message}"))
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn starts(&self, prefix: &str) -> bool {
        self.s[self.at..].starts_with(prefix.as_bytes())
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    /// Skips past the next `end`, or fails.
    fn skip_past(&mut self, end: &str) -> Result<(), String> {
        match find(&self.s[self.at..], end.as_bytes()) {
            Some(i) => {
                self.at += i + end.len();
                Ok(())
            }
            None => self.fail(&format!("no closing {end}")),
        }
    }

    /// Skips whitespace, comments, processing instructions and a DOCTYPE between elements.
    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_space();
            if self.starts("<?") {
                self.skip_past("?>")?;
            } else if self.starts("<!--") {
                self.skip_past("-->")?;
            } else if self.starts("<!DOCTYPE") {
                self.skip_doctype()?;
            } else {
                return Ok(());
            }
        }
    }

    fn skip_doctype(&mut self) -> Result<(), String> {
        // An internal subset in brackets may hold '>'.
        let mut depth = 0usize;
        while let Some(b) = self.peek() {
            self.at += 1;
            match b {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => return Ok(()),
                _ => {}
            }
        }
        self.fail("unclosed DOCTYPE")
    }

    fn name(&mut self) -> Result<String, String> {
        let start = self.at;
        while self.peek().is_some_and(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':') || b >= 0x80
        }) {
            self.at += 1;
        }
        if self.at == start {
            return self.fail("expected a name");
        }
        Ok(self.text[start..self.at].to_string())
    }

    /// Reads an element whose `<` is next.
    fn element(&mut self, depth: usize) -> Result<Element, String> {
        if depth >= MAX_DEPTH {
            return self.fail("elements nest too deep");
        }
        self.at += 1;
        let mut element = Element {
            name: self.name()?,
            ..Element::default()
        };
        loop {
            self.skip_space();
            match self.peek() {
                Some(b'/') => {
                    self.at += 1;
                    if self.peek() != Some(b'>') {
                        return self.fail("expected '>' after '/'");
                    }
                    self.at += 1;
                    return Ok(element);
                }
                Some(b'>') => {
                    self.at += 1;
                    break;
                }
                Some(_) => {
                    let key = self.name()?;
                    self.skip_space();
                    if self.peek() != Some(b'=') {
                        return self.fail(&format!("attribute {key} has no value"));
                    }
                    self.at += 1;
                    self.skip_space();
                    let quote = match self.peek() {
                        Some(q @ (b'"' | b'\'')) => q,
                        _ => return self.fail("attribute value not quoted"),
                    };
                    self.at += 1;
                    let start = self.at;
                    while self.peek().is_some_and(|b| b != quote) {
                        if self.peek() == Some(b'<') {
                            return self.fail("'<' in an attribute value");
                        }
                        self.at += 1;
                    }
                    if self.peek().is_none() {
                        return self.fail("unclosed attribute value");
                    }
                    let value = unescape(&self.text[start..self.at]).or_else(|e| self.fail(&e))?;
                    self.at += 1;
                    if element.attrs.iter().any(|(k, _)| *k == key) {
                        return self.fail(&format!("attribute {key} given twice"));
                    }
                    element.attrs.push((key, value));
                }
                None => return self.fail("unclosed start tag"),
            }
        }
        // Content.
        loop {
            if self.starts("</") {
                self.at += 2;
                let name = self.name()?;
                self.skip_space();
                if self.peek() != Some(b'>') {
                    return self.fail("expected '>' in an end tag");
                }
                self.at += 1;
                if name != element.name {
                    return self.fail(&format!("</{name}> closes <{}>", element.name));
                }
                return Ok(element);
            } else if self.starts("<!--") {
                self.skip_past("-->")?;
            } else if self.starts("<![CDATA[") {
                self.at += 9;
                let start = self.at;
                self.skip_past("]]>")?;
                element.text.push_str(&self.text[start..self.at - 3]);
            } else if self.starts("<?") {
                self.skip_past("?>")?;
            } else if self.peek() == Some(b'<') {
                let child = self.element(depth + 1)?;
                element.children.push(child);
            } else if self.peek().is_none() {
                return self.fail(&format!("<{}> is not closed", element.name));
            } else {
                let start = self.at;
                while self.peek().is_some_and(|b| b != b'<') {
                    self.at += 1;
                }
                let text = unescape(&self.text[start..self.at]).or_else(|e| self.fail(&e))?;
                element.text.push_str(&text);
            }
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Replaces entities and character references.
fn unescape(raw: &str) -> Result<String, String> {
    if !raw.contains('&') {
        return Ok(raw.to_string());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest
            .find(';')
            .filter(|&e| e <= 10)
            .ok_or_else(|| "an '&' that starts no entity".to_string())?;
        let entity = &rest[..end];
        let c = match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| format!("unknown entity &{entity};"))?
            }
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_attributes_text_and_entities() {
        let doc = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE map [ <!ELEMENT map ANY> ]>
<!-- a comment -->
<map a="1" b='x &amp; &lt;y&gt; &#65;&#x42;'>
  <layer name="g"><data encoding="csv">1,2,
3</data></layer>
  <empty/>
  <c><![CDATA[a<b]]></c>
</map>"#;
        let root = parse(doc).unwrap();
        assert_eq!(root.name, "map");
        assert_eq!(root.attr("a"), Some("1"));
        assert_eq!(root.attr("b"), Some("x & <y> AB"));
        let data = root.child("layer").unwrap().child("data").unwrap();
        assert_eq!(data.text, "1,2,\n3");
        assert!(root.child("empty").is_some());
        assert_eq!(root.child("c").unwrap().text, "a<b");
    }

    #[test]
    fn refuses_malformed_documents() {
        for bad in [
            &b""[..],
            b"<a>",
            b"<a></b>",
            b"<a b=1/>",
            b"<a b=\"1\" b=\"2\"/>",
            b"<a>&nope;</a>",
            b"<a/><b/>",
            b"<a b=\"<\"/>",
            b"\xff\xfe",
        ] {
            assert!(parse(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
        let deep = "<a>".repeat(100) + &"</a>".repeat(100);
        assert!(parse(deep.as_bytes()).is_err());
    }
}
