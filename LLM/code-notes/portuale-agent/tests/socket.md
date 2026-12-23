# crates/portuale-agent/tests/socket.rs
Context for the socket server tests.

## fn recv_cancel (#1137)
- `input_while_attached_is_busy` failed once at the `cancel` assertion. `cancel` only writes `^C` to the PTY; the answer is written by the connection loop after `dispatch` returns, while the attachment forwarder runs on its own task, so a job that dies quickly gets `attach_end` on the wire first. The protocol orders neither (`docs/portuale-agent-network.md`), and `attach_streams_output_and_accepts_input` already accepted both orders. Not reproduced in 300 runs of the `attached` tests; established by reading `server.rs` (`forward_attach`, the dispatch path).
