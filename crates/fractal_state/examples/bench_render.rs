//! Standalone release benchmark timing canonical escape-time scenes and dirty-tile frame encoding.

#![forbid(unsafe_code)]

use std::env;
use std::hint::black_box;
use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, SafeImage, Size, TaskControl};
use fractal_engine::fractals::Fractal;
use fractal_engine::render::{
  BeginCommand,
  FrameCursor,
  FrameState,
  FrameUpdate,
  PassMask,
  RenderCommand,
  RenderConfig,
  RenderCoordinator,
  RenderResult,
  RenderStrategy,
  RenderTask,
  RenderWork,
};

const DEFAULT_DIMENSION: u32 = 512;
const ENCODE_REPEATS: u32 = 32;
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

#[derive(Clone, Copy, Debug)]
struct SceneSpec {
  name: &'static str,
  strategy_label: &'static str,
  bounds: Rect<f64>,
  max_iterations: u32,
  strategy: RenderStrategy,
  passes: PassMask,
}

#[derive(Clone, Copy, Debug)]
struct BenchRow {
  name: &'static str,
  strategy_label: &'static str,
  render_ms: f64,
  megapixels_per_second: f64,
  iterations_millions: Option<f64>,
  nanos_per_iter: Option<f64>,
  encode_ms: f64,
  encode_gib_per_second: f64,
}

fn main() {
  let dimension = parse_dimension(env::args().skip(1));
  let size = Size::new(dimension, dimension);
  println!(
    "fractal_explorer bench_render ({}x{}, encode repeats = {})",
    size.width, size.height, ENCODE_REPEATS
  );
  println!(
    "{:<20} {:<14} {:>11} {:>10} {:>11} {:>10} {:>11} {:>12}",
    "scene",
    "strategy",
    "render (ms)",
    "Mpx/s",
    "iters (M)",
    "ns/iter",
    "encode (ms)",
    "encode GiB/s"
  );
  println!("{}", "-".repeat(106));

  let mut frame_buffer = Vec::new();
  for scene in canonical_scenes() {
    let row = run_scene_benchmark(size, scene, &mut frame_buffer);
    print_row(row);
  }
  let progressive_row = run_progressive_benchmark(size, &mut frame_buffer);
  print_row(progressive_row);
}

fn parse_dimension(mut args: impl Iterator<Item = String>) -> u32 {
  let Some(first) = args.next() else {
    return DEFAULT_DIMENSION;
  };
  assert_eq!(first, "--size", "usage: bench_render [--size <pixels>]");
  let value = args.next().expect("missing <pixels> value after --size");
  assert!(args.next().is_none(), "unexpected trailing CLI arguments");
  let parsed: u32 = value.parse().expect("--size must be a positive u32");
  assert!(parsed >= 8, "--size must be at least 8 pixels");
  assert!(parsed <= 4_096, "--size must be at most 4096 pixels");
  parsed
}

const fn canonical_scenes() -> [SceneSpec; 4] {
  let single_pass = pass_1x();
  [
    SceneSpec {
      name: "exterior_band",
      strategy_label: "Scanline 1x",
      bounds: Rect::new(Point::new(-2.2, 0.65), Size::new(1.0, 0.7)),
      max_iterations: 2_000,
      strategy: RenderStrategy::Scanline,
      passes: single_pass,
    },
    SceneSpec {
      name: "boundary_cusp",
      strategy_label: "Scanline 1x",
      bounds: Rect::new(
        Point::new(0.250_025, -0.000_000_125),
        Size::new(0.000_000_25, 0.000_000_25),
      ),
      max_iterations: 2_000,
      strategy: RenderStrategy::Scanline,
      passes: single_pass,
    },
    SceneSpec {
      name: "period3_scanline",
      strategy_label: "Scanline 1x",
      bounds: Rect::new(Point::new(-0.135, 0.735), Size::new(0.016, 0.016)),
      max_iterations: 4_000,
      strategy: RenderStrategy::Scanline,
      passes: single_pass,
    },
    SceneSpec {
      name: "period3_mariani",
      strategy_label: "Mariani 1x",
      bounds: Rect::new(Point::new(-0.135, 0.735), Size::new(0.016, 0.016)),
      max_iterations: 4_000,
      strategy: RenderStrategy::MarianiSilver,
      passes: single_pass,
    },
  ]
}

