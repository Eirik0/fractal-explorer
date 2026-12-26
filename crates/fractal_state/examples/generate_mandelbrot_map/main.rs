// cSpell:words bfinal btype idat iend ihdr paeth rposition tEXt
//! Generates the static grayscale Mandelbrot c-plane reference PNG for the inline Julia map.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::{env, fs};

use fractal_core::{CartesianSpace, Point, Size, ViewportView};
use fractal_engine::fractals::Fractal;

const MAP_SIZE: u32 = 240;
const SUPERSAMPLE_GRID: u32 = 4;
const MAX_ITERATIONS: u32 = 512;
const MAP_CENTER_X: f64 = -0.75;
const MAP_CENTER_Y: f64 = 0.0;
const MAP_SPAN: f64 = 2.8;
const MAP_VIEW_CHUNK_KEYWORD: &str = "fractal-map-view";
const INTERIOR_GRAY: f64 = 12.0;
const EXTERIOR_MIN_GRAY: f64 = 28.0;
const EXTERIOR_MAX_GRAY: f64 = 242.0;
const DEFAULT_OUTPUT_PATH: &str =
  "fractal-explorer-ui/src/core_dom/settings/julia_map/mandelbrot_map.png";

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const MAX_MATCH_LENGTH: usize = 258;
const MIN_MATCH_LENGTH: usize = 3;
const MAX_WINDOW_DISTANCE: usize = 4_096;

const LENGTH_TABLE: [(usize, u8); 29] = [
  (3, 0),
  (4, 0),
  (5, 0),
  (6, 0),
  (7, 0),
  (8, 0),
  (9, 0),
  (10, 0),
  (11, 1),
  (13, 1),
  (15, 1),
  (17, 1),
  (19, 2),
  (23, 2),
  (27, 2),
  (31, 2),
  (35, 3),
  (43, 3),
  (51, 3),
  (59, 3),
  (67, 4),
  (83, 4),
  (99, 4),
  (115, 4),
  (131, 5),
  (163, 5),
  (195, 5),
  (227, 5),
  (258, 0),
];

const DISTANCE_TABLE: [(usize, u8); 30] = [
  (1, 0),
  (2, 0),
  (3, 0),
  (4, 0),
  (5, 1),
  (7, 1),
  (9, 2),
  (13, 2),
  (17, 3),
  (25, 3),
  (33, 4),
  (49, 4),
  (65, 5),
  (97, 5),
  (129, 6),
  (193, 6),
  (257, 7),
  (385, 7),
  (513, 8),
  (769, 8),
  (1_025, 9),
  (1_537, 9),
  (2_049, 10),
  (3_073, 10),
  (4_097, 11),
  (6_145, 11),
  (8_193, 12),
  (12_289, 12),
  (16_385, 13),
  (24_577, 13),
];

struct BitWriter {
  bytes: Vec<u8>,
  current_byte: u8,
  bit_count: u8,
}

impl BitWriter {
  fn new(capacity: usize) -> Self {
    Self { bytes: Vec::with_capacity(capacity), current_byte: 0, bit_count: 0 }
  }

  fn write_bits_reversed(&mut self, value: u32, width: u8) {
    for shift in (0..width).rev() {
      self.write_bits((value >> shift) & 1, 1);
    }
  }

  fn write_bits(&mut self, value: u32, width: u8) {
    for bit_index in 0..width {
      if ((value >> bit_index) & 1) != 0 {
        self.current_byte |= 1 << self.bit_count;
      }
      self.bit_count += 1;
      if self.bit_count == 8 {
        self.bytes.push(self.current_byte);
        self.current_byte = 0;
        self.bit_count = 0;
      }
    }
  }

  fn finish(mut self) -> Vec<u8> {
    if self.bit_count > 0 {
      self.bytes.push(self.current_byte);
    }
    self.bytes
  }
}

fn main() {
  let output_path = parse_output_path(env::args().skip(1));
  let pixels = render_mandelbrot_grayscale(MAP_SIZE);
  let png_bytes = encode_grayscale_png(MAP_SIZE, MAP_SIZE, &pixels);
  if let Some(parent) = output_path.parent()
    && !parent.as_os_str().is_empty()
  {
    fs::create_dir_all(parent).expect("failed to create output directory");
  }
  fs::write(&output_path, &png_bytes).expect("failed to write Mandelbrot map PNG");
  println!(
    "Wrote {} ({}x{}, {} bytes)",
    output_path.display(),
    MAP_SIZE,
    MAP_SIZE,
    png_bytes.len()
  );
}

fn parse_output_path(mut args: impl Iterator<Item = String>) -> PathBuf {
  let Some(first) = args.next() else {
    return PathBuf::from(DEFAULT_OUTPUT_PATH);
  };
  assert_eq!(first, "--output", "usage: generate_mandelbrot_map [--output <path>]");
  let path = args.next().expect("missing <path> after --output");
  assert!(args.next().is_none(), "unexpected trailing CLI arguments");
  PathBuf::from(path)
}

