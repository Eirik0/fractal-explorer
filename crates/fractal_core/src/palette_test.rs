use proptest::prelude::*;

use super::*;

#[test]
fn rgb_conversion() {
  let color = Rgb::new(0xEE, 0xFF, 0xC0);
  assert_eq!(color.to_u32(), 0xFFC0_FFEE);
}

#[test]
fn fade_to_color_yellow_to_cyan() {
  let yellow = Rgb::new(255, 255, 0);
  let cyan = Rgb::new(0, 255, 255);
  assert_eq!(Rgb::fade_to_color(yellow, cyan, 0.0), yellow);
  assert_eq!(Rgb::fade_to_color(yellow, cyan, 0.4999), Rgb::new(128, 255, 127));
  assert_eq!(Rgb::fade_to_color(yellow, cyan, 0.5), Rgb::new(128, 255, 128));
  assert_eq!(Rgb::fade_to_color(yellow, cyan, 0.5001), Rgb::new(127, 255, 128));
  assert_eq!(Rgb::fade_to_color(yellow, cyan, 1.0), cyan);
}

#[test]
fn empty_palette_falls_back_to_white() {
  let empty_palette = Palette::new(&[]);
  assert_eq!(empty_palette.steps(), []);
  assert_eq!(empty_palette.color(0, 100), Rgb::new(255, 255, 255));
  assert_eq!(empty_palette.color(100, 100), Rgb::new(0, 0, 0));
}

#[test]
fn palette_interpolation_and_wrapping() {
  let palette = Palette::new(&[
    ColorStep { color: Rgb::new(0, 0, 0), steps: 2 },
    ColorStep { color: Rgb::new(200, 100, 0), steps: 2 },
  ]);

  assert_eq!(palette.color(0, 10), Rgb::new(0, 0, 0));
  assert_eq!(palette.color(1, 10), Rgb::new(100, 50, 0));
  assert_eq!(palette.color(2, 10), Rgb::new(200, 100, 0));
  assert_eq!(palette.color(3, 10), Rgb::new(100, 50, 0));
  assert_eq!(palette.color(4, 10), Rgb::new(0, 0, 0));
  assert_eq!(palette.color(10, 10), Rgb::new(0, 0, 0));
}

#[test]
fn default_palette() {
  let palette = Palette::default();
  assert_eq!(palette.colors.len(), 256);
  assert_eq!(palette.steps().len(), 5);
  assert_eq!(palette.color(0, 1_000), Rgb::new(0, 7, 100));
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_rgb_to_u32_packs_opaque_little_endian_bytes(r in any::<u8>(), g in any::<u8>(), b in any::<u8>()) {
    let packed = Rgb::new(r, g, b).to_u32();
    prop_assert_eq!(packed.to_le_bytes(), [r, g, b, 255]);
  }

  #[test]
  fn prop_palette_maps_interior_to_black_and_wraps_periodically(
    raw_stops in proptest::collection::vec((any::<u8>(), any::<u8>(), any::<u8>(), 1_u32..=32), 0..=6),
    iter in 0_u32..=50_000,
    max_iter in 1_u32..=50_000,
  ) {
    let stops: Vec<ColorStep> = raw_stops
      .into_iter()
      .map(|(r, g, b, steps)| ColorStep { color: Rgb::new(r, g, b), steps })
      .collect();
    let palette = Palette::new(&stops);
    let period = u32::try_from(palette.colors.len()).unwrap();
    prop_assert!(period >= 1);
    prop_assert_eq!(palette.color(max_iter, max_iter), Rgb::BLACK);
    if iter < max_iter {
      let wrapped = iter % period;
      if wrapped < max_iter {
        prop_assert_eq!(palette.color(iter, max_iter), palette.color(wrapped, max_iter));
      }
    }
  }
}
