//! Zero-dependency `.gitignore` matcher with Git bracket-expression semantics.
//!
//! Supports `*`, `?`, `**`, backslash escapes (`\#`, `\!`, `\ `, `\[`, `\/`), `#` comments,
//! trailing `/` directory-only rules, anchored (`/foo`, `a/b`) vs. unanchored (`*.vsix`) patterns,
//! `!` negation (last match wins unless a parent directory is ignored), nested `.gitignore`
//! scoping, and `[...]` bracket expressions (`[abc]`, `[a-z]`, `[!a-z]`/`[^a-z]`, and the 13 ASCII
//! POSIX classes `[:alnum:]`..`[:xdigit:]` via `u8::is_ascii_*`, treating unclosed `[`,
//! invalid/unclosed POSIX classes, and dangling trailing `\` as non-matching like Git). Matching
//! operates byte-wise while always skipping `.git` and fast-pruning `IGNORED_WALK_DIRS`.

const UTF8_BOM_BYTES: &[u8] = &[0xEF, 0xBB, 0xBF];

pub(crate) const IGNORED_WALK_DIRS: &[&str] = &[
  ".cache",
  ".git",
  ".hypothesis",
  ".pytest_cache",
  ".ruff_cache",
  ".rumdl_cache",
  ".venv",
  "__pycache__",
  "node_modules",
  "target",
];

/// Compiled repository-scoped `.gitignore` rule stack supporting `O(rules)` path checks.
#[derive(Clone, Debug, Default)]
pub(crate) struct GitignoreMatcher {
  rules: Vec<GitignoreRule>,
}

impl GitignoreMatcher {
  #[must_use]
  pub(crate) const fn new() -> Self {
    Self { rules: Vec::new() }
  }

  /// Parse and append all rules from a `.gitignore` file rooted at `base_dir` (`""` for repo
  /// root, or a canonical POSIX directory path such as `"crates/demo"` for nested files).
  pub(crate) fn push_gitignore_str(&mut self, base_dir: &str, contents: &str) {
    let trimmed_base = base_dir.trim_matches('/');
    let without_bom = if contents.as_bytes().starts_with(UTF8_BOM_BYTES) {
      &contents[UTF8_BOM_BYTES.len()..]
    } else {
      contents
    };
    for raw_line in without_bom.lines() {
      if let Some(rule) = parse_gitignore_line(trimmed_base, raw_line) {
        self.rules.push(rule);
      }
    }
  }

  /// Return the number of compiled rules currently stacked on this matcher.
  #[must_use]
  pub(crate) const fn rule_count(&self) -> usize {
    self.rules.len()
  }

  /// Truncate stacked rules back to `len` when exiting a nested directory during traversal.
  pub(crate) fn truncate(&mut self, len: usize) {
    self.rules.truncate(len);
  }

  /// Evaluate whether canonical repo-relative `relative_path` is ignored, checking `.git`,
  /// `IGNORED_WALK_DIRS`, every ancestor directory, and finally `relative_path` itself.
  #[must_use]
  pub(crate) fn is_path_ignored(&self, relative_path: &str, is_dir: bool) -> bool {
    if relative_path.is_empty() {
      return false;
    }
    if has_ignored_walk_segment(relative_path, is_dir) {
      return true;
    }
    if self.rules.is_empty() {
      return false;
    }
    for (slash_index, byte) in relative_path.bytes().enumerate() {
      if byte == b'/' && self.matches_direct(&relative_path[..slash_index], true) {
        return true;
      }
    }
    self.matches_direct(relative_path, is_dir)
  }

  /// Evaluate whether a direct child entry during top-down traversal is ignored, assuming all
  /// ancestor directories have already been verified as non-ignored.
  #[must_use]
  pub(crate) fn is_entry_ignored(&self, relative_path: &str, is_dir: bool) -> bool {
    if relative_path.is_empty() {
      return false;
    }
    let entry_name = relative_path.rsplit_once('/').map_or(relative_path, |(_, name)| name);
    if entry_name == ".git" || (is_dir && IGNORED_WALK_DIRS.contains(&entry_name)) {
      return true;
    }
    if self.rules.is_empty() {
      return false;
    }
    self.matches_direct(relative_path, is_dir)
  }

  fn matches_direct(&self, relative_path: &str, is_dir: bool) -> bool {
    let mut ignored = false;
    for rule in &self.rules {
      if rule.dir_only && !is_dir {
        continue;
      }
      if rule.matches(relative_path) {
        ignored = !rule.negated;
      }
    }
    ignored
  }
}

#[derive(Clone, Debug)]
struct GitignoreRule {
  base_dir: String,
  negated: bool,
  dir_only: bool,
  pattern: RulePattern,
}

