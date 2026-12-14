use super::*;

#[test]
fn golden_client_messages_round_trip() {
  let raw = include_str!("client-messages.golden.json");
  let expected_values: Vec<serde_json::Value> =
    serde_json::from_str(raw).expect("valid golden json array");
  let decoded: Vec<ClientMessage> =
    serde_json::from_str(raw).expect("all golden messages deserialize");

  assert_eq!(
    decoded,
    vec![
      ClientMessage::Resize { width: 1_920, height: 1_080 },
      ClientMessage::Pan { dx: 12.5, dy: -4.25 },
      ClientMessage::Zoom { x: 400.5, y: 300.25, delta: -120.5 },
      ClientMessage::FractalSettings { fractal: FractalDescriptor::Mandelbrot },
      ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 } },
      ClientMessage::RenderSettings {
        max_iterations: 50_000,
        strategy: RenderStrategyDescriptor::FloodFillDepthFirst,
        pass_mask: 1_045,
      },
      ClientMessage::ColorSettings {
        palette: vec![ColorStep { r: 0, g: 128, b: 255, steps: 256 }]
      },
      ClientMessage::ThreadSettings { thread_count: 16 },
      ClientMessage::ResetView,
    ]
  );

  let re_serialized: Vec<serde_json::Value> = decoded
    .iter()
    .map(|message| serde_json::to_value(message).expect("serialize client message"))
    .collect();
  assert_eq!(re_serialized, expected_values);
  for message in decoded {
    assert!(ClientCommand::try_from(message).is_ok());
  }

  // JavaScript omits trailing `.0` for integer-valued floats; verify serde coerces integer JSON
  // numbers into f64.
  let integer_float: ClientMessage =
    serde_json::from_str(r#"{"type":"3","fractal":{"fractal":"0","cx":-1,"cy":0.25}}"#)
      .expect("valid integer-float julia json");
  assert_eq!(
    integer_float,
    ClientMessage::FractalSettings { fractal: FractalDescriptor::Julia { cx: -1.0, cy: 0.25 } }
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
        pass_mask: 511,
        palette: vec![ColorStep { r: 0, g: 7, b: 100, steps: 32 }],
      },
      ServerMessage::Init {
        threads: ThreadConfig { max_threads: 4, thread_count: 2 },
        fractal: FractalDescriptor::Julia { cx: -0.8, cy: 0.156 },
        max_iterations: 25_000,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: 33,
        palette: vec![ColorStep { r: 12, g: 34, b: 56, steps: 128 }],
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
    std::sync::Arc::new(validate_palette(&[ColorStep { r: 0, g: 7, b: 100, steps: 32 }]).unwrap());

  let init = ServerMessage::from(config);
  let serialized = serde_json::to_string(&init).unwrap();
  assert_eq!(
    serialized,
    r#"{"type":"0","threads":{"maxThreads":8,"threadCount":4},"fractal":{"fractal":"1"},"maxIterations":25000,"strategy":"1","passMask":511,"palette":[{"r":0,"g":7,"b":100,"steps":32}]}"#
  );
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
fn render_color_and_thread_validation_bounds() {
  assert!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: 1,
      strategy: RenderStrategyDescriptor::Scanline,
      pass_mask: 1,
    })
    .is_ok()
  );
  assert!(
    ClientCommand::try_from(ClientMessage::RenderSettings {
      max_iterations: MAX_ITERATIONS,
      strategy: RenderStrategyDescriptor::MarianiSilver,
      pass_mask: 0x0FFF,
    })
    .is_ok()
  );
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
      pass_mask: 0x1000,
    }),
    Err(WireValidationError::InvalidPassMask { pass_mask: 0x1000 })
  );

  assert!(ClientCommand::try_from(ClientMessage::ColorSettings { palette: Vec::new() }).is_ok());
  let max_palette = vec![ColorStep { r: 1, g: 2, b: 3, steps: MAX_COLOR_STEPS }; MAX_PALETTE_STOPS];
  assert!(ClientCommand::try_from(ClientMessage::ColorSettings { palette: max_palette }).is_ok());
  let oversized_palette = vec![ColorStep { r: 1, g: 2, b: 3, steps: 1 }; MAX_PALETTE_STOPS + 1];
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ColorSettings { palette: oversized_palette }),
    Err(WireValidationError::TooManyPaletteStops { count: MAX_PALETTE_STOPS + 1 })
  );
  assert_eq!(
    ClientCommand::try_from(ClientMessage::ColorSettings {
      palette: vec![ColorStep { r: 0, g: 0, b: 0, steps: 0 }]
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
    parse_client_command(r#"{"type":"0","width":0,"height":10}"#),
    Err(ClientMessageError::Validation {
      source: WireValidationError::InvalidSize { width: 0, height: 10 }
    })
  ));
  assert!(matches!(
    parse_client_command(r#"{"type":"4","maxIterations":100,"strategy":"0","passMask":0}"#),
    Err(ClientMessageError::Validation {
      source: WireValidationError::InvalidPassMask { pass_mask: 0 }
    })
  ));
  assert!(parse_client_command(r#"{"type":"7"}"#).is_ok());
}
