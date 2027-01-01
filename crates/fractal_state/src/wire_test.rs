use fractal_core::CartesianSpace;
use proptest::prelude::*;

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenSize {
  width: u32,
  height: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenView {
  center_x: f64,
  center_y: f64,
  span: f64,
  rotation: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenPose {
  center_x: f64,
  center_y: f64,
  scale_inv: f64,
  rotation: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenTransformInput {
  pan: Option<PanDelta>,
  anchored: Option<AnchoredTransform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenTransformCase {
  name: String,
  size: GoldenSize,
  initial_view: GoldenView,
  transform: GoldenTransformInput,
  #[serde(default)]
  expect_unchanged: bool,
  tolerance: f64,
  expected_pose: GoldenPose,
  expected_view: GoldenView,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenResizeCase {
  name: String,
  previous_size: GoldenSize,
  next_size: GoldenSize,
  initial_view: GoldenView,
  tolerance: f64,
  expected_pose: GoldenPose,
  expected_view: GoldenView,
}

#[derive(Deserialize)]
struct GoldenCartesianSpaceSuite {
  transforms: Vec<GoldenTransformCase>,
  resizes: Vec<GoldenResizeCase>,
}

fn assert_golden_close(actual: f64, expected: f64, tolerance: f64, label: &str) {
  let allowed = tolerance * expected.abs().max(1.0);
  assert!(
    (actual - expected).abs() <= allowed,
    "{label}: expected {expected:?}, got {actual:?} (allowed <= {allowed:?})",
  );
}

#[test]
fn golden_cartesian_space_transforms_and_resizes() {
  let raw = include_str!("cartesian-space.golden.json");
  let suite: GoldenCartesianSpaceSuite =
    serde_json::from_str(raw).expect("valid cartesian-space.golden.json");
  assert!(!suite.transforms.is_empty());
  assert!(!suite.resizes.is_empty());

  for case in suite.transforms {
    let size = Size::new(case.size.width, case.size.height);
    let mut space = CartesianSpace::from_view(
      size,
      ViewportView::new(
        Point::new(case.initial_view.center_x, case.initial_view.center_y),
        case.initial_view.span,
        case.initial_view.rotation,
      ),
    );
    let initial_pose = space.pose();
    let command = ClientCommand::try_from(ClientMessage::TransformView {
      pan: case.transform.pan,
      anchored: case.transform.anchored,
    })
    .expect("valid golden transform");
    let ClientCommand::TransformView { transform } = command else {
      unreachable!("expected TransformView");
    };
    space.transform_view(transform);
    let pose = space.pose();
    if case.expect_unchanged {
      assert_eq!(
        pose, initial_pose,
        "{}: expected transform to be rejected at ULP floor",
        case.name
      );
    }
    let span = pose.scale_inv * (f64::from(size.width) * f64::from(size.height)).sqrt();
    assert_golden_close(pose.center.x, case.expected_pose.center_x, case.tolerance, &case.name);
    assert_golden_close(pose.center.y, case.expected_pose.center_y, case.tolerance, &case.name);
    assert_golden_close(pose.scale_inv, case.expected_pose.scale_inv, case.tolerance, &case.name);
    assert_golden_close(pose.rotation, case.expected_pose.rotation, case.tolerance, &case.name);
    assert_golden_close(span, case.expected_view.span, case.tolerance, &case.name);
  }

  for case in suite.resizes {
    let previous_size = Size::new(case.previous_size.width, case.previous_size.height);
    let next_size = Size::new(case.next_size.width, case.next_size.height);
    let mut space = CartesianSpace::from_view(
      previous_size,
      ViewportView::new(
        Point::new(case.initial_view.center_x, case.initial_view.center_y),
        case.initial_view.span,
        case.initial_view.rotation,
      ),
    );
    space.set_image_size(next_size);
    let pose = space.pose();
    let span = pose.scale_inv * (f64::from(next_size.width) * f64::from(next_size.height)).sqrt();
    assert_golden_close(pose.center.x, case.expected_pose.center_x, case.tolerance, &case.name);
    assert_golden_close(pose.center.y, case.expected_pose.center_y, case.tolerance, &case.name);
    assert_golden_close(pose.scale_inv, case.expected_pose.scale_inv, case.tolerance, &case.name);
    assert_golden_close(pose.rotation, case.expected_pose.rotation, case.tolerance, &case.name);
    assert_golden_close(span, case.expected_view.span, case.tolerance, &case.name);
  }
}

fn expected_golden_client_envelopes() -> Vec<ClientEnvelope> {
  vec![
    ClientEnvelope { seq: 1, command: ClientMessage::Resize { width: 1_920, height: 1_080 } },
    ClientEnvelope {
      seq: 2,
      command: ClientMessage::TransformView {
        pan: Some(PanDelta { dx: 12.5, dy: -4.25 }),
        anchored: Some(AnchoredTransform {
          anchor_x: 400.5,
          anchor_y: 300.25,
          log_scale: Some(0.125),
          delta_rotation: Some(-0.25),
        }),
      },
    },
    ClientEnvelope {
      seq: 3,
      command: ClientMessage::SetView {
        center_x: -0.75,
        center_y: 0.125,
        span: 2.5,
        rotation: 0.5,
      },
    },
    ClientEnvelope {
      seq: 4,
      command: ClientMessage::FractalSettings { fractal: FractalDescriptor::Mandelbrot },
    },
    ClientEnvelope {
      seq: 5,
      command: ClientMessage::FractalSettings {
        fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 },
      },
    },
    ClientEnvelope {
      seq: 6,
      command: ClientMessage::RenderSettings {
        max_iterations: 50_000,
        strategy: RenderStrategyDescriptor::FloodFillDepthFirst,
        pass_mask: 1_045,
      },
    },
    ClientEnvelope {
      seq: 7,
      command: ClientMessage::ColorSettings {
        palette: vec![ColorStep { r: 0, g: 128, b: 255, steps: 256 }],
      },
    },
    ClientEnvelope { seq: 8, command: ClientMessage::ThreadSettings { thread_count: 16 } },
    ClientEnvelope { seq: 9, command: ClientMessage::ResetView },
  ]
}

#[test]
fn golden_client_messages_round_trip() {
  let raw = include_str!("client-messages.golden.json");
  let expected_values: Vec<serde_json::Value> =
    serde_json::from_str(raw).expect("valid golden json array");
  let decoded: Vec<ClientEnvelope> =
    serde_json::from_str(raw).expect("all golden envelopes deserialize");

  assert_eq!(decoded, expected_golden_client_envelopes());

  let re_serialized: Vec<serde_json::Value> = decoded
    .iter()
    .map(|envelope| serde_json::to_value(envelope).expect("serialize client envelope"))
    .collect();
  assert_eq!(re_serialized, expected_values);
  for (index, envelope) in decoded.into_iter().enumerate() {
    let sequenced = SequencedClientCommand::try_from(envelope).unwrap();
    assert_eq!(sequenced.seq, u32::try_from(index + 1).unwrap());
  }

  // JavaScript omits trailing `.0` for integer-valued floats; verify serde coerces integer JSON
  // numbers into f64.
  let integer_float: ClientEnvelope = serde_json::from_str(
    r#"{"seq":10,"command":{"type":"3","fractal":{"fractal":"0","cx":-1,"cy":0.25}}}"#,
  )
  .expect("valid integer-float julia json");
  assert_eq!(
    integer_float,
    ClientEnvelope {
      seq: 10,
      command: ClientMessage::FractalSettings {
        fractal: FractalDescriptor::Julia { cx: -1.0, cy: 0.25 },
      },
    }
  );
}

#[test]
fn golden_server_messages_round_trip() {
  let raw = include_str!("server-messages.golden.json");
  let expected_values: Vec<serde_json::Value> =
    serde_json::from_str(raw).expect("valid server golden json array");
  let decoded: Vec<ServerMessage> =
    serde_json::from_str(raw).expect("all golden server messages deserialize");

  assert_eq!(
    decoded,
    vec![
      ServerMessage::Init {
        threads: ThreadConfig { max_threads: 8, thread_count: 6 },
        fractal: FractalDescriptor::Mandelbrot,
        max_iterations: 100_000,
        strategy: RenderStrategyDescriptor::FloodFillBreadthFirst,
        pass_mask: 1_023,
        palette: vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }],
        presets: vec![PresetDescriptor {
          id: "seahorse_valley".to_owned(),
          name: "Seahorse Valley".to_owned(),
          subtitle: "Cusp spirals".to_owned(),
          fractal: FractalDescriptor::Mandelbrot,
          view: PresetView {
            center_x: -0.745_428,
            center_y: 0.113_009,
            span: 0.000_6,
            rotation: 0.35,
          },
        }],
      },
      ServerMessage::Init {
        threads: ThreadConfig { max_threads: 4, thread_count: 2 },
        fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 },
        max_iterations: 25_000,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 33,
        palette: vec![ColorStep { r: 12, g: 34, b: 56, steps: 128 }],
        presets: vec![PresetDescriptor {
          id: "julia_spiral_galaxy".to_owned(),
          name: "Spiral Galaxy".to_owned(),
          subtitle: "c = -0.8 + 0.156i".to_owned(),
          fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 },
          view: PresetView { center_x: 0.25, center_y: -0.25, span: 3.2, rotation: -0.5 },
        }],
      },
    ]
  );

  let re_serialized: Vec<serde_json::Value> = decoded
    .iter()
    .map(|message| serde_json::to_value(message).expect("serialize server message"))
    .collect();
  assert_eq!(re_serialized, expected_values);
}