impl GitignoreRule {
  fn matches(&self, relative_path: &str) -> bool {
    let Some(scoped) = strip_base_dir(&self.base_dir, relative_path) else {
      return false;
    };
    match &self.pattern {
      RulePattern::Basename(segment) => {
        let basename = scoped.rsplit_once('/').map_or(scoped, |(_, name)| name);
        match_segment_pattern(segment, basename.as_bytes())
      }
      RulePattern::Anchored(segments) => match_path_segments(segments, scoped),
    }
  }
}

#[derive(Clone, Debug)]
enum RulePattern {
  Basename(SegmentPattern),
  Anchored(Vec<SegmentPattern>),
}

#[derive(Clone, Debug)]
enum SegmentPattern {
  DoubleStar,
  Atoms(Vec<SegmentAtom>),
}

#[derive(Clone, Copy, Debug)]
enum SegmentAtom {
  Literal(u8),
  AnyByte,
  Star,
  Bracket(ByteSet),
}

#[derive(Clone, Copy, Debug)]
struct ByteSet([u64; 4]);

impl ByteSet {
  const fn empty() -> Self {
    Self([0; 4])
  }

  fn insert_range(&mut self, start: u8, end: u8) {
    if start <= end {
      for byte in start..=end {
        self.insert(byte);
      }
    }
  }

  const fn insert(&mut self, byte: u8) {
    let word = (byte >> 6) as usize;
    let bit = byte & 63;
    self.0[word] |= 1u64 << bit;
  }

  const fn invert(&mut self) {
    let mut index = 0;
    while index < self.0.len() {
      self.0[index] = !self.0[index];
      index += 1;
    }
  }

  const fn contains(self, byte: u8) -> bool {
    let word = (byte >> 6) as usize;
    let bit = byte & 63;
    (self.0[word] & (1u64 << bit)) != 0
  }
}

type BytePredicate = fn(u8) -> bool;

pub(super) fn has_ignored_walk_segment(relative_path: &str, is_dir: bool) -> bool {
  let mut parts = relative_path.split('/').peekable();
  while let Some(segment) = parts.next() {
    let is_last = parts.peek().is_none();
    if segment == ".git" {
      return true;
    }
    if (!is_last || is_dir) && IGNORED_WALK_DIRS.contains(&segment) {
      return true;
    }
  }
  false
}

fn parse_gitignore_line(base_dir: &str, raw_line: &str) -> Option<GitignoreRule> {
  let without_carriage_return = raw_line.strip_suffix('\r').unwrap_or(raw_line);
  let line = strip_unescaped_trailing_spaces(without_carriage_return);
  if line.starts_with('#') {
    return None;
  }
  let (negated, body) = line.strip_prefix('!').map_or((false, line), |rest| (true, rest));
  if body.is_empty() {
    return None;
  }
  let (dir_only, body_without_trailing_slash) =
    body.strip_suffix('/').map_or((false, body), |rest| (true, rest));
  if body_without_trailing_slash.is_empty() {
    return None;
  }
  let anchored = body_without_trailing_slash.contains('/');
  let pattern_body =
    body_without_trailing_slash.strip_prefix('/').unwrap_or(body_without_trailing_slash);
  if pattern_body.is_empty() {
    return None;
  }

  let pattern = if anchored {
    RulePattern::Anchored(compile_anchored_segments(pattern_body)?)
  } else {
    RulePattern::Basename(compile_single_segment(pattern_body)?)
  };
  Some(GitignoreRule { base_dir: base_dir.to_owned(), negated, dir_only, pattern })
}

fn strip_unescaped_trailing_spaces(line: &str) -> &str {
  let bytes = line.as_bytes();
  let mut cursor = 0;
  let mut effective_len = 0;
  while cursor < bytes.len() {
    if bytes[cursor] == b'\\' && cursor + 1 < bytes.len() {
      cursor += 2;
      effective_len = cursor;
    } else if bytes[cursor] == b' ' {
      cursor += 1;
    } else {
      cursor += 1;
      effective_len = cursor;
    }
  }
  &line[..effective_len]
}

fn compile_anchored_segments(pattern_body: &str) -> Option<Vec<SegmentPattern>> {
  let bytes = pattern_body.as_bytes();
  let mut segments = Vec::new();
  let mut current_atoms = Vec::new();
  let mut segment_start = 0usize;
  let mut cursor = 0usize;

  while cursor < bytes.len() {
    if bytes[cursor] == b'/' {
      push_compiled_segment(
        &mut segments,
        &pattern_body[segment_start..cursor],
        &mut current_atoms,
      );
      cursor += 1;
      segment_start = cursor;
    } else if bytes[cursor] == b'\\' && bytes.get(cursor + 1) == Some(&b'/') {
      push_compiled_segment(
        &mut segments,
        &pattern_body[segment_start..cursor],
        &mut current_atoms,
      );
      cursor += 2;
      segment_start = cursor;
    } else {
      cursor = compile_next_segment_atom(bytes, cursor, &mut current_atoms)?;
    }
  }
  push_compiled_segment(&mut segments, &pattern_body[segment_start..], &mut current_atoms);

  if segments.len() >= 2 && matches!(segments.last(), Some(SegmentPattern::DoubleStar)) {
    segments.pop();
    segments.push(SegmentPattern::Atoms(vec![SegmentAtom::Star]));
    segments.push(SegmentPattern::DoubleStar);
  }
  Some(segments)
}

