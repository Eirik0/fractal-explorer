//! Declarative `[naming]` and monotonic `[[naming.scoped]]` policy schemas, pure zero-regex
//! subword tokenization and compound masking, and parse-time anti-ratchet validation.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::diagnostics::{RepoPath, TarskiError, normalize_relative_path};

/// One or more canonical replacement words suggested for a banned identifier subword.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplacementHints {
  first: String,
  rest: Vec<String>,
}

impl ReplacementHints {
  /// Iterate over all replacement candidates in declaration order.
  pub(crate) fn iter(&self) -> impl Iterator<Item = &str> {
    std::iter::once(self.first.as_str()).chain(self.rest.iter().map(String::as_str))
  }

  /// Format single or multiple candidate words with per-candidate single quotes.
  #[must_use]
  pub(crate) fn format_alternatives(&self) -> String {
    match self.rest.as_slice() {
      [] => format!("'{}'", self.first),
      [second] => format!("'{}' or '{second}'", self.first),
      [middle @ .., last] => {
        let mut formatted = format!("'{}'", self.first);
        for hint in middle {
          formatted.push_str(", '");
          formatted.push_str(hint);
          formatted.push('\'');
        }
        formatted.push_str(", or '");
        formatted.push_str(last);
        formatted.push('\'');
        formatted
      }
    }
  }

  #[cfg(test)]
  #[must_use]
  pub(crate) fn new(hints: Vec<String>) -> Self {
    let mut iter = hints.into_iter();
    let first = iter.next().expect("replacement hints must not be empty");
    let rest: Vec<String> = iter.collect();
    assert!(
      is_valid_replacement_hint(&first) && rest.iter().all(|hint| is_valid_replacement_hint(hint)),
      "replacement hints must be non-empty ASCII identifier tokens"
    );
    Self { first, rest }
  }
}

/// Merged `[naming]` (`tarski.toml`) and monotonic `[[naming.scoped]]` (`project.toml`) policy.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NamingConfig {
  pub allowed_compounds: Vec<Vec<String>>,
  pub allowed_directories: BTreeSet<String>,
  pub banned_subwords: BTreeMap<String, ReplacementHints>,
  pub scoped: Vec<ScopedNamingRule>,
}

impl NamingConfig {
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.banned_subwords.is_empty() && self.scoped.is_empty()
  }
}