#[test]
fn domain_conversions_and_serialize_server_init() {
  let julia_dto = FractalDescriptor::Julia { cx: -0.8, cy: 0.156 };
  let domain_fractal = Fractal::from(julia_dto);
  assert_eq!(FractalDescriptor::from(domain_fractal), julia_dto);
  assert_eq!(
    FractalDescriptor::from(Fractal::from(FractalDescriptor::Mandelbrot)),
    FractalDescriptor::Mandelbrot
  );

  for strategy_dto in [
    RenderStrategyDescriptor::Scanline,
    RenderStrategyDescriptor::FloodFillBreadthFirst,
    RenderStrategyDescriptor::FloodFillDepthFirst,
    RenderStrategyDescriptor::MarianiSilver,
  ] {
    assert_eq!(RenderStrategyDescriptor::from(RenderStrategy::from(strategy_dto)), strategy_dto);
  }

  let mut config = RenderConfig::new(NonZeroU32::new(8).unwrap());
  config.set_thread_count(NonZeroU32::new(4).unwrap());
  config.max_iterations = 25_000;
  config.palette =
    Arc::new(validate_palette(&[ColorStep { r: 0, g: 7, b: 100, steps: 32 }]).unwrap());

  let init = ServerMessage::from(config);
  let serialized = encode_server_message(&init);
  let round_tripped: ServerMessage = serde_json::from_str(&serialized).unwrap();
  assert_eq!(round_tripped, init);
  let ServerMessage::Init {
    threads,
    fractal,
    max_iterations,
    strategy,
    pass_mask,
    palette,
    presets,
  } = round_tripped;
  assert_eq!(threads, ThreadConfig { max_threads: 8, thread_count: 4 });
  assert_eq!(fractal, FractalDescriptor::Mandelbrot);
  assert_eq!(max_iterations, 25_000);
  assert_eq!(strategy, RenderStrategyDescriptor::FloodFillBreadthFirst);
  assert_eq!(pass_mask, PassMask::DEFAULT.bits());
  assert_eq!(palette, vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }]);
  assert_eq!(presets.len(), PRESETS.len());
  assert_eq!(presets[0], PresetDescriptor::from(&PRESETS[0]));
  assert_eq!(presets.last().unwrap(), &PresetDescriptor::from(PRESETS.last().unwrap()));
}

