//! Curated strictly geometric Mandelbrot and Julia presets with compile-time invariant checks.

use fractal_core::{Point, ViewportView};
use fractal_engine::fractals::{Fractal, Julia};

// Exact 53-bit IEEE-754 coordinates for the Golden-Mean Siegel Disk Julia set:
// `lambda = exp(2 * pi * i * (phi - 1))`, `c = lambda / 2 - lambda^2 / 4`, where
// `phi - 1 = (sqrt(5) - 1) / 2`.
const GOLDEN_MEAN_SIEGEL_CX: f64 = -0.390_540_870_218_400_06;
const GOLDEN_MEAN_SIEGEL_CY: f64 = -0.586_787_907_346_968_7;

/// Single curated strictly geometric landmark in the Mandelbrot or Julia plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
  pub id: &'static str,
  pub name: &'static str,
  pub subtitle: &'static str,
  pub fractal: Fractal,
  pub view: ViewportView,
}

/// Authoritative catalog of 12 deep `f64` Mandelbrot landmarks (`10^-4..10^-12`, sorted
/// shallow-to-deep) followed by 12 paired Julia varieties, delivered to UI hosts via
/// [`crate::wire::ServerMessage::Init`].
pub const PRESETS: &[Preset] = &[
  // --- Mandelbrot landmarks (10^-4 .. 10^-12, strictly shallow-to-deep) ---
  Preset {
    id: "elephant_valley",
    name: "Elephant Valley",
    subtitle: "Curled cusp trunks (10\u{207B}\u{2074})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(0.274_8, 0.006_3), 8.0e-4, 0.0),
  },
  Preset {
    id: "seahorse_valley",
    name: "Seahorse Valley",
    subtitle: "Cusp spirals (10\u{207B}\u{2074})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-0.745_428, 0.113_009), 6.0e-4, 0.0),
  },
  Preset {
    id: "scepter_valley",
    name: "Scepter Valley",
    subtitle: "Filament jewel cascade (10\u{207B}\u{2075})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-1.250_671_588_6, 0.020_120_360_2), 8.0e-5, 0.0),
  },
  Preset {
    id: "antenna_minibrot",
    name: "Antenna Minibrot",
    subtitle: "Real-axis satellite island (10\u{207B}\u{2075})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-1.768_808_2, -0.001_716_5), 2.0e-5, 0.0),
  },
  Preset {
    id: "seahorse_double_spiral",
    name: "Double Spiral",
    subtitle: "Rotated Seahorse vortex (10\u{207B}\u{2076})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-0.743_642_858_7, 0.131_826_121_8), 6.0e-6, 0.35),
  },
  Preset {
    id: "misiurewicz_starburst",
    name: "Misiurewicz Starburst",
    subtitle: "Pre-periodic dendrite star (10\u{207B}\u{2076})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(
      Point::new(-0.101_096_363_845_622_16, 0.956_286_510_809_141_6),
      1.5e-6,
      0.25,
    ),
  },
  Preset {
    id: "tendril_nebula",
    name: "Tendril Nebula",
    subtitle: "Period-3 filament web (10\u{207B}\u{2077})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-0.160_701_335_2, 1.037_566_498_6), 2.0e-7, 0.0),
  },
  Preset {
    id: "feigenbaum_island",
    name: "Feigenbaum Island",
    subtitle: "Deep antenna spiral (10\u{207B}\u{2078})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(
      Point::new(-1.749_204_633_459_424_5, 0.000_286_845_552_207_34),
      4.0e-8,
      0.0,
    ),
  },
  Preset {
    id: "cardioid_spiral",
    name: "Cardioid Spiral",
    subtitle: "Nested upper-cusp vortex (10\u{207B}\u{2079})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(
      Point::new(0.281_717_921_930_775, 0.577_105_284_148_850_5),
      5.0e-9,
      0.0,
    ),
  },
  Preset {
    id: "embedded_julia",
    name: "Embedded Julia",
    subtitle: "Deep Seahorse morph cluster (10\u{207B}\u{00B9}\u{2070})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(
      Point::new(-0.743_643_887_037_158_7, 0.131_825_904_205_311_98),
      3.0e-10,
      0.0,
    ),
  },
  Preset {
    id: "needle_minibrot",
    name: "Needle Minibrot",
    subtitle: "Deep real-axis satellite (10\u{207B}\u{00B9}\u{00B9})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(Point::new(-1.749_957_683_709_538, 0.0), 2.0e-11, 0.0),
  },
  Preset {
    id: "abyssal_vortex",
    name: "Abyssal Vortex",
    subtitle: "Near-f64-floor cusp spiral (10\u{207B}\u{00B9}\u{00B2})",
    fractal: Fractal::Mandelbrot,
    view: ViewportView::new(
      Point::new(0.360_240_443_437_614_36, -0.641_313_061_064_803_1),
      2.5e-12,
      0.0,
    ),
  },
  // --- Julia varieties (complementary 2-column visual pairs) ---
  Preset {
    id: "julia_golden_siegel",
    name: "Golden Siegel Disk",
    subtitle: "Golden mean (\u{03C6} \u{2212} 1) rotation",
    fractal: Fractal::Julia {
      julia: Julia { c: Point::new(GOLDEN_MEAN_SIEGEL_CX, GOLDEN_MEAN_SIEGEL_CY) },
    },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_siegel_implosion",
    name: "Siegel Implosion",
    subtitle: "c = -0.391 - 0.587i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.391, -0.587) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_spiral_galaxy",
    name: "Spiral Galaxy",
    subtitle: "c = -0.8 + 0.156i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0),
  },
  Preset {
    id: "julia_parabolic_implosion",
    name: "Parabolic Implosion",
    subtitle: "c = 0.250001 + 0i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(0.250_001, 0.0) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_douady_rabbit",
    name: "Douady Rabbit",
    subtitle: "c = -0.123 + 0.745i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.123, 0.745) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_dendrite",
    name: "Dendrite Lightning",
    subtitle: "c = 0 + 1i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(0.0, 1.0) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0),
  },
  Preset {
    id: "julia_dragon_swirl",
    name: "Dragon Swirl",
    subtitle: "c = -0.7269 + 0.1889i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.726_9, 0.188_9) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_elephant_lace",
    name: "Elephant Lace",
    subtitle: "c = 0.285 + 0.01i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(0.285, 0.01) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_frost_star",
    name: "Frost Star",
    subtitle: "c = -0.4 + 0.6i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.4, 0.6) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_cantor_lace",
    name: "Cantor Lace",
    subtitle: "c = -0.835 - 0.2321i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.835, -0.232_1) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.0, 0.0),
  },
  Preset {
    id: "julia_san_marco",
    name: "San Marco Dragon",
    subtitle: "c = -0.75 + 0i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-0.75, 0.0) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0),
  },
  Preset {
    id: "julia_basilica",
    name: "Basilica",
    subtitle: "c = -1 + 0i",
    fractal: Fractal::Julia { julia: Julia { c: Point::new(-1.0, 0.0) } },
    view: ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0),
  },
];