/// Monotonic project-subtree tightening entry from `project.toml` `[[naming.scoped]]`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScopedNamingRule {
  pub banned_subwords: BTreeMap<String, ReplacementHints>,
  pub exclude_paths: Vec<String>,
  pub paths: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RawReplacementHints {
  Single(String),
  Multiple(Vec<String>),
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct RawPolicyNamingManifest {
  #[serde(default)]
  pub(super) allowed_compounds: Vec<String>,
  #[serde(default)]
  pub(super) allowed_directories: Vec<String>,
  #[serde(default)]
  pub(super) banned_subwords: BTreeMap<String, RawReplacementHints>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct RawScopedNamingRule {
  #[serde(default)]
  pub(super) banned_subwords: BTreeMap<String, RawReplacementHints>,
  #[serde(default)]
  pub(super) exclude_paths: Vec<String>,
  #[serde(default)]
  pub(super) paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct RawProjectNamingManifest {
  #[serde(default)]
  pub(super) scoped: Vec<RawScopedNamingRule>,
}

/// Tokenize an identifier or filename stem into lowercase subwords using a zero-regex 2-stage
/// splitter (`_` -> `camelCase`/`PascalCase`/acronym/digit boundaries while keeping `2d`/`3d`/`4d`
/// atomic).
#[must_use]
pub(crate) fn tokenize_subwords(identifier: &str) -> Vec<String> {
  let stripped = identifier
    .strip_prefix("r#")
    .or_else(|| identifier.strip_prefix('#'))
    .or_else(|| identifier.strip_prefix('\''))
    .unwrap_or(identifier)
    .trim_matches('_');
  if stripped.chars().count() <= 1 {
    return Vec::new();
  }
  let mut tokens = Vec::new();
  for segment in stripped.split('_') {
    if !segment.is_empty() {
      split_camel_and_digits(segment, &mut tokens);
    }
  }
  tokens
}

/// Mask every contiguous token span matching a pre-tokenized `allowed_compounds` entry.
#[must_use]
pub(crate) fn mask_allowed_compounds(
  tokens: &[String],
  allowed_compounds: &[Vec<String>],
) -> Vec<bool> {
  let mut masked = vec![false; tokens.len()];
  for compound in allowed_compounds {
    if compound.is_empty() || compound.len() > tokens.len() {
      continue;
    }
    for start in 0..=(tokens.len() - compound.len()) {
      if tokens[start..start + compound.len()] == compound[..] {
        for flag in &mut masked[start..start + compound.len()] {
          *flag = true;
        }
      }
    }
  }
  masked
}

pub(super) fn validate_and_build_naming(
  policy_path: &RepoPath,
  raw_policy: RawPolicyNamingManifest,
  project_path: &RepoPath,
  raw_project: RawProjectNamingManifest,
) -> Result<NamingConfig, TarskiError> {
  let allowed_compounds = validate_allowed_compounds(policy_path, raw_policy.allowed_compounds)?;
  let allowed_directories =
    validate_allowed_directories(policy_path, raw_policy.allowed_directories)?;
  let banned_subwords = validate_banned_subwords_map(
    policy_path,
    "[naming.banned_subwords]",
    raw_policy.banned_subwords,
  )?;

  let root_effective: BTreeMap<&str, &ReplacementHints> =
    banned_subwords.iter().map(|(key, hints)| (key.as_str(), hints)).collect();
  validate_hints_against_effective_bans(
    policy_path,
    "[naming.banned_subwords]",
    &root_effective,
    &allowed_compounds,
  )?;

  let mut scoped = Vec::with_capacity(raw_project.scoped.len());
  for (i, raw_rule) in raw_project.scoped.into_iter().enumerate() {
    let section = format!("[[naming.scoped]] ({i})");
    let rule = validate_scoped_rule(project_path, &section, raw_rule)?;
    let mut scoped_effective = root_effective.clone();
    for (key, hints) in &rule.banned_subwords {
      scoped_effective.insert(key.as_str(), hints);
    }
    validate_hints_against_effective_bans(
      project_path,
      &format!("{section}.banned_subwords"),
      &scoped_effective,
      &allowed_compounds,
    )?;
    scoped.push(rule);
  }

  Ok(NamingConfig { allowed_compounds, allowed_directories, banned_subwords, scoped })
}

fn validate_allowed_directories(
  policy_path: &RepoPath,
  raw_directories: Vec<String>,
) -> Result<BTreeSet<String>, TarskiError> {
  let mut allowed = BTreeSet::new();
  for directory in raw_directories {
    let trimmed = directory.trim();
    let valid = !trimmed.is_empty()
      && trimmed == directory
      && trimmed.bytes().next().is_some_and(|byte| byte.is_ascii_lowercase())
      && trimmed.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
      });
    if !valid {
      return Err(TarskiError::Parse {
        path: policy_path.clone(),
        message: format!(
          "invalid `[naming].allowed_directories` entry '{directory}': must be a lowercase ASCII directory segment without slashes, dots, or whitespace"
        ),
      });
    }
    if !allowed.insert(directory.clone()) {
      return Err(TarskiError::Parse {
        path: policy_path.clone(),
        message: format!("duplicate `[naming].allowed_directories` entry '{directory}'"),
      });
    }
  }
  Ok(allowed)
}

fn validate_allowed_compounds(
  policy_path: &RepoPath,
  raw_compounds: Vec<String>,
) -> Result<Vec<Vec<String>>, TarskiError> {
  let mut tokenized = Vec::with_capacity(raw_compounds.len());
  let mut seen = BTreeSet::new();
  for compound in raw_compounds {
    let trimmed = compound.trim();
    let valid_chars =
      trimmed.chars().all(|character| character.is_ascii_alphanumeric() || character == '_');
    let tokens = if !trimmed.is_empty() && trimmed == compound && valid_chars {
      tokenize_subwords(trimmed)
    } else {
      Vec::new()
    };
    if tokens.len() < 2 {
      return Err(TarskiError::Parse {
        path: policy_path.clone(),
        message: format!(
          "invalid `[naming].allowed_compounds` entry '{compound}': must tokenize into at least 2 ASCII subwords without surrounding whitespace"
        ),
      });
    }
    if !seen.insert(tokens.clone()) {
      return Err(TarskiError::Parse {
        path: policy_path.clone(),
        message: format!(
          "duplicate `[naming].allowed_compounds` token sequence for entry '{compound}'"
        ),
      });
    }
    tokenized.push(tokens);
  }
  Ok(tokenized)
}

fn validate_scoped_rule(
  project_path: &RepoPath,
  section: &str,
  raw_rule: RawScopedNamingRule,
) -> Result<ScopedNamingRule, TarskiError> {
  if raw_rule.paths.is_empty() || raw_rule.paths.iter().any(|pattern| pattern.trim().is_empty()) {
    return Err(TarskiError::Parse {
      path: project_path.clone(),
      message: format!("invalid `{section}.paths`: must list at least one non-empty path glob"),
    });
  }
  if raw_rule.exclude_paths.iter().any(|pattern| pattern.trim().is_empty()) {
    return Err(TarskiError::Parse {
      path: project_path.clone(),
      message: format!("invalid `{section}.exclude_paths`: entries must not be empty"),
    });
  }
  let banned_subwords = validate_banned_subwords_map(
    project_path,
    &format!("{section}.banned_subwords"),
    raw_rule.banned_subwords,
  )?;
  if banned_subwords.is_empty() {
    return Err(TarskiError::Parse {
      path: project_path.clone(),
      message: format!(
        "invalid `{section}.banned_subwords`: must declare at least one banned subword"
      ),
    });
  }
  Ok(ScopedNamingRule {
    banned_subwords,
    exclude_paths: raw_rule
      .exclude_paths
      .into_iter()
      .map(|pattern| normalize_relative_path(&pattern))
      .collect(),
    paths: raw_rule.paths.into_iter().map(|pattern| normalize_relative_path(&pattern)).collect(),
  })
}

fn validate_banned_subwords_map(
  manifest_path: &RepoPath,
  section: &str,
  raw_map: BTreeMap<String, RawReplacementHints>,
) -> Result<BTreeMap<String, ReplacementHints>, TarskiError> {
  let mut validated = BTreeMap::new();
  for (subword, raw_hints) in raw_map {
    let valid_key = !subword.is_empty()
      && subword.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if !valid_key {
      return Err(TarskiError::Parse {
        path: manifest_path.clone(),
        message: format!(
          "invalid `{section}` subword key '{subword}': keys must be non-empty lowercase ASCII alphanumeric tokens"
        ),
      });
    }
    let hints = validate_replacement_hints(manifest_path, section, &subword, raw_hints)?;
    validated.insert(subword, hints);
  }
  Ok(validated)
}

fn validate_replacement_hints(
  manifest_path: &RepoPath,
  section: &str,
  subword: &str,
  raw_hints: RawReplacementHints,
) -> Result<ReplacementHints, TarskiError> {
  match raw_hints {
    RawReplacementHints::Single(single) => {
      if !is_valid_replacement_hint(&single) {
        return Err(TarskiError::Parse {
          path: manifest_path.clone(),
          message: format!(
            "invalid `{section}.{subword}` replacement hint '{single}': must be a single ASCII identifier token without whitespace or punctuation"
          ),
        });
      }
      Ok(ReplacementHints { first: single, rest: Vec::new() })
    }
    RawReplacementHints::Multiple(items) => {
      if items.len() < 2 {
        return Err(TarskiError::Parse {
          path: manifest_path.clone(),
          message: format!(
            "invalid `{section}.{subword}` replacement hints: arrays must list at least 2 alternatives (use a plain string for a single replacement)"
          ),
        });
      }
      let mut seen = BTreeSet::new();
      for item in &items {
        if !is_valid_replacement_hint(item) {
          return Err(TarskiError::Parse {
            path: manifest_path.clone(),
            message: format!(
              "invalid `{section}.{subword}` replacement hint '{item}': entries must be single ASCII identifier tokens without whitespace or punctuation"
            ),
          });
        }
        if !seen.insert(item.as_str()) {
          return Err(TarskiError::Parse {
            path: manifest_path.clone(),
            message: format!("duplicate replacement hint '{item}' in `{section}.{subword}`"),
          });
        }
      }
      let mut iter = items.into_iter();
      let first = iter.next().expect("checked items.len() >= 2");
      Ok(ReplacementHints { first, rest: iter.collect() })
    }
  }
}

fn validate_hints_against_effective_bans(
  manifest_path: &RepoPath,
  section: &str,
  effective_bans: &BTreeMap<&str, &ReplacementHints>,
  allowed_compounds: &[Vec<String>],
) -> Result<(), TarskiError> {
  for (&subword, hints) in effective_bans {
    for hint in hints.iter() {
      let tokens = tokenize_subwords(hint);
      if tokens.is_empty() {
        continue;
      }
      let masked = mask_allowed_compounds(&tokens, allowed_compounds);
      for (i, token) in tokens.iter().enumerate() {
        if !masked[i] && effective_bans.contains_key(token.as_str()) {
          return Err(TarskiError::Parse {
            path: manifest_path.clone(),
            message: format!(
              "contradictory replacement hint '{hint}' for `{section}.{subword}`: subword '{token}' is itself banned under this scope"
            ),
          });
        }
      }
    }
  }
  Ok(())
}

fn is_valid_replacement_hint(hint: &str) -> bool {
  !hint.is_empty()
    && hint.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    && hint.bytes().any(|byte| byte.is_ascii_alphanumeric())
}

fn split_camel_and_digits(segment: &str, out: &mut Vec<String>) {
  let chars: Vec<char> = segment.chars().collect();
  let mut current = String::new();
  let mut i = 0;

  while i < chars.len() {
    if is_atomic_dimension_token(&chars, i) {
      flush_token(&mut current, out);
      let mut dimension = String::with_capacity(2);
      dimension.push(chars[i]);
      dimension.push('d');
      out.push(dimension);
      i += 2;
      continue;
    }

    let character = chars[i];
    if !current.is_empty() && is_subword_boundary(&chars, i) {
      flush_token(&mut current, out);
    }
    for lower in character.to_lowercase() {
      current.push(lower);
    }
    i += 1;
  }
  flush_token(&mut current, out);
}

fn is_atomic_dimension_token(chars: &[char], i: usize) -> bool {
  let digit = chars[i];
  if !matches!(digit, '2' | '3' | '4') {
    return false;
  }
  let Some(&d_char) = chars.get(i + 1) else {
    return false;
  };
  if !matches!(d_char, 'd' | 'D') {
    return false;
  }
  if i > 0 && chars[i - 1].is_ascii_digit() {
    return false;
  }
  match (chars.get(i + 2).copied(), chars.get(i + 3).copied()) {
    (None, _) => true,
    (Some(next), _) if d_char == 'd' => next.is_uppercase(),
    (Some(next), Some(after)) if d_char == 'D' => next.is_uppercase() && after.is_lowercase(),
    _ => false,
  }
}

fn is_subword_boundary(chars: &[char], i: usize) -> bool {
  let previous = chars[i - 1];
  let current = chars[i];
  let next = chars.get(i + 1).copied();
  (previous.is_lowercase() && current.is_uppercase())
    || (previous.is_uppercase() && current.is_uppercase() && next.is_some_and(char::is_lowercase))
    || (previous.is_alphabetic() && current.is_ascii_digit())
    || (previous.is_ascii_digit() && current.is_alphabetic())
}

fn flush_token(current: &mut String, out: &mut Vec<String>) {
  if !current.is_empty() {
    out.push(std::mem::take(current));
  }
}

#[cfg(test)]
#[path = "naming_test.rs"]
mod tests;