#[test]
fn client_command_into_render_command_lowers_all_variants() {
  let mut config = RenderConfig::new(NonZeroU32::new(8).unwrap());
  assert!(matches!(
    ClientCommand::Resize { size: Size::new(320, 200) }.into_render_command(&mut config),
    RenderCommand::SetSize { size } if size == Size::new(320, 200)
  ));
  let sample_transform = ViewTransform {
    offset: Point::new(1.5, -2.5),
    anchor: Point::new(10.0, 20.0),
    log_scale: 0.25,
    delta_rotation: -0.5,
  };
  assert!(matches!(
    ClientCommand::TransformView { transform: sample_transform }.into_render_command(&mut config),
    RenderCommand::TransformView { transform } if transform == sample_transform
  ));
  let sample_view = ViewportView::new(Point::new(-0.5, 0.25), 3.0, 0.5);
  assert!(matches!(
    ClientCommand::SetView { view: sample_view }.into_render_command(&mut config),
    RenderCommand::SetView { view } if view == sample_view
  ));
  assert!(matches!(
    ClientCommand::ResetView.into_render_command(&mut config),
    RenderCommand::ResetView
  ));
  let julia = Fractal::Julia { julia: Julia { c: Point::new(-0.4, 0.6) } };
  assert!(matches!(
    ClientCommand::FractalSettings { fractal: julia }.into_render_command(&mut config),
    RenderCommand::SetConfig { config: ref applied } if applied.fractal == julia
  ));
  let passes = PassMask::try_new(0b101).unwrap();
  assert!(matches!(
    ClientCommand::RenderSettings {
      max_iterations: 1_234,
      strategy: RenderStrategy::MarianiSilver,
      passes,
    }
    .into_render_command(&mut config),
    RenderCommand::SetConfig { config: ref applied }
      if applied.max_iterations == 1_234
        && applied.strategy == RenderStrategy::MarianiSilver
        && applied.passes == passes
  ));
  let custom_palette =
    Palette::new(&[fractal_core::ColorStep { color: Rgb::new(9, 8, 7), steps: 16 }]);
  assert!(matches!(
    ClientCommand::ColorSettings { palette: custom_palette.clone() }
      .into_render_command(&mut config),
    RenderCommand::SetConfig { config: ref applied } if *applied.palette == custom_palette
  ));
  assert!(matches!(
    ClientCommand::ThreadSettings { thread_count: NonZeroU32::new(99).unwrap() }
      .into_render_command(&mut config),
    RenderCommand::SetConfig { config: ref applied } if applied.thread_count().get() == 8
  ));
}

