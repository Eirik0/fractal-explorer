use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Resolution {
  pub width: u32,
  pub height: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ClientMessage {
  Resize { width: u32, height: u32 },
  Zoom { x: f64, y: f64, delta: f64 },
}
