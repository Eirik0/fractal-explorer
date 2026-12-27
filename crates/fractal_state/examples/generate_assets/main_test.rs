// cSpell:words idat iend ihdr tEXt

use fractal_core::Palette;

use super::*;

#[test]
fn mandelbrot_map_renders_symmetric_rgb_default_palette_png_with_framing_chunk() {
  let view = ViewportView::new(Point::new(MAP_CENTER_X, MAP_CENTER_Y), MAP_SPAN, 0.0);
  let rgb = render_rgb_16x(Fractal::Mandelbrot, view, Size::new(48, 48), MAP_MAX_ITERATIONS);
  assert_eq!(rgb.len(), 48 * 48 * 3);

  // Horizontal symmetry around the real axis (cy = 0): top row matches bottom row.
  let row_bytes = 48 * 3;
  assert_eq!(&rgb[0..row_bytes], &rgb[47 * row_bytes..48 * row_bytes]);

  // Deep cardioid interior (-0.2, 0.0) renders black (Palette::INTERIOR_COLOR); far corner is
  // non-black exterior colored by Palette::default().
  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "normalized cardioid pixel index is strictly within 0..48"
  )]
  let interior_column = (((-0.2 - MAP_CENTER_X) / MAP_SPAN + 0.5) * 48.0).round() as usize;
  let interior_offset = 24 * row_bytes + interior_column * 3;
  let interior = Palette::INTERIOR_COLOR;
  assert_eq!(&rgb[interior_offset..interior_offset + 3], &[interior.r, interior.g, interior.b]);
  assert_ne!(&rgb[0..3], &[interior.r, interior.g, interior.b]);

  let png = generate_mandelbrot_map_png(48);
  let (width, height, text_chunk) = parse_png_header_and_text(&png);
  assert_eq!((width, height), (48, 48));
  let expected_framing =
    format!("{MAP_VIEW_CHUNK_KEYWORD}\0{MAP_CENTER_X},{MAP_CENTER_Y},{MAP_SPAN}");
  assert_eq!(text_chunk.as_deref(), Some(expected_framing.as_bytes()));
}

#[test]
fn preset_thumbnail_renders_rgb_png_without_text_chunk_and_routes_family_paths() {
  let mandelbrot = PRESETS
    .iter()
    .find(|preset| matches!(preset.fractal, Fractal::Mandelbrot))
    .expect("mandelbrot preset");
  let julia = PRESETS
    .iter()
    .find(|preset| matches!(preset.fractal, Fractal::Julia { .. }))
    .expect("julia preset");

  let png = generate_preset_thumbnail_png(julia, Size::new(24, 16), 256);
  let (width, height, text_chunk) = parse_png_header_and_text(&png);
  assert_eq!((width, height), (24, 16));
  assert_eq!(text_chunk, None);

  let root = Path::new("presets");
  assert_eq!(
    preset_thumbnail_path(root, mandelbrot),
    root.join("mandelbrot").join(format!("{}.png", mandelbrot.id))
  );
  assert_eq!(
    preset_thumbnail_path(root, julia),
    root.join("julia").join(format!("{}.png", julia.id))
  );
}

#[test]
fn cli_option_parser_handles_defaults_and_overrides() {
  let workspace_root = workspace_root_path();
  let defaults = parse_options(std::iter::empty());
  assert_eq!(
    defaults,
    GeneratorOptions {
      map_output: workspace_root.join(DEFAULT_MAP_PATH),
      presets_root: workspace_root.join(DEFAULT_PRESETS_ROOT),
    }
  );
  assert!(defaults.map_output.is_absolute());
  assert!(defaults.presets_root.is_absolute());
  let overridden = parse_options(
    ["--map-output", "out/map.png", "--presets-root", "out/presets"]
      .into_iter()
      .map(ToOwned::to_owned),
  );
  assert_eq!(
    overridden,
    GeneratorOptions {
      map_output: PathBuf::from("out/map.png"),
      presets_root: PathBuf::from("out/presets"),
    }
  );
}

#[test]
fn write_file_atomic_parent_creates_overwrites_and_cleans_up_temp_file() {
  let unique = format!(
    "fractal_generate_assets_test_{}_{}",
    std::process::id(),
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .expect("system clock after epoch")
      .as_nanos()
  );
  let test_root = env::temp_dir().join(unique);
  let target = test_root.join("nested").join("sample.png");
  let temp_sibling = target.with_file_name("sample.png.tmp");

  write_file_atomic_parent(&target, b"first-version");
  assert_eq!(fs::read(&target).expect("read initial asset"), b"first-version");
  assert!(!temp_sibling.exists());

  write_file_atomic_parent(&target, b"second-version");
  assert_eq!(fs::read(&target).expect("read overwritten asset"), b"second-version");
  assert!(!temp_sibling.exists());

  fs::remove_dir_all(&test_root).expect("clean up temporary test directory");
}

fn parse_png_header_and_text(png: &[u8]) -> (u32, u32, Option<Vec<u8>>) {
  assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]), "missing PNG signature");
  let mut cursor = 8_usize;
  let mut dimensions = None;
  let mut text_chunk = None;
  let mut saw_idat = false;
  let mut saw_iend = false;
  while cursor < png.len() {
    let length = usize::try_from(u32::from_be_bytes(
      png[cursor..cursor + 4].try_into().expect("chunk length bytes"),
    ))
    .expect("chunk length fits in usize");
    let chunk_type: [u8; 4] = png[cursor + 4..cursor + 8].try_into().expect("chunk type bytes");
    let data = &png[cursor + 8..cursor + 8 + length];
    match &chunk_type {
      b"IHDR" => {
        assert_eq!(data.len(), 13);
        let width = u32::from_be_bytes(data[0..4].try_into().expect("width bytes"));
        let height = u32::from_be_bytes(data[4..8].try_into().expect("height bytes"));
        assert_eq!(&data[8..13], &[8, 2, 0, 0, 0], "expected 8-bit non-interlaced RGB IHDR");
        dimensions = Some((width, height));
      }
      b"tEXt" => text_chunk = Some(data.to_vec()),
      b"IDAT" => saw_idat = true,
      b"IEND" => saw_iend = true,
      _ => panic!("unexpected PNG chunk {chunk_type:?}"),
    }
    cursor += 12 + length;
  }
  assert!(saw_idat && saw_iend, "PNG must contain IDAT and IEND chunks");
  let (width, height) = dimensions.expect("missing IHDR chunk");
  (width, height, text_chunk)
}
