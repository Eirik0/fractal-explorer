use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::{Point, SafeImage, TaskControl, ViewTransform, ViewportView};
use proptest::prelude::*;

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;
use crate::render::{FrameCursor, FrameUpdate, RenderStrategy, RenderTask, RenderWork};

fn non_zero(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

fn drain_active_workers(coordinator: &mut RenderCoordinator) {
  let active_ids: Vec<usize> = coordinator
    .scheduler
    .active_worker_entries()
    .map(|entry| usize::try_from(entry.worker_id).unwrap())
    .collect();
  for id in active_ids {
    coordinator.reclaim_worker(id);
  }
}

fn apply_trace_command(
  coordinator: &mut RenderCoordinator,
  frame_state: &mut FrameState,
  queue: &mut VecDeque<WorkerAssignment>,
  seq: u32,
  command: RenderCommand,
) {
  match coordinator.begin_command(seq, command) {
    BeginCommand::Drain { batch } => {
      queue.clear();
      drain_active_workers(coordinator);
      queue.extend(coordinator.finish_batch(batch, frame_state));
    }
    BeginCommand::AcknowledgeNoOp { seq } => frame_state.acknowledge_seq(seq),
  }
}

#[derive(Default)]
struct ClientMirror {
  pixels: Vec<u32>,
  size: Option<Size<u32>>,
  surface_epoch: u32,
  pan_x: i32,
  pan_y: i32,
}

impl ClientMirror {
  fn apply(&mut self, update: &FrameUpdate) {
    let image_size = update.image.size();
    let resized = self.size != Some(image_size);
    if resized {
      self.size = Some(image_size);
      self.pixels.clear();
      self.pixels.resize(usize::try_from(image_size.area()).unwrap(), 0);
      self.surface_epoch = update.surface_epoch;
      self.pan_x = update.pan_x;
      self.pan_y = update.pan_y;
    } else if self.surface_epoch != update.surface_epoch {
      self.surface_epoch = update.surface_epoch;
      self.pan_x = update.pan_x;
      self.pan_y = update.pan_y;
    } else if self.pan_x != update.pan_x || self.pan_y != update.pan_y {
      let dx = update.pan_x - self.pan_x;
      let dy = update.pan_y - self.pan_y;
      self.shift_clear(image_size, dx, dy);
      self.pan_x = update.pan_x;
      self.pan_y = update.pan_y;
    }

    let stride = image_size.width as usize;
    let mut tile_bytes = Vec::new();
    for &tile in &update.tiles {
      let rect = tile.rect;
      let step = u32::from(tile.step);
      let grid_columns = rect.size.width.div_ceil(step);
      let grid_rows = rect.size.height.div_ceil(step);
      tile_bytes.clear();
      update.image.append_rect_strided_le_bytes(rect, tile.step, &mut tile_bytes);
      let words = tile_bytes.as_chunks::<4>().0;
      for grid_row in 0..grid_rows {
        let row_start = rect.origin.y + grid_row * step;
        let row_end = (row_start + step).min(rect.origin.y + rect.size.height);
        for grid_column in 0..grid_columns {
          let word_index = (grid_row as usize) * (grid_columns as usize) + (grid_column as usize);
          let color = u32::from_le_bytes(words[word_index]);
          let column_start = rect.origin.x + grid_column * step;
          let column_end = (column_start + step).min(rect.origin.x + rect.size.width);
          for py in row_start..row_end {
            let row_offset = (py as usize) * stride;
            for px in column_start..column_end {
              self.pixels[row_offset + (px as usize)] = color;
            }
          }
        }
      }
    }
  }

  fn shift_clear(&mut self, size: Size<u32>, dx: i32, dy: i32) {
    let width = size.width as usize;
    let width_i64 = i64::from(size.width);
    let height_i64 = i64::from(size.height);
    let previous = self.pixels.clone();
    for row in 0..size.height {
      let source_row_i64 = i64::from(row) - i64::from(dy);
      for column in 0..size.width {
        let source_column_i64 = i64::from(column) - i64::from(dx);
        let pixel = if source_row_i64 >= 0
          && source_row_i64 < height_i64
          && source_column_i64 >= 0
          && source_column_i64 < width_i64
        {
          let source_row = usize::try_from(source_row_i64).unwrap();
          let source_column = usize::try_from(source_column_i64).unwrap();
          previous[source_row * width + source_column]
        } else {
          0
        };
        self.pixels[(row as usize) * width + (column as usize)] = pixel;
      }
    }
  }
}

#[derive(Clone, Copy, Debug)]
enum CoordTraceOp {
  IntegerPan { dx: i32, dy: i32 },
  FractionalPan { dx: f64, dy: f64 },
  Pause,
  ResetView,
  Rotate { delta_rotation: f64 },
  SetSize { width: u32, height: u32 },
  SetView { center_x: f64, center_y: f64, span: f64, rotation: f64 },
  StepWorker { force_yield: bool },
  Zoom { factor: f64 },
}

fn coord_trace_op_strategy() -> impl Strategy<Value = CoordTraceOp> {
  prop_oneof![
    (4_u32..=12, 4_u32..=12).prop_map(|(width, height)| CoordTraceOp::SetSize { width, height }),
    (-8_i32..=8, -8_i32..=8).prop_map(|(dx, dy)| CoordTraceOp::IntegerPan { dx, dy }),
    (-5.5_f64..=5.5, -5.5_f64..=5.5).prop_map(|(dx, dy)| CoordTraceOp::FractionalPan { dx, dy }),
    (-0.5_f64..=0.5).prop_map(|factor| CoordTraceOp::Zoom { factor }),
    (-1.5_f64..=1.5).prop_map(|delta_rotation| CoordTraceOp::Rotate { delta_rotation }),
    (-1.0_f64..=1.0, -1.0_f64..=1.0, 0.5_f64..=4.0, -std::f64::consts::PI..=std::f64::consts::PI,)
      .prop_map(|(center_x, center_y, span, rotation)| CoordTraceOp::SetView {
        center_x,
        center_y,
        span,
        rotation,
      }),
    Just(CoordTraceOp::ResetView),
    Just(CoordTraceOp::Pause),
    any::<bool>().prop_map(|force_yield| CoordTraceOp::StepWorker { force_yield }),
  ]
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(16))]

  #[test]
  fn prop_coordinator_stateful_trace_conserves_workers_and_matches_scanline_oracle(
    max_threads in 1_u32..=4,
    two_tier in any::<bool>(),
    ops in proptest::collection::vec(coord_trace_op_strategy(), 1..=16),
  ) {
    let mut base_config = RenderConfig::new(non_zero(max_threads));
    base_config.max_iterations = 8;
    base_config.strategy = RenderStrategy::Scanline;
    let pass_1x = pass_mask(1, 1);
    base_config.passes =
      if two_tier { union_masks(union_masks(pass_mask(2, 1), pass_1x), pass_mask(1, 2)) } else { pass_1x };

    let mut coordinator = RenderCoordinator::new(base_config);
    let mut frame_state = FrameState::new();
    let mut cursor = FrameCursor::new();
    let mut queue: VecDeque<WorkerAssignment> = VecDeque::new();
    let mut last_render_id = 0_u32;
    let mut next_seq = 0_u32;
    let mut mirror = ClientMirror::default();

    for op in ops {
      let command = match op {
        CoordTraceOp::SetSize { width, height } => {
          Some(RenderCommand::SetSize { size: Size::new(width, height) })
        }
        CoordTraceOp::IntegerPan { dx, dy } => Some(RenderCommand::TransformView {
          transform: ViewTransform {
            offset: Point::new(f64::from(dx), f64::from(dy)),
            ..ViewTransform::default()
          },
        }),
        CoordTraceOp::FractionalPan { dx, dy } => Some(RenderCommand::TransformView {
          transform: ViewTransform { offset: Point::new(dx, dy), ..ViewTransform::default() },
        }),
        CoordTraceOp::Zoom { factor } => Some(RenderCommand::TransformView {
          transform: ViewTransform {
            anchor: Point::new(2.0, 2.0),
            log_scale: factor,
            ..ViewTransform::default()
          },
        }),
        CoordTraceOp::Rotate { delta_rotation } => Some(RenderCommand::TransformView {
          transform: ViewTransform {
            anchor: Point::new(2.0, 2.0),
            delta_rotation,
            ..ViewTransform::default()
          },
        }),
        CoordTraceOp::SetView { center_x, center_y, span, rotation } => Some(
          RenderCommand::SetView { view: ViewportView::new(Point::new(center_x, center_y), span, rotation) },
        ),
        CoordTraceOp::ResetView => Some(RenderCommand::ResetView),
        CoordTraceOp::Pause => {
          if let Some(batch) = coordinator.begin_pause() {
            queue.clear();
            drain_active_workers(&mut coordinator);
            let assignments = coordinator.finish_batch(batch, &mut frame_state);
            prop_assert!(assignments.is_empty());
            prop_assert!(coordinator.is_all_workers_available());
          }
          None
        }
        CoordTraceOp::StepWorker { force_yield } => {
          if let Some(assignment) = queue.pop_front() {
            let result = if force_yield {
              RenderResult::Yield { work: Box::new(assignment.task.work) }
            } else {
              assignment.task.run()
            };
            queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
          }
          None
        }
      };
      if let Some(command) = command {
        next_seq += 1;
        apply_trace_command(&mut coordinator, &mut frame_state, &mut queue, next_seq, command);
      }

      let active_ids: Vec<usize> = coordinator
        .scheduler
        .active_worker_entries()
        .map(|entry| usize::try_from(entry.worker_id).unwrap())
        .collect();
      prop_assert_eq!(coordinator.is_all_workers_available(), active_ids.is_empty());
      let max_allowed = usize::try_from(coordinator.config.thread_count().get()).unwrap();
      for id in active_ids {
        prop_assert!(id < max_allowed);
      }
      if let Some(size) = coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size)
        && let Some(update) = cursor.poll(&mut frame_state, size)
      {
        prop_assert!(update.render_id >= last_render_id);
        last_render_id = update.render_id;
        mirror.apply(&update);
      }
    }

    while let Some(assignment) = queue.pop_front() {
      let result = assignment.task.run();
      queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
    }
    prop_assert!(coordinator.is_all_workers_available());

    if coordinator.has_valid_render
      && let Some(viewport) = coordinator.viewport.as_ref()
      && let Some(size) = viewport.allocated_image_size()
    {
      if let Some(update) = cursor.poll(&mut frame_state, size) {
        mirror.apply(&update);
      }
      let ref_image = Arc::new(SafeImage::new(size));
      let ref_work = RenderWork::new(
        ref_image.as_view(),
        RenderStrategy::Scanline,
        coordinator.config.passes,
      );
      let ref_control = Arc::new(TaskControl::new(
        ref_work.count_remaining_samples(coordinator.config.passes),
        ref_work.current_pass(),
        false,
      ));
      let mut ref_config = coordinator.config.clone();
      ref_config.strategy = RenderStrategy::Scanline;
      let ref_result = RenderTask {
        config: ref_config,
        work: ref_work,
        cartesian_space: viewport.cartesian_space(),
        control: ref_control,
      }
      .run();
      prop_assert!(matches!(ref_result, RenderResult::Complete));
      prop_assert_eq!(mirror.pixels, ref_image.pixels().collect::<Vec<_>>());
    }
  }
}
