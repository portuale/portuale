# portuale-agent/tests/runner

## fn a_raw_flood_cuts_a_slow_subscriber
#1469. The `job-events` thread may still forward lines after `Done`. The test used to drain its queue at `Done`, so on a loaded host the queue never filled and `blocking_recv` waited for ever (20 hours on 2026-12-27). A witness subscription is offered each event under the same lock, so it proves that every line was offered.
