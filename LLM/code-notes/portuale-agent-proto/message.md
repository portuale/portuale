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

## Request::SubscribeEvents / Request::UnsubscribeEvents / Response::Event(JobEvent)
- `subscribe_events` takes ponte's optional `job` filter; the field is skipped when absent, so the wire form without a filter is exactly `{"type":"subscribe_events"}`.
- `JobEvent` is internally tagged with `event`, and `Response::Event` is a newtype variant of an internally tagged enum. The inner tag is not decoration: serde cannot serialise a unit variant inside an internally tagged outer enum without one, so `Lagged` needs `{"event":"lagged"}` merged into `{"result":"event",…}`. The resulting frames are flat maps: `{"result":"event","event":"state","job":"…","state":"running"}` and `{"result":"event","event":"lagged"}`.
- The stream carries job-state events only. Portuale's structured events and view frames stay on their own channels; carrying them here is a residue filed at close-out.
- All four variants are additive, so ponte's wildcard `Response` match keeps compiling.

## Request::Attach / AttachInput / Detach and their responses
- `attach` names a job; `attach_input` carries no job because it always belongs to the connection's one attachment; `detach` is a unit. `data` is base64 of raw bytes, like `input`.
- `Response::Attach` carries the current rows, columns and formatted screen, so a full-screen client starts correct; `AttachData` carries one chunk; `AttachEnd` carries the job's final state; `Detach` acknowledges the release.
- `ProtocolError::Busy` is the one new error: another client holds the job's attachment, or the job is attached so `input`/`answer` are refused. It is additive; ponte's wildcard `Response` match keeps compiling.