const fn pass_1x() -> PassMask {
  PassMask::try_new(1_u16 << 5).expect("1x pass bit is valid")
}

fn run_scene_benchmark(size: Size<u32>, scene: SceneSpec, frame_buffer: &mut Vec<u8>) -> BenchRow {
  let one_thread = NonZeroU32::new(1).expect("1 is non-zero");
  let mut config = RenderConfig::new(one_thread);
  config.fractal = Fractal::Mandelbrot;
  config.max_iterations = scene.max_iterations;
  config.strategy = scene.strategy;
  config.passes = scene.passes;

  let space = CartesianSpace::new(size, black_box(scene.bounds));
  let total_iterations = count_pure_escape_iterations(size, space, &config);

  let image = Arc::new(SafeImage::new(size));
  let ((), render_seconds) = measure_seconds(|| {
    let work = RenderWork::new(image.as_view(), config.strategy, config.passes);
    let remaining = work.count_remaining_samples(config.passes);
    let control = Arc::new(TaskControl::new(remaining, work.current_pass(), false));
    let task = RenderTask { config: config.clone(), work, cartesian_space: space, control };
    let result = task.run();
    assert!(matches!(result, RenderResult::Complete), "single-worker benchmark must complete");
  });

  let (encoded_bytes, encode_seconds) =
    encode_dirty_frame(&image, space, scene.passes, frame_buffer);
  build_bench_row(
    scene.name,
    scene.strategy_label,
    size,
    (render_seconds, total_iterations),
    (encode_seconds, encoded_bytes),
  )
}

fn run_progressive_benchmark(size: Size<u32>, frame_buffer: &mut Vec<u8>) -> BenchRow {
  let one_thread = NonZeroU32::new(1).expect("1 is non-zero");
  let mut config = RenderConfig::new(one_thread);
  config.max_iterations = 2_000;
  config.strategy = RenderStrategy::FloodFillBreadthFirst;
  config.passes = PassMask::try_new((1_u16 << 7) - 1).expect("1/4096..4x mask is valid");

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let ((), render_seconds) = measure_seconds(|| {
    let BeginCommand::Drain { batch } =
      coordinator.begin_command(1, RenderCommand::SetSize { size })
    else {
      panic!("initial size must start a render");
    };
    let mut queue = coordinator.finish_batch(batch, &mut frame_state);
    while let Some(assignment) = queue.pop() {
      let result = assignment.task.run();
      queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
    }
  });

  frame_state.begin_session();
  let mut cursor = FrameCursor::new();
  let frame = cursor.poll(&mut frame_state, size).expect("completed render produces frame");
  let (encoded_bytes, encode_seconds) = measure_encode_repeats(&frame, frame_buffer);

  build_bench_row(
    "progressive_flood",
    "FloodFill 4x",
    size,
    (render_seconds, None),
    (encode_seconds, encoded_bytes),
  )
}

fn count_pure_escape_iterations(
  size: Size<u32>,
  space: CartesianSpace,
  config: &RenderConfig,
) -> Option<f64> {
  if !matches!(config.strategy, RenderStrategy::Scanline) {
    return None;
  }
  let mut total_iterations = 0.0_f64;
  for py in 0..size.height {
    let cy = space.transform_y(f64::from(py) + 0.5);
    let mut row_iterations = 0_u32;
    for px in 0..size.width {
      let cx = space.transform_x(f64::from(px) + 0.5);
      let steps = config
        .fractal
        .escape_time(Point::new(cx, cy), config.max_iterations, || false)
        .expect("never cancelled");
      if steps >= config.max_iterations {
        return None;
      }
      row_iterations = row_iterations.saturating_add(steps);
    }
    total_iterations += f64::from(row_iterations);
  }
  Some(total_iterations.max(1.0))
}

