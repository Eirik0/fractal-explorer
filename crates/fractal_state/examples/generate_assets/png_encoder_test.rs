// cSpell:words bfinal btype idat iend ihdr paeth tEXt unfilter

use super::*;

struct DecodedPng {
  width: u32,
  height: u32,
  text_chunk: Option<Vec<u8>>,
  pixels: Vec<u8>,
}

struct BitReader<'a> {
  bytes: &'a [u8],
  byte_index: usize,
  bit_offset: u8,
}

impl<'a> BitReader<'a> {
  const fn new(bytes: &'a [u8]) -> Self {
    Self { bytes, byte_index: 0, bit_offset: 0 }
  }

  fn read_bits(&mut self, width: u8) -> u32 {
    let mut value = 0_u32;
    for shift in 0..width {
      assert!(self.byte_index < self.bytes.len(), "unexpected end of deflate stream");
      let bit = u32::from((self.bytes[self.byte_index] >> self.bit_offset) & 1);
      value |= bit << shift;
      self.bit_offset += 1;
      if self.bit_offset == 8 {
        self.bit_offset = 0;
        self.byte_index += 1;
      }
    }
    value
  }

  fn read_bits_reversed(&mut self, width: u8) -> u32 {
    let mut value = 0_u32;
    for _ in 0..width {
      value = (value << 1) | self.read_bits(1);
    }
    value
  }

  fn remaining_aligned(&mut self) -> &'a [u8] {
    if self.bit_offset > 0 {
      self.bit_offset = 0;
      self.byte_index += 1;
    }
    &self.bytes[self.byte_index..]
  }
}

#[test]
fn png_codec_primitives_match_rfc_known_answer_vectors() {
  // ISO 3309 / PNG CRC-32 known-answer vectors.
  assert_eq!(crc32_chunk(*b"IEND", &[]), 0xAE42_6082);
  assert_eq!(crc32_chunk(*b"1234", b"56789"), 0xCBF4_3926);

  // RFC 1950 Adler-32 seed, ASCII vector, and 65_521 modulo wraparound.
  assert_eq!(adler32(b""), 1);
  assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
  assert_eq!(adler32(&[0xFF; 257]), 0x080F_000F);

  // RFC 2083 Paeth predictor selection, left->up->up_left tie-breaking, and non-wrapping u8 math.
  assert_eq!(paeth_predictor(40, 10, 20), 40);
  assert_eq!(paeth_predictor(10, 40, 20), 40);
  assert_eq!(paeth_predictor(30, 10, 20), 20);
  assert_eq!(paeth_predictor(250, 250, 10), 250);
}

#[test]
fn rgb_png_encoder_round_trips_pixels_with_and_without_text_chunk() {
  let width = 24_u32;
  let height = 16_u32;
  let mut pixels = Vec::with_capacity((width * height * 3) as usize);
  for row in 0..height {
    for column in 0..width {
      let red = u8::try_from((column * 11) % 256).expect("byte");
      let green = u8::try_from((row * 17) % 256).expect("byte");
      let blue = u8::try_from(((row + column) * 7) % 256).expect("byte");
      pixels.extend_from_slice(&[red, green, blue]);
    }
  }

  let with_text = encode_rgb_png(width, height, &pixels, Some(("fractal-map-view", "-0.75,0,2.8")));
  let decoded = decode_rgb_png(&with_text);
  assert_eq!((decoded.width, decoded.height), (width, height));
  assert_eq!(decoded.text_chunk.as_deref(), Some(b"fractal-map-view\0-0.75,0,2.8".as_slice()));
  assert_eq!(decoded.pixels, pixels);

  let without_text = encode_rgb_png(width, height, &pixels, None);
  let plain = decode_rgb_png(&without_text);
  assert_eq!((plain.width, plain.height), (width, height));
  assert_eq!(plain.text_chunk, None);
  assert_eq!(plain.pixels, pixels);
}

fn decode_rgb_png(png: &[u8]) -> DecodedPng {
  assert!(png.starts_with(&PNG_SIGNATURE), "missing PNG signature");
  let mut cursor = PNG_SIGNATURE.len();
  let mut dimensions = None;
  let mut text_chunk = None;
  let mut idat = Vec::new();
  let mut saw_iend = false;

  while cursor < png.len() {
    assert!(!saw_iend, "unexpected chunk after IEND");
    let length = usize::try_from(u32::from_be_bytes(
      png[cursor..cursor + 4].try_into().expect("chunk length bytes"),
    ))
    .expect("chunk length fits in usize");
    let chunk_type: [u8; 4] = png[cursor + 4..cursor + 8].try_into().expect("chunk type bytes");
    let data_start = cursor + 8;
    let data_end = data_start + length;
    let data = &png[data_start..data_end];
    let stored_crc =
      u32::from_be_bytes(png[data_end..data_end + 4].try_into().expect("chunk crc bytes"));
    assert_eq!(stored_crc, crc32_chunk(chunk_type, data), "CRC mismatch on {chunk_type:?}");

    match &chunk_type {
      b"IHDR" => {
        assert!(dimensions.is_none(), "duplicate IHDR");
        assert_eq!(data.len(), 13);
        let width = u32::from_be_bytes(data[0..4].try_into().expect("width bytes"));
        let height = u32::from_be_bytes(data[4..8].try_into().expect("height bytes"));
        assert_eq!(&data[8..13], &[8, 2, 0, 0, 0], "expected 8-bit non-interlaced RGB IHDR");
        dimensions = Some((width, height));
      }
      b"tEXt" => {
        assert!(text_chunk.is_none(), "duplicate tEXt chunk");
        text_chunk = Some(data.to_vec());
      }
      b"IDAT" => idat.extend_from_slice(data),
      b"IEND" => {
        assert!(data.is_empty(), "IEND chunk must be empty");
        saw_iend = true;
      }
      _ => panic!("unexpected PNG chunk type {chunk_type:?}"),
    }
    cursor = data_end + 4;
  }

  assert!(saw_iend, "missing IEND chunk");
  let (width, height) = dimensions.expect("missing IHDR chunk");
  let filtered = zlib_decompress_fixed_huffman(&idat);
  let width_usize = usize::try_from(width).expect("width fits in usize");
  let height_usize = usize::try_from(height).expect("height fits in usize");
  let pixels = unfilter_scanlines_paeth_rgb(width_usize, height_usize, &filtered);
  DecodedPng { width, height, text_chunk, pixels }
}