#[test]
fn resize_validation_bounds() {
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: 1, height: 1 }),
    Ok(ClientCommand::Resize { size: Size::new(1, 1) })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: 7_680, height: 4_320 }),
    Ok(ClientCommand::Resize { size: Size::new(7_680, 4_320) })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION, height: 2_048 }),
    Ok(ClientCommand::Resize { size: Size::new(MAX_IMAGE_DIMENSION, 2_048) })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: 0, height: 100 }),
    Err(WireValidationError::InvalidSize { width: 0, height: 100 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: 100, height: 0 }),
    Err(WireValidationError::InvalidSize { width: 100, height: 0 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION + 1, height: 1 }),
    Err(WireValidationError::InvalidSize { width: MAX_IMAGE_DIMENSION + 1, height: 1 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: 1, height: MAX_IMAGE_DIMENSION + 1 }),
    Err(WireValidationError::InvalidSize { width: 1, height: MAX_IMAGE_DIMENSION + 1 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::Resize { width: MAX_IMAGE_DIMENSION, height: 2_049 }),
    Err(WireValidationError::PixelAreaExceeded {
      width: MAX_IMAGE_DIMENSION,
      height: 2_049,
      area: u64::from(MAX_IMAGE_DIMENSION) * 2_049,
    })
  );
}

#[test]
fn render_settings_validation_bounds() {
  ClientCommand::try_from(ClientMessage::RenderSettings {
    max_iterations: 1,
    strategy: RenderStrategyDescriptor::Scanline,
    pass_mask: 1,
  })
  .unwrap();
  ClientCommand::try_from(ClientMessage::RenderSettings {
    max_iterations: MAX_ITERATIONS,
    strategy: RenderStrategyDescriptor::MarianiSilver,
    pass_mask: 0x1FFF,
  })
  .unwrap();
  assert_eq!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: 0,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 1,
    }),
    Err(WireValidationError::InvalidMaxIterations { max_iterations: 0 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: MAX_ITERATIONS + 1,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 1,
    }),
    Err(WireValidationError::InvalidMaxIterations { max_iterations: MAX_ITERATIONS + 1 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: 100,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 0,
    }),
    Err(WireValidationError::InvalidPassMask { pass_mask: 0 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: 100,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 0x2000,
    }),
    Err(WireValidationError::InvalidPassMask { pass_mask: 0x2000 })
  );
}

#[test]
fn color_and_thread_validation_bounds() {
  ClientCommand::try_from(ClientMessage::ColorSettings { palette: Vec::new() }).unwrap();
  let max_palette = vec![ColorStep { r: 1, g: 2, b: 3, steps: MAX_COLOR_STEPS }; MAX_PALETTE_STOPS];
  ClientCommand::try_from(ClientMessage::ColorSettings { palette: max_palette }).unwrap();
  let oversized_palette = vec![ColorStep { r: 1, g: 2, b: 3, steps: 1 }; MAX_PALETTE_STOPS + 1];
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ColorSettings { palette: oversized_palette }),
    Err(WireValidationError::TooManyPaletteStops { count: MAX_PALETTE_STOPS + 1 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ColorSettings {
      palette: vec![ColorStep { r: 0, g: 0, b: 0, steps: 0 }],
    }),
    Err(WireValidationError::InvalidColorStepCount { steps: 0 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ColorSettings {
      palette: vec![ColorStep { r: 0, g: 0, b: 0, steps: MAX_COLOR_STEPS + 1 }],
    }),
    Err(WireValidationError::InvalidColorStepCount { steps: MAX_COLOR_STEPS + 1 })
  );

  assert_eq!(
    ClientCommand::try_from(ClientMessage::ThreadSettings { thread_count: 1 }),
    Ok(ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ThreadSettings { thread_count: 0 }),
    Err(WireValidationError::InvalidThreadCount { thread_count: 0 })
  );
}

