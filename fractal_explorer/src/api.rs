use serde::Deserialize;

#[derive(Deserialize)]
pub struct FractalConfig {
  pub width: u32,
  pub height: u32,
}