const fn validate_catalog(presets: &[Preset]) -> bool {
  let mut has_mandelbrot = false;
  let mut has_julia = false;
  let mut index = 0;
  while index < presets.len() {
    let preset = presets[index];
    if !is_valid_preset_id(preset.id)
      || !is_non_empty_trimmed(preset.name)
      || !is_non_empty_trimmed(preset.subtitle)
      || !is_valid_preset_view(preset.view)
    {
      return false;
    }

    match preset.fractal {
      Fractal::Mandelbrot => has_mandelbrot = true,
      Fractal::Julia { julia } => {
        if !julia.c.x.is_finite() || !julia.c.y.is_finite() {
          return false;
        }
        has_julia = true;
      }
    }

    let mut other = index + 1;
    while other < presets.len() {
      if str_bytes_eq(preset.id, presets[other].id) {
        return false;
      }
      other += 1;
    }
    index += 1;
  }

  has_mandelbrot && has_julia
}

const fn is_non_empty_trimmed(text: &str) -> bool {
  let bytes = text.as_bytes();
  !bytes.is_empty()
    && !bytes[0].is_ascii_whitespace()
    && !bytes[bytes.len() - 1].is_ascii_whitespace()
}

const fn is_valid_preset_id(id: &str) -> bool {
  let bytes = id.as_bytes();
  if bytes.is_empty() || !bytes[0].is_ascii_lowercase() || bytes[bytes.len() - 1] == b'_' {
    return false;
  }
  let mut index = 0;
  let mut previous_underscore = false;
  while index < bytes.len() {
    let byte = bytes[index];
    if byte == b'_' {
      if previous_underscore {
        return false;
      }
      previous_underscore = true;
    } else if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
      previous_underscore = false;
    } else {
      return false;
    }
    index += 1;
  }
  true
}

const fn str_bytes_eq(left: &str, right: &str) -> bool {
  let left_bytes = left.as_bytes();
  let right_bytes = right.as_bytes();
  if left_bytes.len() != right_bytes.len() {
    return false;
  }
  let mut index = 0;
  while index < left_bytes.len() {
    if left_bytes[index] != right_bytes[index] {
      return false;
    }
    index += 1;
  }
  true
}

const fn is_valid_preset_view(view: ViewportView) -> bool {
  view.center.x.is_finite()
    && view.center.y.is_finite()
    && view.rotation.is_finite()
    && view.span.is_finite()
    && view.span >= f64::MIN_POSITIVE
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Preset>();
  assert!(validate_catalog(PRESETS));
};

#[cfg(test)]
#[path = "presets_test.rs"]
mod tests;
