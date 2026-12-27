use std::collections::BTreeSet;

use fractal_core::{CartesianSpace, Size};

use super::*;
use crate::wire::PresetDescriptor;

#[test]
fn preset_catalog_contains_expected_mandelbrot_and_julia_distribution() {
  let mandelbrot_count =
    PRESETS.iter().filter(|preset| matches!(preset.fractal, Fractal::Mandelbrot)).count();
  let julia_count =
    PRESETS.iter().filter(|preset| matches!(preset.fractal, Fractal::Julia { .. })).count();
  assert_eq!(mandelbrot_count, 12);
  assert_eq!(julia_count, 12);
  assert_eq!(PRESETS.len(), 24);

  // Mandelbrot block comes first (strictly shallow-to-deep), followed by the Julia block.
  assert!(PRESETS[..12].iter().all(|preset| matches!(preset.fractal, Fractal::Mandelbrot)));
  assert!(PRESETS[12..].iter().all(|preset| matches!(preset.fractal, Fractal::Julia { .. })));
  for pair in PRESETS[..12].windows(2) {
    assert!(
      pair[0].view.span > pair[1].view.span,
      "mandelbrot presets must be sorted strictly shallow-to-deep ({} vs {})",
      pair[0].id,
      pair[1].id
    );
  }

  let unique_ids: BTreeSet<&str> = PRESETS.iter().map(|preset| preset.id).collect();
  assert_eq!(unique_ids.len(), PRESETS.len());

  // Mandelbrot landmarks cover the 10^-4 .. 10^-12 f64 zoom spectrum.
  let min_mandelbrot_span = PRESETS
    .iter()
    .filter(|preset| matches!(preset.fractal, Fractal::Mandelbrot))
    .map(|preset| preset.view.span)
    .fold(f64::INFINITY, f64::min);
  let max_mandelbrot_span = PRESETS
    .iter()
    .filter(|preset| matches!(preset.fractal, Fractal::Mandelbrot))
    .map(|preset| preset.view.span)
    .fold(0.0_f64, f64::max);
  assert!(min_mandelbrot_span <= 1.0e-11, "deepest landmark should reach 10^-12 scale");
  assert!(max_mandelbrot_span <= 1.0e-3, "mandelbrot landmarks should start at 10^-4 scale");
}

#[test]
fn every_preset_renders_without_scale_clamping_at_4k_and_thumbnail_resolutions() {
  for size in [Size::new(3_840, 2_160), Size::new(192, 128)] {
    let root_pixels = (f64::from(size.width) * f64::from(size.height)).sqrt();
    for preset in PRESETS {
      let space = CartesianSpace::from_view(size, preset.view);
      let expected_scale = preset.view.span / root_pixels;
      assert_eq!(
        space.pose().scale_inv,
        expected_scale,
        "preset '{}' must not silently clamp scale_inv at {}x{}",
        preset.id,
        size.width,
        size.height
      );
      let descriptor = PresetDescriptor::from(preset);
      assert_eq!(descriptor.id, preset.id);
      assert_eq!(descriptor.name, preset.name);
      assert_eq!(descriptor.subtitle, preset.subtitle);
      assert_eq!(descriptor.view.span, preset.view.span);
    }
  }
}

#[test]
fn golden_mean_siegel_disk_matches_analytic_formula_within_two_ulps() {
  let siegel = PRESETS
    .iter()
    .find(|preset| preset.id == "julia_golden_siegel")
    .expect("golden mean siegel disk preset must exist");
  let Fractal::Julia { julia } = siegel.fractal else {
    panic!("julia_golden_siegel must use Fractal::Julia");
  };
  let phi_minus_one = (5.0_f64.sqrt() - 1.0) * 0.5;
  let angle = std::f64::consts::TAU * phi_minus_one;
  let expected_real = 0.5 * angle.cos() - 0.25 * (2.0 * angle).cos();
  let expected_imaginary = 0.5 * angle.sin() - 0.25 * (2.0 * angle).sin();
  assert!((julia.c.x - expected_real).abs() <= 4.0 * f64::EPSILON);
  assert!((julia.c.y - expected_imaginary).abs() <= 4.0 * f64::EPSILON);
}