fn push_compiled_segment(
  segments: &mut Vec<SegmentPattern>,
  raw_segment: &str,
  current_atoms: &mut Vec<SegmentAtom>,
) {
  let compiled = if raw_segment == "**" {
    current_atoms.clear();
    SegmentPattern::DoubleStar
  } else {
    SegmentPattern::Atoms(std::mem::take(current_atoms))
  };
  if matches!(compiled, SegmentPattern::DoubleStar)
    && matches!(segments.last(), Some(SegmentPattern::DoubleStar))
  {
    return;
  }
  segments.push(compiled);
}

fn compile_single_segment(segment: &str) -> Option<SegmentPattern> {
  if segment == "**" {
    return Some(SegmentPattern::DoubleStar);
  }
  let bytes = segment.as_bytes();
  let mut atoms = Vec::with_capacity(bytes.len());
  let mut cursor = 0usize;
  while cursor < bytes.len() {
    cursor = compile_next_segment_atom(bytes, cursor, &mut atoms)?;
  }
  Some(SegmentPattern::Atoms(atoms))
}

fn compile_next_segment_atom(
  bytes: &[u8],
  cursor: usize,
  atoms: &mut Vec<SegmentAtom>,
) -> Option<usize> {
  match bytes[cursor] {
    b'\\' => {
      let &escaped = bytes.get(cursor + 1)?;
      atoms.push(SegmentAtom::Literal(escaped));
      Some(cursor + 2)
    }
    b'*' => {
      if !matches!(atoms.last(), Some(SegmentAtom::Star)) {
        atoms.push(SegmentAtom::Star);
      }
      Some(cursor + 1)
    }
    b'?' => {
      atoms.push(SegmentAtom::AnyByte);
      Some(cursor + 1)
    }
    b'[' => {
      let (byte_set, next_cursor) = parse_bracket_expression(bytes, cursor)?;
      atoms.push(SegmentAtom::Bracket(byte_set));
      Some(next_cursor)
    }
    literal => {
      atoms.push(SegmentAtom::Literal(literal));
      Some(cursor + 1)
    }
  }
}

enum PosixClassParse {
  NotClass,
  Matched(usize),
  Invalid,
}

fn parse_bracket_expression(bytes: &[u8], open_bracket: usize) -> Option<(ByteSet, usize)> {
  let mut cursor = open_bracket + 1;
  if cursor >= bytes.len() {
    return None;
  }
  let negated = matches!(bytes[cursor], b'!' | b'^');
  if negated {
    cursor += 1;
  }
  let mut byte_set = ByteSet::empty();
  let mut first_item = true;
  while cursor < bytes.len() {
    if !first_item && bytes[cursor] == b']' {
      if negated {
        byte_set.invert();
      }
      return Some((byte_set, cursor + 1));
    }
    first_item = false;
    match try_parse_posix_class(bytes, cursor, &mut byte_set) {
      PosixClassParse::Matched(next_cursor) => {
        cursor = next_cursor;
        continue;
      }
      PosixClassParse::Invalid => return None,
      PosixClassParse::NotClass => {}
    }
    let start_byte = read_bracket_byte(bytes, &mut cursor);
    if bytes.get(cursor) == Some(&b'-') && bytes.get(cursor + 1).is_some_and(|&next| next != b']') {
      cursor += 1;
      let end_byte = read_bracket_byte(bytes, &mut cursor);
      byte_set.insert_range(start_byte, end_byte);
    } else {
      byte_set.insert(start_byte);
    }
  }
  None
}

fn try_parse_posix_class(bytes: &[u8], cursor: usize, byte_set: &mut ByteSet) -> PosixClassParse {
  if bytes.get(cursor) != Some(&b'[') || bytes.get(cursor + 1) != Some(&b':') {
    return PosixClassParse::NotClass;
  }
  let tail = &bytes[cursor + 2..];
  let Some(close_offset) = tail.windows(2).position(|pair| pair == b":]") else {
    return PosixClassParse::Invalid;
  };
  let Some(predicate) = posix_class_predicate(&tail[..close_offset]) else {
    return PosixClassParse::Invalid;
  };
  for byte in 0u8..=u8::MAX {
    if predicate(byte) {
      byte_set.insert(byte);
    }
  }
  PosixClassParse::Matched(cursor + 2 + close_offset + 2)
}

