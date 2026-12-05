//! Structured events for the applets that write the portage configuration.
//!
//! [`install`] takes the [`EventSink`] `run()` reads first thing; the write
//! sites report the file they finished so a reader can reload it. Without the
//! variable nothing is formatted and nothing is written.

use std::path::Path;
use std::sync::OnceLock;

use portage_util::{EventSink, EventValue, format_event};

/// The sink `run()` installed, or `None` when the variable was absent.
///
/// `OnceLock` because one process has one inherited descriptor; a second
/// [`install`] is ignored.
static SINK: OnceLock<Option<EventSink>> = OnceLock::new();

/// Installs the run's event sink; called first thing in `run()`.
pub(crate) fn install(sink: Option<EventSink>) {
    let _ = SINK.set(sink);
}

/// Reports one completed write of `path`, or nothing without a sink.
///
/// Call it after the write is visible, so for an atomic write after its
/// rename. The module that writes decides which files matter.
pub(crate) fn file_changed(path: &Path) {
    let Some(sink) = SINK.get().and_then(Option::as_ref) else {
        return;
    };
    let path = path.display().to_string();
    let line = format_event("file_changed", &[("path", EventValue::Str(&path))]);
    sink.write_line(&line);
}
