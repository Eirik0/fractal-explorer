// cSpell:words tEXt
//! Generates static 16x supersampled RGB PNG assets (Mandelbrot c-map and curated preset
//! thumbnails) using `fractal_engine`'s native renderer and `Palette::default()`.

#![forbid(unsafe_code)]

mod png_encoder;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, fs};

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, Size, TaskControl, ViewportView};
use fractal_engine::fractals::Fractal;
use fractal_engine::render::{
  PassMask,
  RenderConfig,
  RenderResult,
  RenderStrategy,
  RenderTask,
  RenderWork,
};
use fractal_state::presets::{PRESETS, Preset};

use self::png_encoder::encode_rgb_png;

const MAP_SIZE: u32 = 240;
const MAP_CENTER_X: f64 = -0.75;
const MAP_CENTER_Y: f64 = 0.0;
const MAP_SPAN: f64 = 2.8;
const MAP_MAX_ITERATIONS: u32 = 2_048;
const MAP_VIEW_CHUNK_KEYWORD: &str = "fractal-map-view";
const DEFAULT_MAP_PATH: &str =
  "fractal-explorer-ui/src/core_dom/settings/julia_map/mandelbrot_map.png";

const THUMBNAIL_WIDTH: u32 = 192;
const THUMBNAIL_HEIGHT: u32 = 128;
const THUMBNAIL_MAX_ITERATIONS: u32 = 100_000;
const DEFAULT_PRESETS_ROOT: &str = "fractal-explorer-ui/src/core_dom/hud/presets";

// Pass bit 7 selects `RenderPass { step: 1, samples: 4 }` (16x supersampling).
const PASS_16X: PassMask = PassMask::try_new(1_u16 << 7).expect("16x pass bit is valid");

#[derive(Debug, Eq, PartialEq)]
struct GeneratorOptions {
  map_output: PathBuf,
  presets_root: PathBuf,
}

fn main() {
  let options = parse_options(env::args().skip(1));
  let map_png = generate_mandelbrot_map_png(MAP_SIZE);
  write_file_atomic_parent(&options.map_output, &map_png);
  println!(
    "Wrote {} ({}x{}, {} bytes)",
    options.map_output.display(),
    MAP_SIZE,
    MAP_SIZE,
    map_png.len()
  );

  let mut total_preset_bytes = 0_usize;
  for preset in PRESETS {
    let png_bytes = generate_preset_thumbnail_png(
      preset,
      Size::new(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT),
      THUMBNAIL_MAX_ITERATIONS,
    );
    let output_path = preset_thumbnail_path(&options.presets_root, preset);
    write_file_atomic_parent(&output_path, &png_bytes);
    total_preset_bytes += png_bytes.len();
    println!(
      "Wrote {} ({}x{}, {} bytes)",
      output_path.display(),
      THUMBNAIL_WIDTH,
      THUMBNAIL_HEIGHT,
      png_bytes.len()
    );
  }
  println!("Generated {} preset thumbnails ({} bytes total)", PRESETS.len(), total_preset_bytes);
}

fn parse_options(mut args: impl Iterator<Item = String>) -> GeneratorOptions {
  let workspace_root = workspace_root_path();
  let mut map_output = workspace_root.join(DEFAULT_MAP_PATH);
  let mut presets_root = workspace_root.join(DEFAULT_PRESETS_ROOT);
  while let Some(flag) = args.next() {
    match flag.as_str() {
      "--map-output" => {
        let value = args.next().expect("missing <path> after --map-output");
        map_output = PathBuf::from(value);
      }
      "--presets-root" => {
        let value = args.next().expect("missing <path> after --presets-root");
        presets_root = PathBuf::from(value);
      }
      other => {
        panic!(
          "unexpected argument '{other}'; usage: generate_assets [--map-output <path>] [--presets-root <path>]"
        );
      }
    }
  }
  GeneratorOptions { map_output, presets_root }
}

fn generate_mandelbrot_map_png(dimension: u32) -> Vec<u8> {
  let view = ViewportView::new(Point::new(MAP_CENTER_X, MAP_CENTER_Y), MAP_SPAN, 0.0);
  let rgb =
    render_rgb_16x(Fractal::Mandelbrot, view, Size::new(dimension, dimension), MAP_MAX_ITERATIONS);
  let framing = format!("{MAP_CENTER_X},{MAP_CENTER_Y},{MAP_SPAN}");
  encode_rgb_png(dimension, dimension, &rgb, Some((MAP_VIEW_CHUNK_KEYWORD, &framing)))
}

fn generate_preset_thumbnail_png(preset: &Preset, size: Size<u32>, max_iterations: u32) -> Vec<u8> {
  let rgb = render_rgb_16x(preset.fractal, preset.view, size, max_iterations);
  encode_rgb_png(size.width, size.height, &rgb, None)
}

fn render_rgb_16x(
  fractal: Fractal,
  view: ViewportView,
  size: Size<u32>,
  max_iterations: u32,
) -> Vec<u8> {
  let one_thread = NonZeroU32::new(1).expect("1 is non-zero");
  let mut config = RenderConfig::new(one_thread);
  config.fractal = fractal;
  config.max_iterations = max_iterations;
  config.strategy = RenderStrategy::FloodFillBreadthFirst;
  config.passes = PASS_16X;

  let space = CartesianSpace::from_view(size, view);
  let image = Arc::new(SafeImage::new(size));
  let work = RenderWork::new(image.as_view(), config.strategy, config.passes);
  let remaining = work.count_remaining_samples(config.passes);
  let control = Arc::new(TaskControl::new(remaining, work.current_pass(), false));
  let task = RenderTask { config, work, cartesian_space: space, control };
  let result = task.run();
  assert!(matches!(result, RenderResult::Complete), "static asset render must complete");

  let pixel_count = usize::try_from(size.area()).expect("pixel count fits in usize");
  let mut rgba = vec![[0_u8; 4]; pixel_count];
  image.copy_rect_le_bytes(Rect::new(Point::new(0, 0), size), &mut rgba);
  let mut rgb = Vec::with_capacity(pixel_count * 3);
  for [red, green, blue, _] in rgba {
    rgb.extend_from_slice(&[red, green, blue]);
  }
  rgb
}

fn workspace_root_path() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR"))
    .parent()
    .and_then(Path::parent)
    .expect("fractal_state manifest must live two levels below workspace root")
    .to_path_buf()
}

fn preset_thumbnail_path(root: &Path, preset: &Preset) -> PathBuf {
  let family = match preset.fractal {
    Fractal::Mandelbrot => "mandelbrot",
    Fractal::Julia { .. } => "julia",
  };
  root.join(family).join(format!("{}.png", preset.id))
}

fn write_file_atomic_parent(path: &Path, bytes: &[u8]) {
  if let Some(parent) = path.parent()
    && !parent.as_os_str().is_empty()
  {
    fs::create_dir_all(parent).expect("failed to create asset output directory");
  }
  let file_name = path
    .file_name()
    .and_then(|name| name.to_str())
    .expect("asset output path must have a valid UTF-8 filename");
  let temp_path = path.with_file_name(format!("{file_name}.tmp"));
  if let Err(error) = fs::write(&temp_path, bytes) {
    drop(fs::remove_file(&temp_path));
    panic!("failed to write temporary PNG asset {}: {error}", temp_path.display());
  }
  if let Err(error) = fs::rename(&temp_path, path) {
    drop(fs::remove_file(&temp_path));
    panic!("failed to atomically replace PNG asset {}: {error}", path.display());
  }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