fn posix_class_predicate(class_name: &[u8]) -> Option<BytePredicate> {
  match class_name {
    b"alnum" => Some(|byte| byte.is_ascii_alphanumeric()),
    b"alpha" => Some(|byte| byte.is_ascii_alphabetic()),
    b"ascii" => Some(|byte| byte.is_ascii()),
    b"blank" => Some(|byte| matches!(byte, b' ' | b'\t')),
    b"cntrl" => Some(|byte| byte.is_ascii_control()),
    b"digit" => Some(|byte| byte.is_ascii_digit()),
    b"graph" => Some(|byte| byte.is_ascii_graphic()),
    b"lower" => Some(|byte| byte.is_ascii_lowercase()),
    b"print" => Some(|byte| byte.is_ascii_graphic() || byte == b' '),
    b"punct" => Some(|byte| byte.is_ascii_punctuation()),
    b"space" => Some(|byte| byte.is_ascii_whitespace() || byte == 0x0b),
    b"upper" => Some(|byte| byte.is_ascii_uppercase()),
    b"xdigit" => Some(|byte| byte.is_ascii_hexdigit()),
    _ => None,
  }
}

const fn read_bracket_byte(bytes: &[u8], cursor: &mut usize) -> u8 {
  if bytes[*cursor] == b'\\' && *cursor + 1 < bytes.len() {
    let escaped = bytes[*cursor + 1];
    *cursor += 2;
    escaped
  } else {
    let literal = bytes[*cursor];
    *cursor += 1;
    literal
  }
}

fn strip_base_dir<'a>(base_dir: &str, relative_path: &'a str) -> Option<&'a str> {
  if base_dir.is_empty() {
    Some(relative_path)
  } else {
    relative_path.strip_prefix(base_dir)?.strip_prefix('/')
  }
}

fn match_path_segments(pattern: &[SegmentPattern], target_path: &str) -> bool {
  let mut pattern_index = 0usize;
  let mut rest = target_path;
  let (mut after_star, mut star_rest) = (None, "");

  while !rest.is_empty() {
    if matches!(pattern.get(pattern_index), Some(SegmentPattern::DoubleStar)) {
      pattern_index += 1;
      after_star = Some(pattern_index);
      star_rest = rest;
    } else {
      let (segment, next_rest) = rest.split_once('/').unwrap_or((rest, ""));
      if let Some(segment_pattern) = pattern.get(pattern_index)
        && match_segment_pattern(segment_pattern, segment.as_bytes())
      {
        pattern_index += 1;
        rest = next_rest;
      } else if let Some(resume) = after_star {
        let (_, advanced) = star_rest.split_once('/').unwrap_or((star_rest, ""));
        star_rest = advanced;
        rest = advanced;
        pattern_index = resume;
      } else {
        return false;
      }
    }
  }

  while matches!(pattern.get(pattern_index), Some(SegmentPattern::DoubleStar)) {
    pattern_index += 1;
  }
  pattern_index == pattern.len()
}

fn match_segment_pattern(pattern: &SegmentPattern, text: &[u8]) -> bool {
  match pattern {
    SegmentPattern::DoubleStar => true,
    SegmentPattern::Atoms(atoms) => match_segment_atoms(atoms, text),
  }
}

fn match_segment_atoms(atoms: &[SegmentAtom], text: &[u8]) -> bool {
  let (mut atom_index, mut text_index) = (0usize, 0usize);
  let (mut after_star, mut star_text) = (None, 0usize);

  while text_index < text.len() {
    if matches!(atoms.get(atom_index), Some(SegmentAtom::Star)) {
      atom_index += 1;
      after_star = Some(atom_index);
      star_text = text_index;
    } else if let Some(&atom) = atoms.get(atom_index)
      && atom_matches_byte(atom, text[text_index])
    {
      atom_index += 1;
      text_index += 1;
    } else if let Some(resume) = after_star {
      star_text += 1;
      text_index = star_text;
      atom_index = resume;
    } else {
      return false;
    }
  }

  while matches!(atoms.get(atom_index), Some(SegmentAtom::Star)) {
    atom_index += 1;
  }
  atom_index == atoms.len()
}

const fn atom_matches_byte(atom: SegmentAtom, byte: u8) -> bool {
  match atom {
    SegmentAtom::Literal(expected) => byte == expected,
    SegmentAtom::AnyByte => true,
    SegmentAtom::Bracket(set) => set.contains(byte),
    SegmentAtom::Star => false,
  }
}

#[cfg(test)]
#[path = "gitignore_test.rs"]
mod tests;
