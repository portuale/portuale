# crates/portuale-agent-proto/src/base64.rs
A small RFC 4648 base64 codec for the protocol's byte payloads.

## fn encode / fn decode
- Hand-written because `base64` is in `Cargo.lock` only as a dev-dependency of `rcgen`; a normal dependency is not worth it for table lookup, and the dispatcher, ponte and the attach plan must share one codec.
- Standard alphabet, padding required, no whitespace. `decode` refuses a non-canonical spelling by re-encoding its result, so one byte string has exactly one wire form; the same check rejects a padding group whose unused bits are not zero.
