use serde::Deserialize;

#[derive(Deserialize)]
pub struct ResizeEvent {
  pub width: u32,
  pub height: u32,
}