fn zlib_decompress_fixed_huffman(zlib: &[u8]) -> Vec<u8> {
  assert!(zlib.len() >= 6, "zlib stream too short");
  assert_eq!(&zlib[0..2], &[0x78, 0x01], "expected fixed zlib header");
  let mut reader = BitReader::new(&zlib[2..]);
  assert_eq!(reader.read_bits(1), 1, "expected final DEFLATE block (BFINAL = 1)");
  assert_eq!(reader.read_bits(2), 1, "expected fixed-Huffman DEFLATE block (BTYPE = 01)");

  let mut output = Vec::new();
  loop {
    let symbol = read_fixed_literal_or_length(&mut reader);
    if symbol == 256 {
      break;
    }
    if symbol < 256 {
      output.push(u8::try_from(symbol).expect("literal fits in u8"));
      continue;
    }
    let length_index = usize::try_from(symbol - 257).expect("length index fits in usize");
    let (base_length, length_extra) = LENGTH_TABLE[length_index];
    let length = base_length
      + usize::try_from(reader.read_bits(length_extra)).expect("extra length fits in usize");
    let distance_symbol = usize::try_from(reader.read_bits_reversed(5)).expect("distance index");
    let (base_distance, distance_extra) = DISTANCE_TABLE[distance_symbol];
    let distance = base_distance
      + usize::try_from(reader.read_bits(distance_extra)).expect("extra distance fits in usize");
    assert!(distance > 0 && distance <= output.len(), "LZ77 back-reference out of range");
    for _ in 0..length {
      let byte = output[output.len() - distance];
      output.push(byte);
    }
  }

  let trailer = reader.remaining_aligned();
  assert_eq!(trailer.len(), 4, "expected exact 4-byte Adler-32 trailer");
  let stored_adler = u32::from_be_bytes(trailer.try_into().expect("adler32 bytes"));
  assert_eq!(stored_adler, adler32(&output), "Adler-32 checksum mismatch");
  output
}

fn read_fixed_literal_or_length(reader: &mut BitReader<'_>) -> u32 {
  let seven = reader.read_bits_reversed(7);
  if seven <= 23 {
    return 256 + seven;
  }
  let eight = (seven << 1) | reader.read_bits(1);
  if (0x30..=0xBF).contains(&eight) {
    return eight - 0x30;
  }
  if (0xC0..=0xC7).contains(&eight) {
    return 280 + (eight - 0xC0);
  }
  let nine = (eight << 1) | reader.read_bits(1);
  assert!((0x190..=0x1FF).contains(&nine), "invalid fixed-Huffman code {nine:#x}");
  144 + (nine - 0x190)
}

fn unfilter_scanlines_paeth_rgb(width: usize, height: usize, filtered: &[u8]) -> Vec<u8> {
  let row_bytes = width * BYTES_PER_PIXEL_RGB;
  assert_eq!(filtered.len(), (row_bytes + 1) * height, "unexpected filtered scanline byte count");
  let mut pixels = vec![0_u8; row_bytes * height];
  for row in 0..height {
    let row_offset = row * (row_bytes + 1);
    assert_eq!(filtered[row_offset], 4, "expected PNG Paeth filter byte");
    let pixel_row = row * row_bytes;
    for byte_offset in 0..row_bytes {
      let left = if byte_offset >= BYTES_PER_PIXEL_RGB {
        pixels[pixel_row + byte_offset - BYTES_PER_PIXEL_RGB]
      } else {
        0
      };
      let up = if row > 0 { pixels[pixel_row - row_bytes + byte_offset] } else { 0 };
      let up_left = if row > 0 && byte_offset >= BYTES_PER_PIXEL_RGB {
        pixels[pixel_row - row_bytes + byte_offset - BYTES_PER_PIXEL_RGB]
      } else {
        0
      };
      pixels[pixel_row + byte_offset] =
        filtered[row_offset + 1 + byte_offset].wrapping_add(paeth_predictor(left, up, up_left));
    }
  }
  pixels
}
