use super::*;

#[test]
fn size_area_does_not_overflow_u32() {
  let size = Size::new(65_536, 65_537);
  assert_eq!(size.area(), 4_295_032_832);
}

#[test]
fn point_default_and_rect_construct_expected_coordinates() {
  assert_eq!(Point::<f64>::default(), Point::new(0.0, 0.0));
  let rect = Rect::new(Point::new(3_u32, 4_u32), Size::new(10_u32, 20_u32));
  assert_eq!(rect.origin, Point::new(3, 4));
  assert_eq!(rect.size, Size::new(10, 20));
}