fn render_mandelbrot_grayscale(dimension: u32) -> Vec<u8> {
  let size = Size::new(dimension, dimension);
  let space = CartesianSpace::from_view(
    size,
    ViewportView::new(Point::new(MAP_CENTER_X, MAP_CENTER_Y), MAP_SPAN, 0.0),
  );
  let sample_step = 1.0 / f64::from(SUPERSAMPLE_GRID);
  let inv_samples = 1.0 / f64::from(SUPERSAMPLE_GRID * SUPERSAMPLE_GRID);
  let log_max = f64::from(MAX_ITERATIONS + 1).ln();

  let pixel_count = usize::try_from(dimension * dimension).expect("pixel count fits in usize");
  let mut pixels = Vec::with_capacity(pixel_count);
  for py in 0..dimension {
    for px in 0..dimension {
      let mut gray_sum = 0.0_f64;
      for sy in 0..SUPERSAMPLE_GRID {
        let cy = space.transform_y(f64::from(py) + (f64::from(sy) + 0.5) * sample_step);
        for sx in 0..SUPERSAMPLE_GRID {
          let cx = space.transform_x(f64::from(px) + (f64::from(sx) + 0.5) * sample_step);
          let steps = Fractal::Mandelbrot
            .escape_time(Point::new(cx, cy), MAX_ITERATIONS, || false)
            .expect("static map generation is never cancelled");
          gray_sum += shade_escape_steps(steps, log_max);
        }
      }
      pixels.push(round_gray(gray_sum * inv_samples));
    }
  }
  pixels
}

fn shade_escape_steps(steps: u32, log_max: f64) -> f64 {
  if steps >= MAX_ITERATIONS {
    return INTERIOR_GRAY;
  }
  let normalized = (f64::from(steps).ln_1p() / log_max).clamp(0.0, 1.0);
  let curved = normalized.powf(0.8);
  EXTERIOR_MIN_GRAY + curved * (EXTERIOR_MAX_GRAY - EXTERIOR_MIN_GRAY)
}

#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "grayscale intensity is clamped strictly into [0.0, 255.0] before rounding to u8"
)]
const fn round_gray(value: f64) -> u8 {
  value.clamp(0.0, 255.0).round() as u8
}

fn encode_grayscale_png(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
  let width_usize = usize::try_from(width).expect("width fits in usize");
  let height_usize = usize::try_from(height).expect("height fits in usize");
  assert_eq!(
    pixels.len(),
    width_usize * height_usize,
    "pixel buffer length must match width*height"
  );

  let filtered = filter_scanlines_paeth(width_usize, height_usize, pixels);
  let zlib_data = zlib_compress_fixed_huffman(&filtered);

  let mut ihdr = [0_u8; 13];
  ihdr[0..4].copy_from_slice(&width.to_be_bytes());
  ihdr[4..8].copy_from_slice(&height.to_be_bytes());
  ihdr[8] = 8; // 8-bit grayscale
  ihdr[9] = 0; // color type: grayscale

  let framing = format!("{MAP_VIEW_CHUNK_KEYWORD}\0{MAP_CENTER_X},{MAP_CENTER_Y},{MAP_SPAN}");
  let mut output = Vec::with_capacity(PNG_SIGNATURE.len() + zlib_data.len() + framing.len() + 80);
  output.extend_from_slice(&PNG_SIGNATURE);
  write_png_chunk(&mut output, *b"IHDR", &ihdr);
  write_png_chunk(&mut output, *b"tEXt", framing.as_bytes());
  write_png_chunk(&mut output, *b"IDAT", &zlib_data);
  write_png_chunk(&mut output, *b"IEND", &[]);
  output
}

fn filter_scanlines_paeth(width: usize, height: usize, pixels: &[u8]) -> Vec<u8> {
  let mut filtered = Vec::with_capacity((width + 1) * height);
  for row in 0..height {
    let row_start = row * width;
    filtered.push(4); // PNG Paeth filter
    for column in 0..width {
      let current = pixels[row_start + column];
      let left = if column > 0 { pixels[row_start + column - 1] } else { 0 };
      let up = if row > 0 { pixels[row_start - width + column] } else { 0 };
      let up_left = if row > 0 && column > 0 { pixels[row_start - width + column - 1] } else { 0 };
      filtered.push(current.wrapping_sub(paeth_predictor(left, up, up_left)));
    }
  }
  filtered
}

fn paeth_predictor(left: u8, up: u8, up_left: u8) -> u8 {
  let left_i = i32::from(left);
  let up_i = i32::from(up);
  let up_left_i = i32::from(up_left);
  let estimate = left_i + up_i - up_left_i;
  let dist_left = (estimate - left_i).abs();
  let dist_up = (estimate - up_i).abs();
  let dist_up_left = (estimate - up_left_i).abs();
  if dist_left <= dist_up && dist_left <= dist_up_left {
    left
  } else if dist_up <= dist_up_left {
    up
  } else {
    up_left
  }
}

