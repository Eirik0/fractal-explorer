//! Zero-dependency strict-HTML tokenizer and element-tree parser preserving UTF-8 byte spans.

use crate::diagnostics::ByteSpan;

pub(super) const RULE_HTML_DOCTYPE: &str = "html-doctype";
pub(super) const RULE_HTML_SYNTAX_ERROR: &str = "html-syntax-error";
pub(super) const RULE_HTML_TAG_BALANCE: &str = "html-tag-balance";

const VOID_ELEMENTS: &[&str] = &[
  "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
  "track", "wbr",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QuoteStyle {
  Double,
  Single,
  Unquoted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HtmlAttributeValue {
  pub(super) text: String,
  pub(super) quote: QuoteStyle,
  pub(super) span: ByteSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HtmlAttribute {
  pub(super) name: String,
  pub(super) name_span: ByteSpan,
  pub(super) value: Option<HtmlAttributeValue>,
  pub(super) span: ByteSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HtmlDoctype {
  pub(super) raw: String,
  pub(super) span: ByteSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HtmlParseError {
  pub(super) rule: &'static str,
  pub(super) span: ByteSpan,
  pub(super) message: String,
}

#[derive(Clone, Debug)]
pub(super) struct HtmlElement {
  pub(super) tag: String,
  pub(super) tag_span: ByteSpan,
  pub(super) in_svg: bool,
  pub(super) attributes: Vec<HtmlAttribute>,
  pub(super) text_content: String,
  pub(super) children: Vec<Self>,
}

#[derive(Clone, Debug)]
pub(super) struct HtmlDocument {
  pub(super) doctype: Option<HtmlDoctype>,
  pub(super) doctype_preceded_by_content: bool,
  pub(super) roots: Vec<HtmlElement>,
  pub(super) errors: Vec<HtmlParseError>,
}

/// Parse an HTML document into a strict element tree with structural balance diagnostics.
#[must_use]
pub(super) fn parse_html(source: &str) -> HtmlDocument {
  let mut parser = HtmlParser {
    source,
    bytes: source.as_bytes(),
    offset: 0,
    doctype: None,
    doctype_preceded_by_content: false,
    seen_non_comment_content: false,
    stack: Vec::new(),
    roots: Vec::new(),
    errors: Vec::new(),
  };
  parser.parse();
  HtmlDocument {
    doctype: parser.doctype,
    doctype_preceded_by_content: parser.doctype_preceded_by_content,
    roots: parser.roots,
    errors: parser.errors,
  }
}

struct HtmlParser<'a> {
  source: &'a str,
  bytes: &'a [u8],
  offset: usize,
  doctype: Option<HtmlDoctype>,
  doctype_preceded_by_content: bool,
  seen_non_comment_content: bool,
  stack: Vec<HtmlElement>,
  roots: Vec<HtmlElement>,
  errors: Vec<HtmlParseError>,
}

impl HtmlParser<'_> {
  fn parse(&mut self) {
    while self.offset < self.bytes.len() {
      if self.bytes[self.offset] == b'<' {
        if self.starts_with_bytes(b"<!--") {
          self.scan_comment();
        } else if self.starts_with_ascii_ci(b"<!doctype") {
          self.scan_doctype();
        } else if self.bytes.get(self.offset + 1) == Some(&b'/') {
          self.scan_close_tag();
        } else if self.bytes.get(self.offset + 1).is_some_and(u8::is_ascii_alphabetic) {
          self.scan_open_tag();
        } else {
          self.push_text_char();
        }
      } else {
        self.push_text_char();
      }
    }

    while let Some(element) = self.stack.pop() {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_TAG_BALANCE,
        span: element.tag_span,
        message: format!("Unclosed HTML element `<{}>`.", element.tag),
      });
      self.attach_element(element);
    }
  }

  fn scan_comment(&mut self) {
    let start = self.offset;
    self.offset += 4;
    if let Some(relative_end) = self.source[self.offset..].find("-->") {
      self.offset += relative_end + 3;
    } else {
      self.offset = self.bytes.len();
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_SYNTAX_ERROR,
        span: ByteSpan::new(start, self.offset),
        message: "Unclosed HTML comment `<!--`.".to_owned(),
      });
    }
  }

  fn scan_doctype(&mut self) {
    let start = self.offset;
    let Some(relative_end) = self.source[start..].find('>') else {
      self.offset = self.bytes.len();
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_SYNTAX_ERROR,
        span: ByteSpan::new(start, self.offset),
        message: "Unclosed `<!doctype>` declaration.".to_owned(),
      });
      return;
    };
    let end = start + relative_end + 1;
    self.offset = end;
    if self.doctype.is_some() {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_DOCTYPE,
        span: ByteSpan::new(start, end),
        message: "Duplicate `<!doctype>` declaration.".to_owned(),
      });
      return;
    }
    self.doctype_preceded_by_content = self.seen_non_comment_content;
    self.doctype = Some(HtmlDoctype {
      raw: self.source[start..end].to_owned(),
      span: ByteSpan::new(start, end),
    });
    self.seen_non_comment_content = true;
  }

  fn scan_open_tag(&mut self) {
    self.seen_non_comment_content = true;
    let tag_open_offset = self.offset;
    self.offset += 1;
    let name_start = self.offset;
    while self.offset < self.bytes.len() && is_tag_name_byte(self.bytes[self.offset]) {
      self.offset += 1;
    }
    let name_end = self.offset;
    let raw_tag = &self.source[name_start..name_end];
    let tag_span = ByteSpan::new(name_start, name_end);
    let tag_lower = raw_tag.to_ascii_lowercase();
    let in_svg = self.stack.last().is_some_and(|element| element.in_svg) || tag_lower == "svg";

    if !in_svg && raw_tag.bytes().any(|b| b.is_ascii_uppercase()) {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_TAG_BALANCE,
        span: tag_span,
        message: format!("HTML tag `<{raw_tag}>` must be lowercase (`<{tag_lower}>`)."),
      });
    }

    let (attributes, self_closing, closed) = self.scan_attributes();
    if !closed {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_SYNTAX_ERROR,
        span: ByteSpan::new(tag_open_offset, self.offset),
        message: format!("Unclosed start tag `<{raw_tag}`."),
      });
      return;
    }

    let mut element = HtmlElement {
      tag: tag_lower.clone(),
      tag_span,
      in_svg,
      attributes,
      text_content: String::new(),
      children: Vec::new(),
    };

    if is_void_element(&tag_lower) {
      self.attach_element(element);
      return;
    }
    if self_closing {
      if !in_svg {
        self.errors.push(HtmlParseError {
          rule: RULE_HTML_TAG_BALANCE,
          span: tag_span,
          message: format!("Non-void HTML element `<{tag_lower}>` must not be self-closing."),
        });
      }
      self.attach_element(element);
      return;
    }
    if matches!(tag_lower.as_str(), "script" | "style") {
      element.text_content = self.scan_raw_text_body(&tag_lower, tag_span);
      self.attach_element(element);
      return;
    }
    self.stack.push(element);
  }

  fn scan_attributes(&mut self) -> (Vec<HtmlAttribute>, bool, bool) {
    let mut attributes = Vec::new();
    while self.offset < self.bytes.len() {
      self.skip_whitespace();
      if self.offset >= self.bytes.len() {
        return (attributes, false, false);
      }
      if self.bytes[self.offset] == b'>' {
        self.offset += 1;
        return (attributes, false, true);
      }
      if self.bytes[self.offset] == b'/' && self.bytes.get(self.offset + 1) == Some(&b'>') {
        self.offset += 2;
        return (attributes, true, true);
      }
      if let Some(attribute) = self.scan_single_attribute() {
        attributes.push(attribute);
      } else {
        let step = self.source[self.offset..].chars().next().map_or(1, char::len_utf8);
        self.offset += step;
      }
    }
    (attributes, false, false)
  }

  fn scan_single_attribute(&mut self) -> Option<HtmlAttribute> {
    let name_start = self.offset;
    while self.offset < self.bytes.len() && is_attribute_name_byte(self.bytes[self.offset]) {
      self.offset += 1;
    }
    if self.offset == name_start {
      return None;
    }
    let name_end = self.offset;
    let raw_name = self.source[name_start..name_end].to_owned();
    let name_span = ByteSpan::new(name_start, name_end);
    let mut attribute_end = name_end;

    self.skip_whitespace();
    let value = if self.bytes.get(self.offset) == Some(&b'=') {
      self.offset += 1;
      self.skip_whitespace();
      let parsed = self.scan_attribute_value();
      if let Some(value) = &parsed {
        attribute_end = value.span.end();
      }
      parsed
    } else {
      None
    };

    Some(HtmlAttribute {
      name: raw_name,
      name_span,
      value,
      span: ByteSpan::new(name_start, attribute_end),
    })
  }

  fn scan_attribute_value(&mut self) -> Option<HtmlAttributeValue> {
    let &first = self.bytes.get(self.offset)?;
    if first == b'"' || first == b'\'' {
      let quote_start = self.offset;
      self.offset += 1;
      let text_start = self.offset;
      while self.offset < self.bytes.len() && self.bytes[self.offset] != first {
        self.offset += 1;
      }
      let text_end = self.offset;
      if self.offset < self.bytes.len() {
        self.offset += 1;
      } else {
        self.errors.push(HtmlParseError {
          rule: RULE_HTML_SYNTAX_ERROR,
          span: ByteSpan::new(quote_start, self.offset),
          message: "Unclosed quoted HTML attribute value.".to_owned(),
        });
      }
      let quote = if first == b'"' { QuoteStyle::Double } else { QuoteStyle::Single };
      return Some(HtmlAttributeValue {
        text: self.source[text_start..text_end].to_owned(),
        quote,
        span: ByteSpan::new(quote_start, self.offset),
      });
    }

    let start = self.offset;
    while self.offset < self.bytes.len()
      && !self.bytes[self.offset].is_ascii_whitespace()
      && !matches!(self.bytes[self.offset], b'>' | b'"' | b'\'')
    {
      if self.bytes[self.offset] == b'/' && self.bytes.get(self.offset + 1) == Some(&b'>') {
        break;
      }
      self.offset += 1;
    }
    Some(HtmlAttributeValue {
      text: self.source[start..self.offset].to_owned(),
      quote: QuoteStyle::Unquoted,
      span: ByteSpan::new(start, self.offset),
    })
  }

  fn scan_raw_text_body(&mut self, tag_lower: &str, open_span: ByteSpan) -> String {
    let body_start = self.offset;
    let needle = format!("</{tag_lower}");
    let needle_bytes = needle.as_bytes();

    while self.offset < self.bytes.len() {
      if self.starts_with_ascii_ci(needle_bytes) {
        let after = self.offset + needle_bytes.len();
        if self.bytes.get(after).is_some_and(|&b| b.is_ascii_whitespace() || b == b'>') {
          let body = self.source[body_start..self.offset].to_owned();
          self.offset = after;
          while self.offset < self.bytes.len() && self.bytes[self.offset] != b'>' {
            self.offset += 1;
          }
          if self.offset < self.bytes.len() {
            self.offset += 1;
          }
          return body;
        }
      }
      self.offset += 1;
    }

    self.errors.push(HtmlParseError {
      rule: RULE_HTML_TAG_BALANCE,
      span: open_span,
      message: format!("Unclosed `<{tag_lower}>` element."),
    });
    self.source[body_start..].to_owned()
  }

  fn scan_close_tag(&mut self) {
    let start = self.offset;
    self.offset += 2;
    let name_start = self.offset;
    while self.offset < self.bytes.len() && is_tag_name_byte(self.bytes[self.offset]) {
      self.offset += 1;
    }
    let name_end = self.offset;
    let raw_name = &self.source[name_start..name_end];
    let tag_lower = raw_name.to_ascii_lowercase();
    let span = ByteSpan::new(start, name_end);

    while self.offset < self.bytes.len() && self.bytes[self.offset] != b'>' {
      self.offset += 1;
    }
    if self.offset < self.bytes.len() {
      self.offset += 1;
    } else {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_SYNTAX_ERROR,
        span: ByteSpan::new(start, self.offset),
        message: format!("Unclosed closing tag `</{raw_name}`."),
      });
    }

    if is_void_element(&tag_lower) {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_TAG_BALANCE,
        span,
        message: format!("Void HTML element `<{tag_lower}>` must not have a closing tag."),
      });
      return;
    }

    let Some((match_index, _)) =
      self.stack.iter().enumerate().rev().find(|(_, element)| element.tag == tag_lower)
    else {
      self.errors.push(HtmlParseError {
        rule: RULE_HTML_TAG_BALANCE,
        span,
        message: format!("Unexpected closing tag `</{tag_lower}>` without matching start tag."),
      });
      return;
    };

    while self.stack.len() > match_index + 1 {
      if let Some(unclosed) = self.stack.pop() {
        self.errors.push(HtmlParseError {
          rule: RULE_HTML_TAG_BALANCE,
          span: unclosed.tag_span,
          message: format!("Element `<{}>` was not closed before `</{tag_lower}>`.", unclosed.tag),
        });
        self.attach_element(unclosed);
      }
    }
    if let Some(matched) = self.stack.pop() {
      self.attach_element(matched);
    }
  }

  fn push_text_char(&mut self) {
    let Some(character) = self.source[self.offset..].chars().next() else {
      return;
    };
    if !character.is_ascii_whitespace() {
      self.seen_non_comment_content = true;
    }
    if let Some(top) = self.stack.last_mut() {
      top.text_content.push(character);
    }
    self.offset += character.len_utf8();
  }

  fn attach_element(&mut self, element: HtmlElement) {
    if let Some(parent) = self.stack.last_mut() {
      parent.children.push(element);
    } else {
      self.roots.push(element);
    }
  }

  const fn skip_whitespace(&mut self) {
    while self.offset < self.bytes.len() && self.bytes[self.offset].is_ascii_whitespace() {
      self.offset += 1;
    }
  }

  fn starts_with_bytes(&self, prefix: &[u8]) -> bool {
    self.bytes.get(self.offset..self.offset + prefix.len()) == Some(prefix)
  }

  fn starts_with_ascii_ci(&self, prefix: &[u8]) -> bool {
    self
      .bytes
      .get(self.offset..self.offset + prefix.len())
      .is_some_and(|slice| slice.eq_ignore_ascii_case(prefix))
  }
}

fn is_void_element(tag_lower: &str) -> bool {
  VOID_ELEMENTS.binary_search(&tag_lower).is_ok()
}

const fn is_tag_name_byte(b: u8) -> bool {
  b.is_ascii_alphanumeric() || b == b'-' || b == b':'
}

const fn is_attribute_name_byte(b: u8) -> bool {
  !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/' | b'"' | b'\'' | b'<')
}

#[cfg(test)]
#[path = "parser_test.rs"]
mod tests;
