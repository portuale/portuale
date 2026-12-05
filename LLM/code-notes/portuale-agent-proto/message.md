# crates/portuale-agent-proto/src/message.rs
Requests, responses and the error shapes of the control protocol.

## Request::Kill / Response::Kill
- `kill` is its own request rather than a flag on `cancel`: it does more than type `^C` (it kills the whole process tree) and it can be refused for a reason a client must show. The response names the job and its state right after the request, so a client can keep polling from the answer as it does after `cancel`.
- Both variants are additive. ponte matches `Response` with a wildcard arm, so adding them keeps it compiling.

## ProtocolError::Refused
- `Refused { reason }` is for a well-formed request the agent declines for a stated reason; `Invalid` stays for a malformed one or an unknown job. On the wire it is `{"error":"refused","reason":"…"}` inside the usual error response. The first user is a forced kill while the job is merging a package.

## Request::Input / Request::Answer / Request::Resize
- `input` carries raw bytes as base64 so JSON never has to hold them as numbers; `answer` is the same channel with a line of text and an added newline; `resize` carries the new rows and columns.
- The three responses repeat only what the request needs to match: the job, and for `resize` the size the agent applied. They are additive, like `kill`.