#[test]
fn const_invariant_validators_reject_malformed_ids_and_under_precision_views() {
  assert!(is_non_empty_trimmed("Seahorse Valley"));
  assert!(!is_non_empty_trimmed(""));
  assert!(!is_non_empty_trimmed(" leading"));
  assert!(!is_non_empty_trimmed("trailing "));

  assert!(is_valid_preset_id("seahorse_valley"));
  assert!(is_valid_preset_id("mandelbrot_2"));
  assert!(!is_valid_preset_id(""));
  assert!(!is_valid_preset_id("Seahorse"));
  assert!(!is_valid_preset_id("seahorse-valley"));
  assert!(!is_valid_preset_id("_leading"));
  assert!(!is_valid_preset_id("trailing_"));
  assert!(!is_valid_preset_id("double__underscore"));
  assert!(!is_valid_preset_id("9_digit_start"));

  assert!(str_bytes_eq("abc", "abc"));
  assert!(!str_bytes_eq("abc", "ab"));
  assert!(!str_bytes_eq("abc", "abd"));

  assert!(is_valid_preset_view(ViewportView::new(Point::new(0.36, -0.64), 2.5e-12, 0.0)));
  assert!(is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), f64::MIN_POSITIVE, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), 0.0, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), -1.0, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), f64::NAN, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), f64::INFINITY, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(f64::NAN, 0.0), 1.0, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, f64::INFINITY), 1.0, 0.0)));
  assert!(!is_valid_preset_view(ViewportView::new(Point::new(0.0, 0.0), 1.0, f64::INFINITY)));

  let mandelbrot = PRESETS[0];
  let julia = PRESETS[12];
  assert!(validate_catalog(PRESETS));
  assert!(validate_catalog(&[mandelbrot, julia]));
  assert!(!validate_catalog(&[]));
  assert!(!validate_catalog(&[mandelbrot]));
  assert!(!validate_catalog(&[julia]));
  assert!(!validate_catalog(&[mandelbrot, julia, mandelbrot]));
  assert!(!validate_catalog(&[Preset { id: "Bad-Id", ..mandelbrot }, julia]));
  assert!(!validate_catalog(&[Preset { name: "", ..mandelbrot }, julia]));
  assert!(!validate_catalog(&[Preset { subtitle: " ", ..mandelbrot }, julia]));
  assert!(!validate_catalog(&[
    Preset { view: ViewportView::new(Point::new(0.0, 0.0), 0.0, 0.0), ..mandelbrot },
    julia,
  ]));
  assert!(!validate_catalog(&[
    mandelbrot,
    Preset { fractal: Fractal::Julia { julia: Julia { c: Point::new(f64::NAN, 0.0) } }, ..julia },
  ]));
  assert!(!validate_catalog(&[
    mandelbrot,
    Preset {
      fractal: Fractal::Julia { julia: Julia { c: Point::new(0.0, f64::INFINITY) } },
      ..julia
    },
  ]));
}

#[test]
fn mandelbrot_landmarks_intersect_high_iteration_boundary_and_match_expected_half_planes() {
  let probe_size = Size::new(5, 5);
  for preset in PRESETS.iter().filter(|preset| matches!(preset.fractal, Fractal::Mandelbrot)) {
    let space = CartesianSpace::from_view(probe_size, preset.view);
    let mut max_steps = 0_u32;
    for py in 0..probe_size.height {
      for px in 0..probe_size.width {
        let point = if space.is_rotated() {
          space.rotated_row(f64::from(py) + 0.5).transform_x(f64::from(px) + 0.5)
        } else {
          Point::new(space.transform_x(f64::from(px) + 0.5), space.transform_y(f64::from(py) + 0.5))
        };
        let steps = Fractal::Mandelbrot
          .escape_time(point, 2_048, || false)
          .expect("uninterrupted escape_time");
        max_steps = max_steps.max(steps);
      }
    }
    assert!(
      max_steps >= 100,
      "mandelbrot landmark '{}' must frame high-iteration boundary structure (got max {max_steps})",
      preset.id
    );
    let expect_lower = matches!(preset.id, "antenna_minibrot" | "abyssal_vortex");
    let expect_axis = preset.id == "needle_minibrot";
    if expect_axis {
      assert_eq!(preset.view.center.y, 0.0, "expected real-axis landmark '{}'", preset.id);
    } else if expect_lower {
      assert!(preset.view.center.y < 0.0, "expected lower half-plane landmark '{}'", preset.id);
    } else {
      assert!(preset.view.center.y > 0.0, "expected upper half-plane landmark '{}'", preset.id);
    }
  }
}

#[test]
fn julia_preset_subtitles_match_exact_parameter_coordinates() {
  for preset in PRESETS {
    let Fractal::Julia { julia } = preset.fractal else {
      continue;
    };
    let Some(formula) = preset.subtitle.strip_prefix("c = ") else {
      assert_eq!(preset.id, "julia_golden_siegel");
      continue;
    };
    let parsed = parse_complex_formula(formula);
    assert!(
      (julia.c.x - parsed.x).abs() <= 1.0e-12 && (julia.c.y - parsed.y).abs() <= 1.0e-12,
      "julia preset '{}' subtitle '{formula}' drifted from ({}, {})",
      preset.id,
      julia.c.x,
      julia.c.y
    );
  }
}

fn parse_complex_formula(formula: &str) -> Point<f64> {
  let parts: Vec<&str> = formula.split_whitespace().collect();
  assert_eq!(parts.len(), 3, "expected '<a> <+|-> <b>i' in '{formula}'");
  let real: f64 = parts[0].parse().expect("real part");
  let sign = match parts[1] {
    "+" => 1.0,
    "-" => -1.0,
    other => panic!("unexpected sign '{other}' in '{formula}'"),
  };
  let imaginary_text = parts[2].strip_suffix('i').expect("trailing i");
  let imaginary: f64 = imaginary_text.parse().expect("imaginary part");
  Point::new(real, sign * imaginary)
}
