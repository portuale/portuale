# crates/portuale-agent/src/emulator.rs
The `vt100` emulator that freezes rows as they scroll off the screen.

## struct Emulator / fn process / fn set_size
- `processed_bytes` counts every byte fed to the parser and is the clock recorded `resizes` use: `at_byte` is the count at the moment the size changed, so a replay applies the same size to the same byte.
- `pending_resizes` is empty for a live job; only `replay_with_resizes` fills it. `process` splits its input at an `at_byte`, applies the resize, and continues, because the pump reads in 64 KiB chunks and a resize can fall inside one.
- `settle_resizes` applies what the replay has not reached. The recorded byte can equal `pty.raw`'s length when the agent stopped just after a resize, and the screen must still end at that size.
- `set_size` collapses a zero dimension to one like `with_lines` does, so a caller that bypassed the server's validation cannot panic the parser. `cols` follows the parser because `screen_rows` uses it to bound each captured row.
