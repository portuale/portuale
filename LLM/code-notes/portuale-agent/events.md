# crates/portuale-agent/src/events.rs
Job-state events for the connections that subscribed to them.

## struct Subscription / struct Publishers
- One bounded `tokio::sync::mpsc` channel per subscription, capacity 64. The runner's threads publish with `Sender::try_send`, which never blocks and never parks a thread, so a job that changes state is not delayed by a client that stopped reading. `tokio`'s `sync` feature already covers this; no extra runtime is created.
- The job filter lives in the `Publisher` record, not in the receiver, so an event for another job never occupies a slot in this subscription's queue. `Some(job)` and `None` are the two forms ponte's protocol sketch has.
- A full queue is terminal: the publisher stores `true` in the subscription's `AtomicBool` and drops the sender from the list. The receiver drains what is buffered, then returns `JobEvent::Lagged` once and `None` after. The alternative, blocking or unbounded buffering, would either stall the queue or let a forgotten client grow memory in the agent.
- A receiver that was dropped (connection gone, explicit unsubscribe) makes `try_send` answer `Closed`; the publisher drops that entry on the next event. Until then the stale sender is harmless.
- `recv` is the async side; `blocking_recv` is what the runner-level tests use on plain threads. Both go through the same `finish` so the lagged event is reported exactly once whichever way the client reads.

## Where the connection starts and stops it
- The subscription belongs to the connection, not to the runner: one live subscription per connection. `server::serve_connection` keeps the forwarding task's `JoinHandle`, refuses a second live one, aborts the task on `unsubscribe_events`, and aborts it again when the connection ends. The task writes through the same writer lock as `view_ticker`, so an event and a frame never interleave inside a frame.
- `Lagged` ends the forwarding task but not the connection: the client resyncs with `list` and may subscribe again, which is why a finished forwarder no longer counts as the connection's live subscription.