#[test]
fn parse_client_command_rejects_malformed_json_and_out_of_range_payloads() {
  assert!(matches!(parse_client_command("{not json"), Err(ClientMessageError::Json { .. })));
  assert!(matches!(
    parse_client_command(r#"{"seq":1,"command":{"type":"0","width":0,"height":10}}"#),
    Err(ClientMessageError::Validation {
      source: WireValidationError::InvalidSize { width: 0, height: 10 }
    })
  ));
  assert!(matches!(
    parse_client_command(
      r#"{"seq":2,"command":{"type":"4","maxIterations":100,"strategy":"0","passMask":0}}"#
    ),
    Err(ClientMessageError::Validation {
      source: WireValidationError::InvalidPassMask { pass_mask: 0 }
    })
  ));
  assert_eq!(
    parse_client_command(r#"{"seq":42,"command":{"type":"7"}}"#).unwrap(),
    SequencedClientCommand { seq: 42, command: ClientCommand::ResetView }
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::SetView {
      center_x: 0.0,
      center_y: 0.0,
      span: 0.0,
      rotation: 0.0,
    }),
    Err(WireValidationError::InvalidViewSpan { span: 0.0 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::SetView {
      center_x: 0.0,
      center_y: 0.0,
      span: f64::MIN_POSITIVE,
      rotation: 0.0,
    }),
    Ok(ClientCommand::SetView {
      view: ViewportView::new(Point::new(0.0, 0.0), f64::MIN_POSITIVE, 0.0),
    })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::SetView {
      center_x: 0.0,
      center_y: 0.0,
      span: -1.0,
      rotation: 0.0,
    }),
    Err(WireValidationError::InvalidViewSpan { span: -1.0 })
  );
}

#[test]
fn parse_client_command_handles_optional_transform_view_groups() {
  assert_eq!(
    parse_client_command(r#"{"seq":43,"command":{"type":"1"}}"#).unwrap(),
    SequencedClientCommand {
      seq: 43,
      command: ClientCommand::TransformView { transform: ViewTransform::default() },
    }
  );
  assert_eq!(
    parse_client_command(r#"{"seq":44,"command":{"type":"1","pan":{"dx":6.5,"dy":-3.25}}}"#)
      .unwrap(),
    SequencedClientCommand {
      seq: 44,
      command: ClientCommand::TransformView {
        transform: ViewTransform { offset: Point::new(6.5, -3.25), ..ViewTransform::default() },
      },
    }
  );
  assert_eq!(
    parse_client_command(
      r#"{"seq":45,"command":{"type":"1","anchored":{"anchorX":120,"anchorY":80,"logScale":0.5}}}"#
    )
    .unwrap(),
    SequencedClientCommand {
      seq: 45,
      command: ClientCommand::TransformView {
        transform: ViewTransform {
          anchor: Point::new(120.0, 80.0),
          log_scale: 0.5,
          ..ViewTransform::default()
        },
      },
    }
  );
  assert_eq!(
    parse_client_command(
      r#"{"seq":46,"command":{"type":"1","anchored":{"anchorX":120,"anchorY":80,"deltaRotation":-0.75}}}"#
    )
    .unwrap(),
    SequencedClientCommand {
      seq: 46,
      command: ClientCommand::TransformView {
        transform: ViewTransform {
          anchor: Point::new(120.0, 80.0),
          delta_rotation: -0.75,
          ..ViewTransform::default()
        },
      },
    }
  );
}

fn valid_client_envelope_strategy() -> impl Strategy<Value = ClientEnvelope> {
  let exact_float = (-40_000_i32..=40_000).prop_map(|n| f64::from(n) * 0.25);
  let julia_coord = (-4_096_i32..=4_096).prop_map(|n| f64::from(n) / 1_024.0);
  let resize = (1_u32..=MAX_IMAGE_DIMENSION, 1_u32..=MAX_IMAGE_DIMENSION)
    .prop_filter("area within limit", |(w, h)| u64::from(*w) * u64::from(*h) <= MAX_IMAGE_PIXELS)
    .prop_map(|(width, height)| ClientMessage::Resize { width, height });
  let pan = proptest::option::of(
    (exact_float.clone(), exact_float.clone()).prop_map(|(dx, dy)| PanDelta { dx, dy }),
  );
  let anchored = proptest::option::of(
    (
      exact_float.clone(),
      exact_float.clone(),
      proptest::option::of(exact_float.clone()),
      proptest::option::of(exact_float.clone()),
    )
      .prop_map(|(anchor_x, anchor_y, log_scale, delta_rotation)| AnchoredTransform {
        anchor_x,
        anchor_y,
        log_scale,
        delta_rotation,
      }),
  );
  let transform_view =
    (pan, anchored).prop_map(|(pan, anchored)| ClientMessage::TransformView { pan, anchored });
  let set_view = (
    exact_float.clone(),
    exact_float.clone(),
    (1_i32..=40_000).prop_map(|n| f64::from(n) * 0.25),
    exact_float,
  )
    .prop_map(|(center_x, center_y, span, rotation)| ClientMessage::SetView {
      center_x,
      center_y,
      span,
      rotation,
    });
  let fractal = prop_oneof![
    Just(FractalDescriptor::Mandelbrot),
    (julia_coord.clone(), julia_coord).prop_map(|(cx, cy)| FractalDescriptor::Julia { cx, cy }),
  ]
  .prop_map(|fractal| ClientMessage::FractalSettings { fractal });
  let render = (
    1_u32..=MAX_ITERATIONS,
    prop_oneof![
      Just(RenderStrategyDescriptor::Scanline),
      Just(RenderStrategyDescriptor::FloodFillBreadthFirst),
      Just(RenderStrategyDescriptor::FloodFillDepthFirst),
      Just(RenderStrategyDescriptor::MarianiSilver),
    ],
    1_u16..=0x1FFF_u16,
  )
    .prop_map(|(max_iterations, strategy, pass_mask)| ClientMessage::RenderSettings {
      max_iterations,
      strategy,
      pass_mask,
    });
  let color = proptest::collection::vec(
    (any::<u8>(), any::<u8>(), any::<u8>(), 1_u32..=MAX_COLOR_STEPS)
      .prop_map(|(r, g, b, steps)| ColorStep { r, g, b, steps }),
    0..=8,
  )
  .prop_map(|palette| ClientMessage::ColorSettings { palette });
  let threads =
    (1_u32..=512).prop_map(|thread_count| ClientMessage::ThreadSettings { thread_count });
  let reset = Just(ClientMessage::ResetView);
  (
    any::<u32>(),
    prop_oneof![resize, transform_view, set_view, fractal, render, color, threads, reset],
  )
    .prop_map(|(seq, command)| ClientEnvelope { seq, command })
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(48))]

  #[test]
  fn prop_parse_client_command_is_total_on_arbitrary_utf8(raw in ".*") {
    drop(parse_client_command(&raw));
  }

  #[test]
  fn prop_valid_client_envelopes_round_trip_through_json_and_validation(
    envelope in valid_client_envelope_strategy(),
  ) {
    let json = serde_json::to_string(&envelope).unwrap();
    let expected = SequencedClientCommand::try_from(envelope).unwrap();
    let parsed = parse_client_command(&json).unwrap();
    prop_assert_eq!(parsed, expected);
  }

  #[test]
  fn prop_invalid_render_and_resize_bounds_are_always_rejected(
    bad_dimension in (MAX_IMAGE_DIMENSION + 1)..=u32::MAX,
    bad_iter in (MAX_ITERATIONS + 1)..=u32::MAX,
    bad_mask in 0x2000_u16..=u16::MAX,
  ) {
    let bad_width = ClientCommand::try_from(ClientMessage::Resize { width: bad_dimension, height: 1 });
    let bad_height = ClientCommand::try_from(ClientMessage::Resize { width: 1, height: bad_dimension });
    let bad_iters = ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: bad_iter,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 1,
    });
    let bad_passes = ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: 10,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: bad_mask,
    });
    prop_assert!(bad_width.is_err());
    prop_assert!(bad_height.is_err());
    prop_assert!(bad_iters.is_err());
    prop_assert!(bad_passes.is_err());
  }
}
