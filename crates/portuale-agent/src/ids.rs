//! Sortable per-job identifiers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use portuale_agent_proto::JobId;

/// Monotonic tie-breaker for identifiers minted in the same millisecond.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// A new identifier, `<unix_ms>-<pid>-<seq>`, zero-padded so that sorting the
/// strings sorts the jobs by age.
pub fn new_job_id() -> JobId {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    JobId::new(format!("{now:013}-{:07}-{seq:06}", std::process::id()))
}

/// Milliseconds since the Unix epoch, saturating at zero for a clock before it.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}
