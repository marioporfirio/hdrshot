mod detection;

pub use detection::{detect_monitors, MonitorInfo, MonitorRect, ColorMode};
pub(crate) use detection::find_hmonitor_by_name;
