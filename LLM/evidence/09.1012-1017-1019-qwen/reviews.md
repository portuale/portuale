# qwen4 reviews (coordinator verdicts)

## #1019 (diff: attach_client --events, Containerfile, network doc)
Verdict: no true finding. 1 rejected: Response::Error ends the stream — a refused request is terminal for a debug client. 2 rejected: it contradicts the probe, where etc-update ran as a plain job without attach. 3 rejected: comment-only nit.

## #1017 (diff: cfgprotect, dispatch_conf, etc_update; truncated at 3000 tokens)
Verdict: four findings, each self-refuted by the model on re-reading (link_leaves_root depth, install_keep target check, Node::same, unmodified rule). Nothing kept.

Raw outputs:

```
## Findings

### 1. `crates/portuale-agent/examples/attach_client.rs` — `events()` returns `Err` on the first `Response::Error`, aborting the subscription

```rust
Some(Ok(Response::Error(error))) => {
    return Err(format!("the agent refused a request: {error:?}"));
}
```

**Why:** The doc comment says `--events` "subscribes to every job's events and prints each one as a JSON line until the connection ends or the process is stopped." However, the implementation returns `Err` on the first `Response::Error`, which terminates the entire event stream. If the agent sends an error for any single event (e.g., a malformed event, a transient issue), the client exits rather than continuing to receive subsequent events. This contradicts the documented behavior of running "until the connection ends."

---

### 2. `docs/portuale-agent-network.md` — Incorrect claim that `etc-update` "needs no `attach`"

```markdown
The sestante `etc-update` runs its modes
(`-p`, `--automode -3|-5|-7`) without a menu or an editor and needs no
`attach`.
```

**Why:** The paragraph begins by describing commands that run "through `attach`" and explains that both `dispatch-conf` and `etc-update` are gated by `--allow-root-shell`. Saying `etc-update` "needs no `attach`" contradicts the context: if it truly needed no attach, it wouldn't be gated by the same security policy. The sentence is misleading and should clarify that `etc-update` runs non-interactively (no menu/editor) but still requires `attach` for the agent to execute it.

---

### 3. `musl/Containerfile` — Missing `sestante` in the comment about what ships

```dockerfile
# Runtime stage is `FROM scratch`: the strictest possible check that the
# binaries have zero runtime dependencies, not even a libc. It ships the
# four harnesses (versions, atom, use-reduce, required-use), `portuale`
# under its `emerge`/`ebuild` applet names, `portuale-agent` and `sestante`.
```

**Why:** The comment was updated to mention `sestante`, but the `COPY` instructions below don't include a comment explaining what `sestante` is or why it's included. While not a correctness bug, this is a documentation gap: the other binaries have context (harnesses, applet names), but `sestante` is listed without explanation of its role in the runtime image.

---

## Summary

The most significant defect is **#1**: the `events()` function's error handling contradicts its documented behavior by exiting on the first error rather than continuing the subscription. This is a correctness issue that will cause the example to behave differently than users expect based on the documentation.
--secs 34 {'prompt_tokens': 2367, 'completion_tokens': 2896, 'total_tokens': 5263, 'prompt_tokens_details': {'cached_tokens': 0}, 'completion_tokens_details': {'reasoning_tokens': 2267}}
```
```
Looking at this diff carefully, I need to trace through the symlink handling logic for correctness issues.

## Findings

### 1. Incorrect depth calculation in `link_leaves_root`

**File:** `crates/sestante/src/applets/cfgprotect.rs`

**Quote:**
```rust
let mut depth =
    i64::try_from(dir.strip_prefix(root).map_or(0, |r| r.components().count())).unwrap_or(0);
```

**Why:** The depth calculation counts components in the relative path, but this doesn't correctly represent how many levels deep the directory is. For example, if `dir` is `root/etc/sub`, then `strip_prefix(root)` gives `etc/sub` with 2 components, so depth=2. But a link at `root/etc/sub/link` with text `../..` should resolve to `root/etc`, not escape. The current logic would compute: depth=2, then `..`→1, `..`→0, returning false (correct). However, if `dir` is `root/etc` (depth=1) and link text is `..`, we get depth=1→0, returning false, but `..` from `root/etc` is `root`, which is correct.

Actually, on closer inspection, the logic appears correct: depth represents the number of directory levels below root, and each `..` decrements it. When depth goes negative, we've escaped. The calculation is sound.

### 2. Missing error handling for `read_node` on target in `install_keep`

**File:** `crates/sestante/src/applets/cfgprotect.rs`

**Quote:**
```rust
let cur = fs::symlink_metadata(target).ok();
if cur
    .as_ref()
    .is_some_and(|m| !m.is_file() && !m.file_type().is_symlink())
{
    return Err(format!("{}: not a regular file", target.display()));
}
```

**Why:** This correctly allows both regular files and symlinks, rejecting only other file types. The logic is correct.

### 3. Potential issue with `Node::same` comparison semantics

**File:** `crates/sestante/src/applets/cfgprotect.rs`

**Quote:**
```rust
pub(super) fn same(&self, other: &Node) -> bool {
    self == other
}
```

**Why:** This relies on derived `PartialEq` for `Node`, which compares `File(Vec<u8>)` by byte equality and `Link(OsString)` by string equality. This is correct for the intended semantics.

### 4. Incorrect handling in `process` function

**File:** `crates/sestante/src/applets/dispatch_conf.rs`

**Quote:**
```rust
let unmodified = current != Node::Missing && current.same(&dist);
```

**Why:** This checks if current is not missing AND equals dist. But the original logic was checking if both current and dist exist and are equal. The new logic is actually more correct: if current is Missing, it can't be unmodified (there's nothing to compare). If current equals dist (and dist might be Missing), then it's unmodified. However, if both are Missing, `current.same(&dist)` is true but `current != Node::Missing` is false, so unmodified is false. This seems intentional and correct.
--secs 38 {'prompt_tokens': 7954, 'completion_tokens': 3000, 'total_tokens': 10954, 'prompt_tokens_details': {'cached_tokens': 0}, 'completion_tokens_details': {'reasoning_tokens': 2267}}
```

## #1012 (diff: abi.rs excluded, exec.rs/mod.rs/clean.rs only)
qwen4 answered `NO FINDINGS`. Caveat: the diff sent did not contain the untracked `abi.rs` and the new tests, so this is a weak review; the coordinator read `abi.rs`, `exec.rs` and `mod.rs` directly.
