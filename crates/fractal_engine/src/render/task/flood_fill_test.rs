use super::*;

#[test]
fn flood_fill_skips_enclosed_trapped_interior_and_preserves_distinct_orders() {
  let grid_size = Size::new(8, 8);
  let is_escaped = |p: Point<u32>| p.x == 0 || p.x == 7 || p.y == 0 || p.y == 7;

  let mut bfs_state = FloodFillState::new(grid_size, FloodFillOrder::BreadthFirst);
  let mut bfs_visited = Vec::new();
  while let Some(index) = bfs_state.pop_next() {
    let cell = bfs_state.coords(index);
    bfs_visited.push(cell);
    bfs_state.mark_evaluated(index, cell, is_escaped(cell));
  }

  let mut dfs_state = FloodFillState::new(grid_size, FloodFillOrder::DepthFirst);
  let mut dfs_visited = Vec::new();
  while let Some(index) = dfs_state.pop_next() {
    let cell = dfs_state.coords(index);
    dfs_visited.push(cell);
    dfs_state.mark_evaluated(index, cell, is_escaped(cell));
  }

  // Breadth-first starts clockwise at (0, 0) -> (1, 0), whereas depth-first pops (7, 6) from the
  // right edge first.
  assert_eq!(&bfs_visited[..3], &[Point::new(0, 0), Point::new(1, 0), Point::new(2, 0)]);
  assert_eq!(dfs_visited[0], Point::new(7, 6));
  assert_ne!(bfs_visited, dfs_visited);
  assert_eq!(bfs_visited.len(), 48);
  assert_eq!(dfs_visited.len(), 48);
  assert_eq!(bfs_state.pending_cells(), 16);
  assert_eq!(dfs_state.pending_cells(), 16);
}

#[test]
fn interior_fast_path_enqueues_exact_eight_neighbors_in_clockwise_and_row_major_order() {
  let grid_size = Size::new(5, 5);
  let center = Point::new(2, 2);
  let center_index = center.y * grid_size.width + center.x;

  let mut clockwise = FloodFillState {
    cells: PackedCellGrid::new(grid_size),
    frontier: VecDeque::new(),
    order: FloodFillOrder::BreadthFirst,
  };
  clockwise.enqueue_neighbors_clockwise(center_index, center);
  let clockwise_points: Vec<Point<u32>> =
    clockwise.frontier.iter().map(|&index| clockwise.coords(index)).collect();
  assert_eq!(
    clockwise_points,
    vec![
      Point::new(2, 1),
      Point::new(3, 1),
      Point::new(3, 2),
      Point::new(3, 3),
      Point::new(2, 3),
      Point::new(1, 3),
      Point::new(1, 2),
      Point::new(1, 1),
    ]
  );

  let mut row_major = FloodFillState {
    cells: PackedCellGrid::new(grid_size),
    frontier: VecDeque::new(),
    order: FloodFillOrder::DepthFirst,
  };
  row_major.enqueue_neighbors_row_major(center_index, center);
  let row_major_points: Vec<Point<u32>> =
    row_major.frontier.iter().map(|&index| row_major.coords(index)).collect();
  assert_eq!(
    row_major_points,
    vec![
      Point::new(1, 1),
      Point::new(2, 1),
      Point::new(3, 1),
      Point::new(1, 2),
      Point::new(3, 2),
      Point::new(1, 3),
      Point::new(2, 3),
      Point::new(3, 3),
    ]
  );
}
