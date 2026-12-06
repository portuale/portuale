//! The single switch that makes a run's output deterministic.
//!
//! `PORTUALE_DETERMINISTIC=1` is the only thing that replaces a varying
//! value with a fixed one. Every other value is printed as measured, on a
//! terminal or not. The switch is read here only; no other module may read
//! the variable.

use std::sync::OnceLock;

/// The seconds a timing line prints in the deterministic mode.
pub(crate) const PLACEHOLDER_SECONDS: f64 = 0.0;

/// The build-log stamp the deterministic mode prints.
pub(crate) const PLACEHOLDER_STAMP: &str = "00000000-000000";

/// The only accepted value of `PORTUALE_DETERMINISTIC`.
const ENABLING_VALUE: &str = "1";

/// The process-wide answer, read once.
static ENABLED: OnceLock<bool> = OnceLock::new();

/// Whether this run is in the deterministic mode.
pub(crate) fn enabled() -> bool {
    *ENABLED.get_or_init(|| parse(std::env::var("PORTUALE_DETERMINISTIC").ok().as_deref()))
}

/// The IPC socket path a diagnostic prints in the deterministic mode.
pub(crate) const PLACEHOLDER_SOCKET_PATH: &str = "/tmp/portuale-vdb-ipc-0-0/s";

/// The value to print for `real` seconds.
pub(crate) fn seconds(real: f64) -> f64 {
    seconds_with(enabled(), real)
}

/// [`seconds`] with the flag supplied, so tests never touch the environment.
fn seconds_with(enabled: bool, real: f64) -> f64 {
    if enabled { PLACEHOLDER_SECONDS } else { real }
}

/// True only for the exact value `1`.
fn parse(value: Option<&str>) -> bool {
    value == Some(ENABLING_VALUE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_enables() {
        assert!(!parse(None));
        assert!(!parse(Some("0")));
        assert!(!parse(Some("")));
        assert!(!parse(Some("true")));
        assert!(parse(Some("1")));
    }

    #[test]
    fn seconds_passes_the_real_value_through_when_off() {
        assert_eq!(seconds_with(false, 1.33), 1.33);
        assert_eq!(seconds_with(true, 1.33), PLACEHOLDER_SECONDS);
    }
}
