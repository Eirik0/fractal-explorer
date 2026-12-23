//! Shared monotonic visibility/constructor band-order verifier (`ByteSpan`-aware).

use crate::diagnostics::{ByteSpan, Diagnostic};

/// One ordered declaration checked for monotonic non-decreasing `tier` progression.
pub(crate) struct BandEntry<'a, T> {
  pub(crate) name: &'a str,
  pub(crate) tier: T,
  pub(crate) line: usize,
  pub(crate) span: Option<ByteSpan>,
}

/// Inspect `entries` in source order and push `on_inversion(entry, previous_max)` whenever an item
/// has a strictly lower `tier` than the highest tier already observed.
///
/// Tracks the earliest occurrence of the highest tier seen so far so inversion diagnostics cite
/// the first lower-priority item that preceded the out-of-order declaration.
pub(crate) fn check_monotonic_bands<T, F>(
  entries: &[BandEntry<'_, T>],
  mut on_inversion: F,
  diagnostics: &mut Vec<Diagnostic>,
) where
  T: Copy + Ord,
  F: FnMut(&BandEntry<'_, T>, &BandEntry<'_, T>) -> Diagnostic,
{
  let mut max_seen: Option<&BandEntry<'_, T>> = None;
  for entry in entries {
    if let Some(previous) = max_seen {
      if entry.tier < previous.tier {
        diagnostics.push(on_inversion(entry, previous));
      } else if entry.tier > previous.tier {
        max_seen = Some(entry);
      }
    } else {
      max_seen = Some(entry);
    }
  }
}

#[cfg(test)]
#[path = "ordering_test.rs"]
mod tests;
