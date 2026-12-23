use super::*;

#[test]
fn packed_cell_grid_get_set_fill_and_word_boundaries() {
  let mut grid = PackedCellGrid::new(Size::new(70, 3));
  assert_eq!(grid.count_pending(), 210);
  assert_eq!(grid.words.len(), 7);

  let states = [CellState::Unvisited, CellState::Enqueued, CellState::Escaped, CellState::Trapped];
  for i in 0..210 {
    grid.set(i, states[i % states.len()]);
  }
  for i in 0..210 {
    assert_eq!(grid.get(i), states[i % states.len()]);
  }
  // 210 = 52 * 4 + 2, so indices 0,1 mod 4 give 53 * 2 = 106 pending cells.
  assert_eq!(grid.count_pending(), 106);

  // Row 1 indices 72..138 span an unaligned prefix (72..96), full 32-cell word (96..128), and
  // suffix (128..138).
  grid.fill_row_range(1, 2, 68, CellState::Trapped);
  for x in 2..68 {
    assert_eq!(grid.get(grid.index(x, 1)), CellState::Trapped);
  }
  assert_eq!(grid.get(grid.index(1, 1)), states[grid.index(1, 1) % 4]);
  assert_eq!(grid.get(grid.index(68, 1)), states[grid.index(68, 1) % 4]);

  let before_empty = grid.clone();
  grid.fill_row_range(1, 5, 5, CellState::Escaped);
  assert_eq!(grid, before_empty);
}

#[test]
fn packed_cell_grid_active_bounds_and_slice() {
  let mut grid = PackedCellGrid::new(Size::new(11, 7));
  for y in 0..7 {
    grid.fill_row_range(y, 0, 11, CellState::Escaped);
  }
  assert_eq!(grid.count_pending(), 0);
  assert_eq!(grid.active_bounds(), None);

  let p1 = grid.index(3, 2);
  let p2 = grid.index(8, 5);
  grid.set(p1, CellState::Unvisited);
  grid.set(p2, CellState::Enqueued);
  assert_eq!(grid.count_pending(), 2);
  assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(3, 2), Size::new(6, 4))));

  let sub = grid.slice(Rect::new(Point::new(3, 2), Size::new(6, 4)));
  assert_eq!(sub.size(), Size::new(6, 4));
  assert_eq!(sub.get(sub.index(0, 0)), CellState::Unvisited);
  assert_eq!(sub.get(sub.index(5, 3)), CellState::Enqueued);
  assert_eq!(sub.get(sub.index(1, 1)), CellState::Escaped);
  assert_eq!(sub.count_pending(), 2);

  // Multi-row cells within word 0 with inverted x ordering: (10, 0) at index 10 and (1, 1) at
  // index 12.
  grid.set(p1, CellState::Escaped);
  grid.set(p2, CellState::Escaped);
  let top_right = grid.index(10, 0);
  let next_row_left = grid.index(1, 1);
  grid.set(top_right, CellState::Unvisited);
  grid.set(next_row_left, CellState::Enqueued);
  assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(1, 0), Size::new(10, 2))));

  // Pending cell in the partial trailing word (77 cells => word 2 holds valid indices 64..77,
  // padding 77..96).
  grid.set(top_right, CellState::Escaped);
  grid.set(next_row_left, CellState::Escaped);
  let trailing = grid.index(9, 6);
  grid.set(trailing, CellState::Unvisited);
  assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(9, 6), Size::new(1, 1))));
}

#[test]
fn packed_cell_grid_fill_row_range_respects_origin_and_word_alignment_edges() {
  // Starting at index 0 with end < 32 must not spill into trailing cells of word 0.
  let mut short_grid = PackedCellGrid::new(Size::new(64, 1));
  short_grid.fill_row_range(0, 0, 10, CellState::Trapped);
  for x in 0..64 {
    let expected = if x < 10 { CellState::Trapped } else { CellState::Unvisited };
    assert_eq!(short_grid.get(x), expected);
  }

  // Starting at index 31 (`0b11111`) must align to word 1 (32) rather than overwriting word 0.
  let mut edge_grid = PackedCellGrid::new(Size::new(64, 1));
  edge_grid.fill_row_range(0, 31, 64, CellState::Escaped);
  for x in 0..64 {
    let expected = if x >= 31 { CellState::Escaped } else { CellState::Unvisited };
    assert_eq!(edge_grid.get(x), expected);
  }
}
