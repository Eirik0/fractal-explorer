mod cycle_detector;
mod fractal;
mod julia;
mod mandelbrot;

pub use fractal::Fractal;
pub use julia::Julia;

const INTERRUPT_POLL_INTERVAL: u32 = 4_096;