fn zlib_compress_fixed_huffman(input: &[u8]) -> Vec<u8> {
  let mut writer = BitWriter::new(input.len() / 2 + 16);
  // Zlib header bytes 0x78 (DEFLATE, 32 KiB window) and 0x01 (checksum multiple of 31).
  writer.bytes.extend_from_slice(&[0x78, 0x01]);
  // Final fixed-Huffman DEFLATE block: BFINAL = 1, BTYPE = 01.
  writer.write_bits(1, 1);
  writer.write_bits(1, 2);

  let mut cursor = 0_usize;
  while cursor < input.len() {
    if let Some((distance, length)) = find_longest_match(input, cursor) {
      write_length_code(&mut writer, length);
      write_distance_code(&mut writer, distance);
      cursor += length;
    } else {
      write_literal_code(&mut writer, input[cursor]);
      cursor += 1;
    }
  }
  // End-of-block symbol 256 (7 zero bits).
  writer.write_bits_reversed(0, 7);

  let mut stream = writer.finish();
  stream.extend_from_slice(&adler32(input).to_be_bytes());
  stream
}

fn find_longest_match(input: &[u8], cursor: usize) -> Option<(usize, usize)> {
  let remaining = input.len() - cursor;
  if remaining < MIN_MATCH_LENGTH {
    return None;
  }
  let max_length = remaining.min(MAX_MATCH_LENGTH);
  let window_start = cursor.saturating_sub(MAX_WINDOW_DISTANCE);
  let mut best_distance = 0_usize;
  let mut best_length = MIN_MATCH_LENGTH - 1;

  for candidate in (window_start..cursor).rev() {
    if input[candidate] != input[cursor]
      || input[candidate + best_length] != input[cursor + best_length]
    {
      continue;
    }
    let mut matched = 0_usize;
    while matched < max_length && input[candidate + matched] == input[cursor + matched] {
      matched += 1;
    }
    if matched > best_length {
      best_length = matched;
      best_distance = cursor - candidate;
      if best_length == max_length {
        break;
      }
    }
  }

  (best_length >= MIN_MATCH_LENGTH).then_some((best_distance, best_length))
}

fn write_literal_code(writer: &mut BitWriter, byte: u8) {
  let value = u32::from(byte);
  if value <= 143 {
    writer.write_bits_reversed(0x30 + value, 8);
  } else {
    writer.write_bits_reversed(0x190 + (value - 144), 9);
  }
}

fn write_length_code(writer: &mut BitWriter, length: usize) {
  let table_index = LENGTH_TABLE
    .iter()
    .rposition(|&(base, _)| length >= base)
    .expect("matched length must be within 3..=258");
  let (base, extra_bits) = LENGTH_TABLE[table_index];
  let symbol = u32::try_from(257 + table_index).expect("length symbol fits in u32");
  if symbol <= 279 {
    writer.write_bits_reversed(symbol - 256, 7);
  } else {
    writer.write_bits_reversed(0xC0 + (symbol - 280), 8);
  }
  if extra_bits > 0 {
    let extra_value = u32::try_from(length - base).expect("length extra value fits in u32");
    writer.write_bits(extra_value, extra_bits);
  }
}

fn write_distance_code(writer: &mut BitWriter, distance: usize) {
  let table_index = DISTANCE_TABLE
    .iter()
    .rposition(|&(base, _)| distance >= base)
    .expect("matched distance must be within 1..=32768");
  let (base, extra_bits) = DISTANCE_TABLE[table_index];
  let symbol = u32::try_from(table_index).expect("distance symbol fits in u32");
  writer.write_bits_reversed(symbol, 5);
  if extra_bits > 0 {
    let extra_value = u32::try_from(distance - base).expect("distance extra value fits in u32");
    writer.write_bits(extra_value, extra_bits);
  }
}

fn adler32(data: &[u8]) -> u32 {
  const MODULO: u32 = 65_521;
  let mut low = 1_u32;
  let mut high = 0_u32;
  for &byte in data {
    low = (low + u32::from(byte)) % MODULO;
    high = (high + low) % MODULO;
  }
  (high << 16) | low
}

fn write_png_chunk(output: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
  let length = u32::try_from(data.len()).expect("PNG chunk length fits in u32");
  output.extend_from_slice(&length.to_be_bytes());
  output.extend_from_slice(&chunk_type);
  output.extend_from_slice(data);
  let crc = crc32_chunk(chunk_type, data);
  output.extend_from_slice(&crc.to_be_bytes());
}

fn crc32_chunk(chunk_type: [u8; 4], data: &[u8]) -> u32 {
  let mut crc = 0xFFFF_FFFF_u32;
  for &byte in chunk_type.iter().chain(data.iter()) {
    crc ^= u32::from(byte);
    for _ in 0..8 {
      let mask = 0_u32.wrapping_sub(crc & 1);
      crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
    }
  }
  !crc
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