fn encode_dirty_frame(
  image: &Arc<SafeImage>,
  space: CartesianSpace,
  passes: PassMask,
  frame_buffer: &mut Vec<u8>,
) -> (u32, f64) {
  image.mark_all_dirty();
  let mut tiles = Vec::new();
  image.drain_dirty_tiles(|tile| tiles.push(tile));
  let enabled_passes = u32::from(passes.bits());
  let mut pass_progress = [0_u8; fractal_engine::render::PASS_COUNT];
  for (pass_index, progress) in pass_progress.iter_mut().enumerate() {
    if (enabled_passes & (1_u32 << pass_index)) != 0 {
      *progress = u8::MAX;
    }
  }
  let frame = FrameUpdate {
    render_id: 1,
    acknowledged_seq: 1,
    pass_index: 5,
    completed_passes: enabled_passes,
    enabled_passes,
    pass_progress,
    viewport_pose: space.pose(),
    image: Arc::clone(image),
    workers: Vec::new(),
    splits: Vec::new(),
    completed: Vec::new(),
    tiles,
  };
  measure_encode_repeats(&frame, frame_buffer)
}

fn measure_encode_repeats(frame: &FrameUpdate, frame_buffer: &mut Vec<u8>) -> (u32, f64) {
  fractal_state::frame_codec::encode_frame_into(1, frame, frame_buffer);
  let (bytes_per_frame, total_seconds) = measure_seconds(|| {
    for seq in 0..ENCODE_REPEATS {
      fractal_state::frame_codec::encode_frame_into(seq, black_box(frame), frame_buffer);
      black_box(frame_buffer.as_slice());
    }
    u32::try_from(frame_buffer.len()).expect("encoded frame byte length fits in u32")
  });
  (bytes_per_frame, total_seconds / f64::from(ENCODE_REPEATS))
}

#[cfg(not(target_arch = "wasm32"))]
fn measure_seconds<T>(run: impl FnOnce() -> T) -> (T, f64) {
  let start = std::time::Instant::now();
  let output = black_box(run());
  (output, start.elapsed().as_secs_f64().max(f64::MIN_POSITIVE))
}

#[cfg(target_arch = "wasm32")]
fn measure_seconds<T>(run: impl FnOnce() -> T) -> (T, f64) {
  (black_box(run()), 1.0e-9)
}

fn build_bench_row(
  name: &'static str,
  strategy_label: &'static str,
  size: Size<u32>,
  (render_seconds, total_iterations): (f64, Option<f64>),
  (encode_seconds, encoded_bytes): (f64, u32),
) -> BenchRow {
  let pixels = f64::from(size.width) * f64::from(size.height);
  BenchRow {
    name,
    strategy_label,
    render_ms: render_seconds * 1_000.0,
    megapixels_per_second: (pixels / 1_000_000.0) / render_seconds,
    iterations_millions: total_iterations.map(|iters| iters / 1_000_000.0),
    nanos_per_iter: total_iterations.map(|iters| (render_seconds * 1_000_000_000.0) / iters),
    encode_ms: encode_seconds * 1_000.0,
    encode_gib_per_second: (f64::from(encoded_bytes) / BYTES_PER_GIB) / encode_seconds,
  }
}

fn print_row(row: BenchRow) {
  let iterations_column =
    row.iterations_millions.map_or_else(|| "—".to_owned(), |v| format!("{v:.2}"));
  let nanos_column = row.nanos_per_iter.map_or_else(|| "—".to_owned(), |v| format!("{v:.3}"));
  println!(
    "{:<20} {:<14} {:>11.2} {:>10.2} {:>11} {:>10} {:>11.3} {:>12.2}",
    row.name,
    row.strategy_label,
    row.render_ms,
    row.megapixels_per_second,
    iterations_column,
    nanos_column,
    row.encode_ms,
    row.encode_gib_per_second
  );
}
